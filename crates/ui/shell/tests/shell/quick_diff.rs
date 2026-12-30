//! Quick diff: open files mark their changes against the index (and staged changes against
//! HEAD) in the gutter, after each status refresh and once edits pause for 200ms.
use crate::support;

use gpui::TestAppContext;
use nv_editor_view::plan::QuickDiffKind::{self, *};
use nv_shell::quick_diff::QUICK_DIFF_DELAY;
use std::ops::Range;
use support::{
    Harness,
    fake::until,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

/// The active editor's marks: (kind, rows, secondary).
fn marks(h: &Harness, cx: &mut TestAppContext) -> Vec<(QuickDiffKind, Range<u32>, bool)> {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().expect("an editor");
            view.read(cx)
                .decorations()
                .marks
                .iter()
                .map(|m| (m.kind, m.rows.clone(), m.secondary))
                .collect()
        })
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn pause(cx: &mut TestAppContext) {
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();
}

#[gpui::test]
fn a_symbolic_link_has_no_quick_diff(cx: &mut TestAppContext) {
    // VS Code's `provideOriginalResource` skips symbolic links (and files inside `.git`).
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("target.txt", "one\n");
    std::os::unix::fs::symlink("target.txt", h.dir.join("link.txt")).unwrap();
    commit_all(&h.dir, "first");
    h.file("target.txt", "two\n");
    open_folder(&h, cx, &h.dir);
    // Opened through the link (the tab is the target's once both are open).
    h.open(cx, &h.dir.join("link.txt"));
    pause(cx);
    assert_eq!(h.text(cx), "two\n");
    assert_eq!(marks(&h, cx), []);
}

#[gpui::test]
fn staged_and_unstaged_changes_mark_the_gutter(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first");
    // Line 1 changed and staged; line 3 changed on top of that; b.txt untracked.
    h.file("a.txt", "ONE\ntwo\nthree\nfour\n");
    git(&h.dir, &["add", "a.txt"]);
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    h.file("b.txt", "new\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert_eq!(
        marks(&h, cx),
        [(Modified, 0..1, true), (Modified, 2..3, false)]
    );
    h.open(cx, &h.dir.join("b.txt"));
    pause(cx);
    assert!(
        marks(&h, cx).is_empty(),
        "untracked files have no quick diff"
    );
}

#[gpui::test]
fn edits_are_diffed_once_they_pause(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "a\nb\nc\nd\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert!(marks(&h, cx).is_empty());
    cx.simulate_keystrokes(h.any, "down down end enter");
    cx.simulate_input(h.any, "new");
    cx.executor()
        .advance_clock(QUICK_DIFF_DELAY - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(marks(&h, cx).is_empty(), "not before the pause");
    pause(cx);
    assert_eq!(marks(&h, cx), [(Added, 3..4, false)]);
    // Deleting the first line marks a deletion at the top.
    cx.simulate_keystrokes(h.any, "cmd-up cmd-shift-k");
    pause(cx);
    assert_eq!(
        marks(&h, cx),
        [(Deleted, 0..1, false), (Added, 2..3, false)]
    );
    // Saved and staged, the changes are against HEAD only: secondary marks.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    git(&h.dir, &["add", "a.txt"]);
    run(&h, cx, "git.refresh");
    assert_eq!(marks(&h, cx), [(Deleted, 0..1, true), (Added, 2..3, true)]);
    // Committed, nothing is left.
    commit_all(&h.dir, "second");
    run(&h, cx, "git.refresh");
    assert!(marks(&h, cx).is_empty());
}

#[gpui::test]
fn a_view_split_off_after_the_marks_arrived_shows_them_too(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nTWO\nthree\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let per_view: Vec<usize> = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .views()
                .map(|(_, v)| v.read(cx).decorations().marks.len())
                .collect()
        })
        .unwrap();
    assert_eq!(per_view, [1, 1]);
}

#[gpui::test]
fn an_unchanged_committed_file_with_a_bom_has_no_change_on_line_1(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    std::fs::write(h.dir.join("a.txt"), b"\xef\xbb\xbfone\ntwo\n").unwrap();
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert_eq!(marks(&h, cx), [], "the BOM is not text");
}

#[gpui::test]
fn closing_a_tab_releases_its_quick_diff_caches(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nchanged\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert!(!marks(&h, cx).is_empty(), "the open tab has marks");
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (true, true, true)
    );

    h.window
        .update(cx, |wb, _, _| wb.forget_document(id))
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, _| assert!(wb.doc(id).is_none()))
        .unwrap();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (false, false, false),
        "originals, epochs and changes are released on close"
    );
}

#[gpui::test]
fn a_quick_diff_finishing_after_close_does_not_put_caches_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nchanged\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    pause(cx);
    assert!(!marks(&h, cx).is_empty());
    let id = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap();

    // Start a fresh background read and close the tab in the same turn, before its reply can
    // come back; the reply must find no epoch and put nothing back.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx);
            wb.forget_document(id);
        })
        .unwrap();
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (false, false, false)
    );
}

fn doc_id(h: &Harness, cx: &mut TestAppContext) -> nv_shell::documents::DocId {
    h.window
        .update(cx, |wb, _, _| wb.active_document().unwrap().id)
        .unwrap()
}

fn originals(
    h: &Harness,
    cx: &mut TestAppContext,
    id: nv_shell::documents::DocId,
) -> Option<(Option<String>, Option<String>)> {
    h.window
        .update(cx, |wb, _, _| wb.quick_diffs.original_texts_for_test(id))
        .unwrap()
}

fn changes_epoch(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window
        .update(cx, |wb, _, _| wb.quick_diffs.changes_epoch())
        .unwrap()
}

fn status_refresh(h: &Harness, cx: &mut TestAppContext) {
    until(cx, "any running status refresh to settle", |cx| {
        !h.window
            .update(cx, |wb, _, _| wb.scm_refreshing_for_test())
            .unwrap()
    });
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    until(cx, "the scm status refresh", |cx| {
        !h.window
            .update(cx, |wb, _, _| wb.scm_refreshing_for_test())
            .unwrap()
    });
}

fn git_allow_fail(
    dir: &std::path::Path,
    args: &[&str],
    stdin: Option<&[u8]>,
) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = std::process::Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(bytes) = stdin {
        child.stdin.take().unwrap().write_all(bytes).unwrap();
    }
    child.wait_with_output().unwrap()
}

#[gpui::test]
fn unchanged_status_refresh_runs_no_git_show_and_does_not_rediff(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    h.file("b.txt", "alpha\nbeta\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nchanged\n");
    h.file("b.txt", "alpha\nBETA\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    h.open(cx, &h.dir.join("b.txt"));
    pause(cx);
    let id_a = h.window.update(cx, |wb, _, _| wb.group_docs(0)[0]).unwrap();
    let id_b = h.window.update(cx, |wb, _, _| wb.group_docs(0)[1]).unwrap();
    until(cx, "both files' originals cached", |cx| {
        originals(&h, cx, id_a).is_some() && originals(&h, cx, id_b).is_some()
    });
    status_refresh(&h, cx);
    cx.run_until_parked();
    let epoch_before = changes_epoch(&h, cx);

    nv_git::start_git_call_recording();
    status_refresh(&h, cx);
    std::thread::sleep(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    let recorded_all = nv_git::recorded_git_calls();
    nv_git::stop_git_call_recording();

    let calls: Vec<_> = recorded_all
        .into_iter()
        .filter(|(dir, _)| dir.as_deref().is_some_and(|d| d.starts_with(&h.dir)))
        .map(|(_, args)| args)
        .collect();
    let shows: Vec<_> = calls
        .iter()
        .filter(|a| a.first().is_some_and(|s| s == "show"))
        .collect();
    let ls_files: Vec<_> = calls
        .iter()
        .filter(|a| a.first().is_some_and(|s| s == "ls-files"))
        .collect();
    assert!(
        shows.is_empty(),
        "no git show per file on an unchanged refresh: {shows:?}"
    );
    assert!(
        ls_files.len() <= 1,
        "at most one shared index listing, never one per file: {ls_files:?}"
    );
    assert_eq!(
        changes_epoch(&h, cx),
        epoch_before,
        "unchanged versions and originals are not rediffed"
    );
    // The paired index snapshot stays usable (repaired from cache, not re-read or rediffed).
    for id in [id_a, id_b] {
        let ready = h
            .window
            .update(cx, |wb, _, cx| {
                let v = wb
                    .doc(id)
                    .unwrap()
                    .primary_view()
                    .read(cx)
                    .editor()
                    .version();
                wb.quick_diffs.has_index_snapshot_for_test(id, v)
            })
            .unwrap();
        assert!(ready, "index snapshot restored from cache for {id}");
    }
}

#[gpui::test]
fn quick_diff_stage_and_partial_stage_update_index_original(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    status_refresh(&h, cx);
    until(cx, "initial index original", |cx| {
        originals(&h, cx, id).and_then(|o| o.0).as_deref() == Some("one\ntwo\nthree\nfour\n")
    });

    h.file("a.txt", "ONE changed\ntwo\nthree\nFOUR changed\n");
    let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,4 +1,4 @@\n-one\n+ONE changed\n two\n three\n four\n";
    let out = git_allow_fail(&h.dir, &["apply", "--cached"], Some(patch.as_bytes()));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    status_refresh(&h, cx);
    until(cx, "partially staged index original", |cx| {
        originals(&h, cx, id).and_then(|o| o.0).as_deref()
            == Some("ONE changed\ntwo\nthree\nfour\n")
    });

    git(&h.dir, &["add", "a.txt"]);
    status_refresh(&h, cx);
    until(cx, "fully staged index original and HEAD original", |cx| {
        originals(&h, cx, id)
            == Some((
                Some("ONE changed\ntwo\nthree\nFOUR changed\n".into()),
                Some("one\ntwo\nthree\nfour\n".into()),
            ))
    });
}

#[gpui::test]
fn quick_diff_commit_updates_head_original(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\n");
    git(&h.dir, &["add", "a.txt"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    status_refresh(&h, cx);
    until(cx, "staged v2 originals", |cx| {
        originals(&h, cx, id) == Some((Some("ONE\ntwo\n".into()), Some("one\ntwo\n".into())))
    });

    git(&h.dir, &["commit", "-q", "-m", "second"]);
    h.file("a.txt", "ONE\nworktree again\n");
    status_refresh(&h, cx);
    until(cx, "after commit no staged HEAD original", |cx| {
        originals(&h, cx, id) == Some((Some("ONE\ntwo\n".into()), None))
    });

    git(&h.dir, &["add", "a.txt"]);
    status_refresh(&h, cx);
    until(cx, "new HEAD original after committing", |cx| {
        originals(&h, cx, id).and_then(|o| o.1).as_deref() == Some("ONE\ntwo\n")
    });
}

#[gpui::test]
fn quick_diff_amend_updates_head_original_even_when_index_entry_is_same(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "index text\n");
    git(&h.dir, &["add", "a.txt"]);
    let ls = git(&h.dir, &["ls-files", "-s", "a.txt"]);
    let fields: Vec<&str> = ls.split_whitespace().collect();
    let cacheinfo = format!("{},{},a.txt", fields[0], fields[1]);

    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    status_refresh(&h, cx);
    until(cx, "initial head original", |cx| {
        originals(&h, cx, id).and_then(|o| o.1).as_deref() == Some("one\ntwo\n")
    });

    h.file("a.txt", "amended head\n");
    git(&h.dir, &["add", "a.txt"]);
    git(&h.dir, &["commit", "-q", "--amend", "--no-edit"]);
    git(&h.dir, &["update-index", "--cacheinfo", &cacheinfo]);
    h.file("a.txt", "worktree text\n");
    // Index entry for a.txt is unchanged, and it is still staged-modified relative to HEAD.
    let ls_after = git(&h.dir, &["ls-files", "-s", "a.txt"]);
    assert_eq!(ls_after, ls);

    status_refresh(&h, cx);
    until(
        cx,
        "amended HEAD original with unchanged index entry",
        |cx| {
            originals(&h, cx, id)
                == Some((Some("index text\n".into()), Some("amended head\n".into())))
        },
    );
}

#[gpui::test]
fn quick_diff_branch_switch_updates_originals(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "main");
    git(&h.dir, &["checkout", "-q", "-b", "other"]);
    h.file("a.txt", "branch text\ntwo\n");
    commit_all(&h.dir, "other");
    git(&h.dir, &["checkout", "-q", "main"]);

    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    status_refresh(&h, cx);
    until(cx, "main originals", |cx| {
        originals(&h, cx, id).and_then(|o| o.0).as_deref() == Some("one\ntwo\n")
    });

    git(&h.dir, &["checkout", "-q", "other"]);
    status_refresh(&h, cx);
    until(cx, "other branch originals", |cx| {
        originals(&h, cx, id).and_then(|o| o.0).as_deref() == Some("branch text\ntwo\n")
    });
}

#[gpui::test]
fn quick_diff_conflict_and_resolve_update_originals(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "base\n");
    commit_all(&h.dir, "base");
    git(&h.dir, &["checkout", "-q", "-b", "side"]);
    h.file("a.txt", "side\n");
    commit_all(&h.dir, "side");
    git(&h.dir, &["checkout", "-q", "main"]);
    h.file("a.txt", "main\n");
    commit_all(&h.dir, "main");
    let merge = git_allow_fail(&h.dir, &["merge", "side"], None);
    assert!(!merge.status.success(), "merge conflicts");

    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    status_refresh(&h, cx);
    until(
        cx,
        "conflicted originals cached with no index original",
        |cx| {
            let conflicted_cached = h
                .window
                .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id).0)
                .unwrap();
            conflicted_cached && originals(&h, cx, id) == Some((None, None))
        },
    );

    h.file("a.txt", "resolved\n");
    git(&h.dir, &["add", "a.txt"]);
    status_refresh(&h, cx);
    until(cx, "resolved index original", |cx| {
        originals(&h, cx, id).and_then(|o| o.0).as_deref() == Some("resolved\n")
    });
}

#[gpui::test]
fn quick_diff_rename_reads_the_new_paths_original(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    git(&h.dir, &["mv", "a.txt", "b.txt"]);
    h.file("b.txt", "one renamed\ntwo\n");
    git(&h.dir, &["add", "b.txt"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("b.txt"));
    let id = doc_id(&h, cx);
    status_refresh(&h, cx);
    let expected_index = git(&h.dir, &["show", ":b.txt"]);
    until(cx, "renamed path's index original", |cx| {
        originals(&h, cx, id).and_then(|o| o.0).as_deref() == Some(expected_index.as_str())
    });
}

use nv_shell::documents::DocId;
use std::time::{Duration, Instant};
use support::fake::{self, until as fake_until};

fn original_reads(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.quick_diffs.original_reads_for_test())
        .unwrap()
}

/// Run one scheduler task at a time until `done` holds: intermediate windows between a
/// background task finishing and its reply landing are observed rather than parked past.
fn step_until(
    h: &Harness,
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&Harness, &mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if done(h, cx) {
            return;
        }
        if !cx.executor().tick() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
    }
}

fn index_text_of(h: &Harness, cx: &mut TestAppContext, id: DocId) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| wb.quick_diffs.index_text_for_test(id))
        .unwrap()
}

fn has_staged(h: &Harness, cx: &mut TestAppContext, id: DocId) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.quick_diffs.has_staged_for_test(id))
        .unwrap()
}

fn index_pending(h: &Harness, cx: &mut TestAppContext, id: DocId) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.quick_diffs.index_pending_for_test(id))
        .unwrap()
}

fn snapshot_ready(h: &Harness, cx: &mut TestAppContext, id: DocId) -> bool {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb
                .doc(id)
                .unwrap()
                .primary_view()
                .read(cx)
                .editor()
                .version();
            wb.quick_diffs.has_index_snapshot_for_test(id, v)
        })
        .unwrap()
}

fn stage_line_at_once(h: &Harness, cx: &mut TestAppContext, at: usize) {
    h.window
        .update(cx, |wb, window, cx| {
            if !wb.git_operation_in_progress() {
                let view = wb.active_document().unwrap().cursor_view().clone();
                view.update(cx, |v, cx| {
                    v.update_editor(cx, |e| {
                        e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(at)))
                    });
                });
                wb.run_command("git.stageSelectedRanges", window, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
}

fn type_at_end(h: &Harness, cx: &mut TestAppContext, s: &str) {
    let len = h.text(cx).len();
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_document().unwrap().cursor_view().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(len)))
                });
            });
        })
        .unwrap();
    cx.simulate_input(h.any, s);
}

fn apply_index_patch(h: &Harness, patch: &str) {
    let out = git_allow_fail(&h.dir, &["apply", "--cached"], Some(patch.as_bytes()));
    assert!(
        out.status.success(),
        "git apply --cached failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[gpui::test]
fn stage_range_1_then_at_once_range_2_index_holds_both(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    step_until(&h, cx, "initial quick diff snapshot", |h, cx| {
        snapshot_ready(h, cx, id)
    });

    h.window
        .update(cx, |wb, window, cx| {
            let view = wb.active_document().unwrap().cursor_view().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(1)))
                });
            });
            wb.run_command("git.stageSelectedRanges", window, cx);
        })
        .unwrap();
    // Step one task at a time and stop on the very first moment the first stage is no
    // longer running: its status refresh has just been kicked off and is still reading.
    step_until(&h, cx, "first stage write to finish", |h, cx| {
        h.window
            .update(cx, |wb, _, _| !wb.git_operation_in_progress())
            .unwrap()
    });
    // Try range 2 at once, retrying while commands wait for the refresh: a stale pair
    // rebuilds the index from before range 1 and drops range 1's staged line.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        stage_line_at_once(&h, cx, 9);
        if git(&h.dir, &["show", ":a.txt"]) == "ONE\ntwo\nTHREE\nfour\n" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "index lost range 1 or never got range 2; index is {:?}",
            git(&h.dir, &["show", ":a.txt"])
        );
        std::thread::sleep(Duration::from_millis(25));
        cx.run_until_parked();
    }
    assert_eq!(h.text(cx), "ONE\ntwo\nTHREE\nfour\n");
}

#[gpui::test]
fn unchanged_refresh_gates_index_text_snapshot_and_has_staged(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\n");
    git(&h.dir, &["add", "a.txt"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    status_refresh(&h, cx);
    fake_until(
        cx,
        "initial staged quick diff cached with a refresh key",
        |cx| {
            snapshot_ready(&h, cx, id)
                && index_text_of(&h, cx, id).as_deref() == Some("ONE\ntwo\n")
                && has_staged(&h, cx, id)
        },
    );
    let epoch_before = changes_epoch(&h, cx);
    let reads_before = original_reads(&h, cx);

    let during_scm_refresh = h
        .window
        .update(cx, |wb, window, cx| {
            wb.refresh_scm(window, cx);
            let v = wb
                .doc(id)
                .unwrap()
                .primary_view()
                .read(cx)
                .editor()
                .version();
            (
                wb.quick_diffs.has_index_snapshot_for_test(id, v),
                wb.quick_diffs.index_text_for_test(id),
                wb.quick_diffs.has_staged_for_test(id),
            )
        })
        .unwrap();
    assert_eq!(
        during_scm_refresh,
        (false, None, false),
        "from status refresh start no stale index text/pair/staged flag may be served"
    );

    let during_qd_refresh = h
        .window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx);
            let v = wb
                .doc(id)
                .unwrap()
                .primary_view()
                .read(cx)
                .editor()
                .version();
            (
                wb.quick_diffs.has_index_snapshot_for_test(id, v),
                wb.quick_diffs.index_text_for_test(id),
                wb.quick_diffs.has_staged_for_test(id),
            )
        })
        .unwrap();
    assert_eq!(during_qd_refresh, (false, None, false));

    // Throughout the unresolved window the trio stays unavailable; once confirmed it is
    // back from cache with no `git show` and no rediff.
    for _ in 0..20 {
        if snapshot_ready(&h, cx, id) {
            break;
        }
        assert_eq!(index_text_of(&h, cx, id), None);
        assert!(!has_staged(&h, cx, id));
        if !cx.executor().tick() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    step_until(&h, cx, "unchanged file confirmed from cache", |h, cx| {
        snapshot_ready(h, cx, id)
    });
    assert_eq!(index_text_of(&h, cx, id).as_deref(), Some("ONE\ntwo\n"));
    assert!(has_staged(&h, cx, id));
    assert_eq!(
        changes_epoch(&h, cx),
        epoch_before,
        "unchanged refresh must not rediff"
    );
    assert_eq!(
        original_reads(&h, cx),
        reads_before,
        "unchanged refresh must not re-read originals (no git show)"
    );
}

#[gpui::test]
fn stage_type_during_reread_then_stage_again_keeps_staged_work(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    fake_until(cx, "initial clean quick diff cached", |cx| {
        snapshot_ready(&h, cx, id)
            && index_text_of(&h, cx, id).as_deref() == Some("one\ntwo\nthree\nfour\n")
    });

    let reads_before = original_reads(&h, cx);
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,4 +1,4 @@\n one\n-two\n+TWO\n three\n four\n",
    );
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    // Stop as soon as the refresh started its re-read, before the re-read lands.
    step_until(&h, cx, "the refresh's re-read to start", |h, cx| {
        original_reads(h, cx) > reads_before
    });
    assert_eq!(
        index_text_of(&h, cx, id),
        None,
        "key changed: old originals must not be served once ls-files answered"
    );

    // Type while the re-read is unresolved, dropping its result via the epoch.
    type_at_end(&h, cx, "TYPED\n");
    assert_eq!(h.text(cx), "one\ntwo\nthree\nfour\nTYPED\n");
    assert_eq!(
        index_text_of(&h, cx, id),
        None,
        "dropped re-read must not leave old originals in use"
    );
    assert!(!snapshot_ready(&h, cx, id));

    let reads_at_typing = original_reads(&h, cx);
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    cx.run_until_parked();

    assert!(
        original_reads(&h, cx) > reads_at_typing,
        "after the dropped re-read, the edit timer must re-read git instead of diffing old originals"
    );
    assert_eq!(
        index_text_of(&h, cx, id).as_deref(),
        Some("one\nTWO\nthree\nfour\n")
    );
    step_until(
        &h,
        cx,
        "snapshot for the typed text against the new index",
        |h, cx| snapshot_ready(h, cx, id) && !index_pending(h, cx, id),
    );
    assert!(has_staged(&h, cx, id));

    // Stage the typed line: paired with old originals it would be applied to the pre-stage
    // index text and wipe the staged line 2 (`TWO`).
    let at = h.text(cx).find("TYPED").unwrap() + 1;
    stage_line_at_once(&h, cx, at);
    fake_until(
        cx,
        "index to hold both the earlier stage and the new stage",
        |_cx| git(&h.dir, &["show", ":a.txt"]) == "one\nTWO\nthree\nfour\nTYPED\n",
    );
    assert_eq!(h.text(cx), "one\ntwo\nthree\nfour\nTYPED\n");
}

#[gpui::test]
fn commit_outside_type_during_reread_drops_old_head_original(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nTWO\nthree\n");
    git(&h.dir, &["add", "a.txt"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    fake_until(cx, "staged originals cached", |cx| {
        originals(&h, cx, id)
            == Some((
                Some("one\nTWO\nthree\n".to_string()),
                Some("one\ntwo\nthree\n".to_string()),
            ))
            && has_staged(&h, cx, id)
    });

    let reads_before = original_reads(&h, cx);
    git(&h.dir, &["commit", "-q", "-m", "second"]);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    step_until(&h, cx, "post-commit re-read to start", |h, cx| {
        original_reads(h, cx) > reads_before
    });
    assert!(
        !has_staged(&h, cx, id),
        "old HEAD original must not be used once key changed"
    );

    type_at_end(&h, cx, "more\n");
    assert!(!has_staged(&h, cx, id));
    cx.executor().advance_clock(QUICK_DIFF_DELAY);
    step_until(&h, cx, "post-commit originals cached", |h, cx| {
        originals(h, cx, id) == Some((Some("one\nTWO\nthree\n".to_string()), None))
            && snapshot_ready(h, cx, id)
            && !index_pending(h, cx, id)
    });
    assert!(!has_staged(&h, cx, id));
    assert_eq!(marks(&h, cx), [(Added, 3..4, false)]);
}

/// A `git show` still running when a newer refresh starts read the index from before that
/// refresh's git write: landing, it must not hand its text to the index commands.
#[gpui::test]
fn a_read_from_before_a_newer_refresh_never_unlocks_the_index(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    fake_until(cx, "initial originals cached", |cx| {
        snapshot_ready(&h, cx, id)
    });

    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n",
    );
    let reads = original_reads(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    step_until(&h, cx, "the first refresh's read started", |h, cx| {
        original_reads(h, cx) > reads
    });

    // The next refresh starts (its `git status` runs) while that read is in flight.
    h.window
        .update(cx, |wb, _, _| wb.begin_quick_diff_status_refresh_for_test())
        .unwrap();
    cx.run_until_parked();
    assert!(
        index_pending(&h, cx, id),
        "the old read cleared the pending flag"
    );
    assert_eq!(index_text_of(&h, cx, id), None);
    assert!(!snapshot_ready(&h, cx, id));

    // Git's second write, and the status landing: only its text is handed out.
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n TWO\n-three\n+THREE\n",
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    fake_until(cx, "the second write's index text", |cx| {
        snapshot_ready(&h, cx, id)
    });
    assert_eq!(
        index_text_of(&h, cx, id).as_deref(),
        Some("one\nTWO\nTHREE\n")
    );
}

#[gpui::test]
fn overtaking_refresh_ignores_the_older_ls_files_answer(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    fake_until(cx, "initial originals cached", |cx| {
        snapshot_ready(&h, cx, id)
            && index_text_of(&h, cx, id).as_deref() == Some("one\ntwo\nthree\n")
    });

    let ls_done = h
        .window
        .update(cx, |wb, _, _| wb.quick_diffs.ls_files_done_for_test())
        .unwrap();
    let ls_before = ls_done.load(std::sync::atomic::Ordering::SeqCst);
    // R1 starts while git still has K1; stop when its ls-files task has finished on the
    // background side, before its callback ran on the UI side.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    step_until(&h, cx, "R1 ls-files background task done", |_h, _cx| {
        ls_done.load(std::sync::atomic::Ordering::SeqCst) > ls_before
    });

    // Git moves to K2 and R2 starts before R1's callback can run.
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n",
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();

    // R1's callback (holding K1) runs while R2 is unresolved: it must not clear pending or
    // hand out O1's index text. Step task by task to catch any early resolution.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let ready = snapshot_ready(&h, cx, id)
            && index_text_of(&h, cx, id).as_deref() == Some("one\nTWO\nthree\n")
            && !index_pending(&h, cx, id);
        if ready {
            break;
        }
        assert!(
            index_pending(&h, cx, id),
            "overtaken refresh cleared pending early"
        );
        assert_eq!(index_text_of(&h, cx, id), None);
        assert!(!snapshot_ready(&h, cx, id));
        if !cx.executor().tick() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(Instant::now() < deadline, "timed out waiting for R2");
    }
    assert_eq!(
        index_text_of(&h, cx, id).as_deref(),
        Some("one\nTWO\nthree\n")
    );
}

#[gpui::test]
fn failed_ls_files_serves_no_old_index_text_and_recovers(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\n");
    git(&h.dir, &["add", "a.txt"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    fake_until(cx, "initial staged originals cached", |cx| {
        snapshot_ready(&h, cx, id)
            && index_text_of(&h, cx, id).as_deref() == Some("ONE\ntwo\n")
            && has_staged(&h, cx, id)
    });

    std::fs::write(h.dir.join(".git").join("index"), b"not an index").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    assert_eq!(index_text_of(&h, cx, id), None);
    assert!(!has_staged(&h, cx, id));
    assert!(!snapshot_ready(&h, cx, id));

    step_until(
        &h,
        cx,
        "failed ls-files handled without wedging",
        |h, cx| !index_pending(h, cx, id),
    );
    assert_eq!(index_text_of(&h, cx, id), None);
    assert!(!snapshot_ready(&h, cx, id));

    git(&h.dir, &["read-tree", "HEAD"]);
    git(&h.dir, &["add", "a.txt"]);
    status_refresh(&h, cx);
    fake_until(cx, "index text recovered after a later refresh", |cx| {
        index_text_of(&h, cx, id).as_deref() == Some("ONE\ntwo\n") && snapshot_ready(&h, cx, id)
    });
}

#[gpui::test]
fn a_document_opened_during_refresh_gets_its_own_snapshot(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "a1\n");
    h.file("b.txt", "b1\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "a2\n");
    h.file("b.txt", "B1\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id_a = doc_id(&h, cx);
    pause(cx);
    step_until(&h, cx, "a.txt initial snapshot", |h, cx| {
        snapshot_ready(h, cx, id_a)
    });

    let reads_before = original_reads(&h, cx);
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a1\n+A1\n",
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    step_until(&h, cx, "a.txt re-read spawned", |h, cx| {
        original_reads(h, cx) > reads_before
    });

    // b.txt is opened while a.txt's re-read is still in flight.
    h.open(cx, &h.dir.join("b.txt"));
    let id_b = doc_id(&h, cx);
    assert_ne!(id_a, id_b);
    pause(cx);
    step_until(
        &h,
        cx,
        "b.txt's own snapshot during a.txt's refresh",
        |h, cx| {
            index_text_of(h, cx, id_b).as_deref() == Some("b1\n") && snapshot_ready(h, cx, id_b)
        },
    );
    step_until(&h, cx, "a.txt fresh original after the re-read", |h, cx| {
        index_text_of(h, cx, id_a).as_deref() == Some("A1\n") && snapshot_ready(h, cx, id_a)
    });
    assert_eq!(
        index_text_of(&h, cx, id_b).as_deref(),
        Some("b1\n"),
        "the older refresh must not disturb a file opened during it"
    );
}

#[gpui::test]
fn closing_a_document_during_a_reread_keeps_caches_released(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nchanged\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    step_until(&h, cx, "initial snapshot ready", |h, cx| {
        snapshot_ready(h, cx, id)
    });

    let reads_before = original_reads(&h, cx);
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-one\n+ONE\n two\n",
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    step_until(&h, cx, "re-read spawned", |h, cx| {
        original_reads(h, cx) > reads_before
    });
    h.window
        .update(cx, |wb, _, _| wb.forget_document(id))
        .unwrap();
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.doc(id).is_none())
            .unwrap()
    );
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.quick_diffs.cached_for_test(id))
            .unwrap(),
        (false, false, false)
    );
    assert!(!index_pending(&h, cx, id));
}

#[gpui::test]
fn renaming_a_document_during_refresh_reads_the_new_paths_original(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "one\nA\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    fake_until(cx, "initial index original cached", |cx| {
        index_text_of(&h, cx, id).as_deref() == Some("one\ntwo\n") && snapshot_ready(&h, cx, id)
    });

    let reads_before = original_reads(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    step_until(&h, cx, "re-read for a.txt spawned", |h, cx| {
        original_reads(h, cx) > reads_before
    });

    // Rename while the a.txt re-read is queued and before it runs.
    let from = h.dir.join("a.txt");
    let to = h.dir.join("c.txt");
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&from, &from))
        .unwrap();
    git(&h.dir, &["mv", "a.txt", "c.txt"]);
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &from, &to, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(
        index_text_of(&h, cx, id).as_deref(),
        Some("one\ntwo\n"),
        "renamed file must get c.txt's index original, not the stale a.txt read"
    );
    step_until(&h, cx, "snapshot for the renamed path", |h, cx| {
        snapshot_ready(h, cx, id) && !index_pending(h, cx, id)
    });
    assert_eq!(marks(&h, cx), [(Modified, 1..2, false)]);
}

#[gpui::test]
fn format_on_save_modifications_waits_for_index_text_during_refresh(cx: &mut TestAppContext) {
    let h = fake::setup(cx, &[]);
    init_repo(&h.dir);
    h.file("a.rs", "one  \ntwo  \nthree  \n");
    commit_all(&h.dir, "first");
    let p = h.file("a.rs", "one  \nTWO  \nthree  \n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &p);
    fake::ready(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{ "editor.formatOnSave": true, "editor.formatOnSaveMode": "modifications" }"#,
                ))
                .unwrap()
        })
        .unwrap();
    pause(cx);
    let id = doc_id(&h, cx);
    fake_until(cx, "initial index text cached", |cx| {
        index_text_of(&h, cx, id).as_deref() == Some("one  \ntwo  \nthree  \n")
            && snapshot_ready(&h, cx, id)
    });

    let reads_before = original_reads(&h, cx);
    apply_index_patch(
        &h,
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n one  \n-two  \n+TWO  \n three  \n",
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx)
        })
        .unwrap();
    step_until(&h, cx, "index re-read spawned", |h, cx| {
        original_reads(h, cx) > reads_before
    });
    assert_eq!(index_text_of(&h, cx, id), None);

    cx.simulate_keystrokes(h.any, "cmd-s");
    fake_until(cx, "save during the refresh", |_cx| {
        std::fs::read_to_string(&p).unwrap() == "one  \nTWO  \nthree  \n"
    });
    let during_log: Vec<_> = fake::server_log(&h, cx)
        .into_iter()
        .filter(|l| {
            l.starts_with("textDocument/rangeFormatting")
                || l.starts_with("textDocument/formatting")
        })
        .collect();
    assert!(
        during_log.is_empty(),
        "modifications format-on-save must not format from a stale index text: {during_log:?}"
    );

    step_until(&h, cx, "fresh index text after the refresh", |h, cx| {
        !index_pending(h, cx, id)
            && index_text_of(h, cx, id).as_deref() == Some("one  \nTWO  \nthree  \n")
    });
    // Line 3 becomes modified relative to the new index (lines 1 and 2 now match the new
    // index): modifications mode formats only line 3.
    fake::set_text(&h, cx, "one  \nTWO  \nTHREE  \n");
    pause(cx);
    step_until(&h, cx, "snapshot after editing line 3", |h, cx| {
        snapshot_ready(h, cx, id)
    });
    cx.simulate_keystrokes(h.any, "cmd-s");
    fake_until(cx, "second save with fresh index text", |_cx| {
        std::fs::read_to_string(&p).unwrap() == "one  \nTWO  \nTHREE\n"
    });
    let ranges: Vec<_> = fake::server_log(&h, cx)
        .into_iter()
        .filter(|l| l.starts_with("textDocument/rangeFormatting"))
        .collect();
    assert_eq!(ranges.len(), 1, "{ranges:?}");
    assert!(ranges[0].contains(r#""line":2"#), "{ranges:?}");
}

/// Calling `refresh_scm` while its `git status` is still running takes the `refresh_again`
/// branch: it must re-suspend quick-diff index text (bump `refresh_seq` so `ls-files` answers
/// from before it cannot unlock index text) rather than only queueing a second status.
#[gpui::test]
fn refresh_scm_during_a_running_status_re_suspends_index_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\n");
    commit_all(&h.dir, "first");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    let id = doc_id(&h, cx);
    pause(cx);
    step_until(&h, cx, "initial index text cached", |h, cx| {
        snapshot_ready(h, cx, id)
            && index_text_of(h, cx, id).as_deref() == Some("one\ntwo\nthree\n")
    });
    assert!(!index_pending(&h, cx, id));

    // K1: an index write before the status refresh.
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n",
    );

    // Two calls in one synchronous main-thread turn: no executor task can run between them,
    // so the first status is provably still running at the second call.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_scm(window, cx);
            assert!(wb.scm_refreshing_for_test(), "status #1 started");
            let seq1 = wb.quick_diffs.refresh_seq_for_test();
            wb.refresh_scm(window, cx);
            assert!(
                wb.scm_refreshing_for_test(),
                "the second call did not queue a status instead of starting one now"
            );
            assert!(
                wb.quick_diffs.refresh_seq_for_test() > seq1,
                "refresh_scm during a running status did not re-suspend quick-diff index text"
            );
            assert!(wb.quick_diffs.index_pending_for_test(id));
            assert_eq!(wb.quick_diffs.index_text_for_test(id), None);
        })
        .unwrap();

    // K2 lands while status #1 (and then the queued refresh) runs: once they settle, only
    // K2's index text is handed out and the pending gate lifts.
    apply_index_patch(
        &h,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n TWO\n-three\n+THREE\n",
    );
    step_until(
        &h,
        cx,
        "the queued status and quick diff to settle",
        |h, cx| {
            !h.window
                .update(cx, |wb, _, _| wb.scm_refreshing_for_test())
                .unwrap()
                && !index_pending(h, cx, id)
                && index_text_of(h, cx, id).as_deref() == Some("one\nTWO\nTHREE\n")
        },
    );
    assert_eq!(
        index_text_of(&h, cx, id).as_deref(),
        Some("one\nTWO\nTHREE\n")
    );
}
