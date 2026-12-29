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
