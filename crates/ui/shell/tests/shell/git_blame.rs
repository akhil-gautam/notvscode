//! Git blame: the status bar item and the editor annotation for the cursor lines, read once
//! per file and commit, found for edited lines through the quick diff; and the toggles.
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext, point, px};
use nv_editor::InjectOwner;
use nv_shell::diff_editor::{Change, Side};
use nv_shell::statusbar::Align;
use nv_text::{SelRange, Selections};
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn user_settings(h: &Harness) -> String {
    std::fs::read_to_string(h.dir.join("user").join("settings.json")).unwrap_or_default()
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn until(
    h: &Harness,
    cx: &mut TestAppContext,
    what: &str,
    f: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..200 {
        cx.run_until_parked();
        if f(h, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("timed out: {what}");
}

fn cursor_at(h: &Harness, cx: &mut TestAppContext, at: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(Selections::from_ranges(vec![SelRange::cursor(at)], 0))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn blame_item(h: &Harness, cx: &mut TestAppContext) -> Option<nv_shell::statusbar::StatusEntry> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.status_entries(cx)
                .visible(Align::Right)
                .into_iter()
                .find(|e| e.id == "git.blame")
                .cloned()
        })
        .unwrap()
}

fn blame_text(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    blame_item(h, cx).map(|e| e.text)
}

fn tooltip(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    blame_item(h, cx).and_then(|e| e.tooltip)
}

fn reads(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window
        .update(cx, |wb, _, _| wb.git_blame_reads())
        .unwrap()
}

fn annotations(h: &Harness, cx: &mut TestAppContext) -> Vec<(usize, String)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .injections()
                .filter(|(o, _)| *o == InjectOwner::GIT_BLAME)
                .map(|(_, i)| (i.offset, i.text.to_string()))
                .collect()
        })
        .unwrap()
}

/// `a.txt` with four lines, line 2 changed by a second commit; opened.
fn two_commits(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    two_commits_saying(h, cx, "second commit")
}

/// [`two_commits`] with `second` as the second commit's message.
fn two_commits_saying(h: &Harness, cx: &mut TestAppContext, second: &str) -> std::path::PathBuf {
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first commit");
    h.file("a.txt", "one\nTWO\nthree\nfour\n");
    commit_all(&h.dir, second);
    open_folder(h, cx, &h.dir);
    let p = h.dir.join("a.txt");
    h.open(cx, &p);
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    p
}

#[gpui::test]
fn the_status_bar_shows_the_blame_of_the_cursor_line_and_updates_on_move(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 1);
    until(&h, cx, "blame of line 1", |h, cx| {
        tooltip(h, cx).is_some_and(|t| t.contains("first commit"))
    });
    let item = blame_item(&h, cx).unwrap();
    assert!(
        item.text.starts_with("$(git-commit) Test ("),
        "{}",
        item.text
    );
    assert_eq!(item.command, Some("git.viewCommit"));
    assert!(item.tooltip.unwrap().contains("Test <test@example.com>"));
    // Line 2 is the second commit's.
    cursor_at(&h, cx, 4);
    until(&h, cx, "blame of line 2", |h, cx| {
        tooltip(h, cx).is_some_and(|t| t.contains("second commit"))
    });
    assert_eq!(
        reads(&h, cx),
        1,
        "moving the cursor never reads the blame again"
    );
}

#[gpui::test]
fn an_edit_never_reads_the_blame_again_and_lines_keep_their_commits(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 1);
    until(&h, cx, "blame", |h, cx| blame_text(h, cx).is_some());
    // Two lines inserted above: the old line 2 is now line 4.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "x\ny\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    // "TWO" starts at byte 4 + 4.
    cursor_at(&h, cx, 8);
    until(&h, cx, "mapped blame", |h, cx| {
        tooltip(h, cx).is_some_and(|t| t.contains("second commit"))
    });
    // An inserted line is not committed yet.
    cursor_at(&h, cx, 0);
    until(&h, cx, "not committed", |h, cx| {
        blame_text(h, cx).is_some_and(|t| t.ends_with("Not Committed Yet"))
    });
    assert_eq!(reads(&h, cx), 1);
}

#[gpui::test]
fn uncommitted_lines_say_not_committed_yet_and_staged(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first commit");
    // Line 1 staged, line 3 changed on top.
    h.file("a.txt", "ONE\ntwo\nthree\nfour\n");
    git(&h.dir, &["add", "a.txt"]);
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cursor_at(&h, cx, 1);
    cursor_at(&h, cx, 0);
    until(&h, cx, "staged", |h, cx| {
        blame_text(h, cx).is_some_and(|t| t.ends_with("Not Committed Yet (Staged)"))
    });
    cursor_at(&h, cx, 9);
    until(&h, cx, "unstaged", |h, cx| {
        blame_text(h, cx).is_some_and(|t| t.ends_with("Not Committed Yet"))
    });
    cursor_at(&h, cx, 4);
    until(&h, cx, "committed", |h, cx| {
        tooltip(h, cx).is_some_and(|t| t.contains("first commit"))
    });
    let item = blame_item(&h, cx).unwrap();
    assert_eq!(item.command, Some("git.viewCommit"));
}

#[gpui::test]
fn the_editor_decoration_is_off_by_default_and_follows_the_cursor_lines(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 1);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    assert_eq!(annotations(&h, cx), []);
    cursor_at(&h, cx, 5);
    // The setting alone shows it: no cursor move after it.
    settings(&h, cx, r#"{"git.blame.editorDecoration.enabled": true}"#);
    until(&h, cx, "annotation", |h, cx| !annotations(h, cx).is_empty());
    let a = annotations(&h, cx);
    assert_eq!(a.len(), 1);
    // The end of line 2 ("TWO\n" ends at 7), after a margin.
    assert_eq!(a[0].0, 7);
    assert!(
        a[0].1
            .trim_start_matches('\u{a0}')
            .contains("second commit"),
        "{:?}",
        a[0].1
    );
    // Two cursors on two lines: two annotations; two on one line: one.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(Selections::from_ranges(
                        vec![
                            SelRange::cursor(0),
                            SelRange::cursor(1),
                            SelRange::cursor(9),
                        ],
                        0,
                    ))
                })
            });
        })
        .unwrap();
    until(&h, cx, "two lines", |h, cx| annotations(h, cx).len() == 2);
    // Off again: gone.
    settings(&h, cx, "{}");
    until(&h, cx, "gone", |h, cx| annotations(h, cx).is_empty());
}

#[gpui::test]
fn toggle_commands_flip_the_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    settings(&h, cx, "{}");
    run(&h, cx, "git.blame.toggleEditorDecoration");
    assert!(
        user_settings(&h).contains(r#""git.blame.editorDecoration.enabled": true"#),
        "{}",
        user_settings(&h)
    );
    run(&h, cx, "git.blame.toggleEditorDecoration");
    assert!(
        !user_settings(&h).contains("editorDecoration"),
        "{}",
        user_settings(&h)
    );
    // The status bar item is on by default: toggling writes false, and again removes it.
    cursor_at(&h, cx, 1);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    run(&h, cx, "git.blame.toggleStatusBarItem");
    assert!(
        user_settings(&h).contains(r#""git.blame.statusBarItem.enabled": false"#),
        "{}",
        user_settings(&h)
    );
    // Gone at once, not at the next cursor move.
    assert_eq!(blame_text(&h, cx), None);
    run(&h, cx, "git.blame.toggleStatusBarItem");
    assert!(
        !user_settings(&h).contains("statusBarItem"),
        "{}",
        user_settings(&h)
    );
    until(&h, cx, "item back", |h, cx| blame_text(h, cx).is_some());
}

#[gpui::test]
fn blame_is_hidden_for_untracked_files_and_without_a_repository_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    let p = h.file("new.txt", "fresh\n");
    h.open(cx, &p);
    cursor_at(&h, cx, 0);
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    cursor_at(&h, cx, 1);
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(blame_text(&h, cx), None);
}

#[gpui::test]
fn a_new_head_reads_the_blame_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = two_commits(&h, cx);
    cursor_at(&h, cx, 1);
    until(&h, cx, "blame", |h, cx| blame_text(h, cx).is_some());
    assert_eq!(reads(&h, cx), 1);
    // A commit that changes nothing in the file still moves HEAD: the blame is read again.
    git(
        &h.dir,
        &["commit", "-q", "--allow-empty", "-m", "third commit"],
    );
    let _ = p;
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cursor_at(&h, cx, 5);
    until(&h, cx, "new head", |h, cx| reads(h, cx) == 2);
    until(&h, cx, "blame", |h, cx| {
        tooltip(h, cx).is_some_and(|t| t.contains("second commit"))
    });
    assert_eq!(reads(&h, cx), 2);
}

fn insert_at(h: &Harness, cx: &mut TestAppContext, at: usize, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range: at..at,
                        new_text: text,
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn annotations_of(h: &Harness, cx: &mut TestAppContext, file: &str) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .filter(|d| d.path.as_ref().is_some_and(|p| p.ends_with(file)))
                .map(|d| {
                    d.primary_view()
                        .read(cx)
                        .editor()
                        .injections()
                        .filter(|(o, _)| *o == InjectOwner::GIT_BLAME)
                        .count()
                })
                .sum()
        })
        .unwrap()
}

#[gpui::test]
fn the_annotation_leaves_a_document_that_is_not_the_active_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    h.file("b.txt", "bee\nsea\n");
    commit_all(&h.dir, "third commit");
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    settings(&h, cx, r#"{"git.blame.editorDecoration.enabled": true}"#);
    cursor_at(&h, cx, 5);
    until(&h, cx, "annotation", |h, cx| {
        annotations_of(h, cx, "a.txt") == 1
    });
    let b = h.dir.join("b.txt");
    h.open(cx, &b);
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    cursor_at(&h, cx, 5);
    until(&h, cx, "b's annotation", |h, cx| {
        annotations_of(h, cx, "b.txt") == 1
    });
    assert_eq!(annotations_of(&h, cx, "a.txt"), 0);
    // Back to a: b, no longer active, loses its annotation (no load in between to clear it).
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    cursor_at(&h, cx, 5);
    until(&h, cx, "a's annotation", |h, cx| {
        annotations_of(h, cx, "a.txt") == 1
    });
    assert_eq!(annotations_of(&h, cx, "b.txt"), 0);
    // `a.txt` is still open (not a preview that b replaced).
    let open = h
        .window
        .update(cx, |wb, _, _| {
            wb.documents
                .iter()
                .any(|d| d.path.as_ref().is_some_and(|p| p.ends_with("a.txt")))
        })
        .unwrap();
    assert!(open);
}

#[gpui::test]
fn an_edit_hides_the_blame_until_its_diff_lands(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 5);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    insert_at(&h, cx, 0, "x");
    // The old line's commit is not shown for the new text while its diff is pending.
    assert_eq!(blame_text(&h, cx), None);
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    until(&h, cx, "item again", |h, cx| blame_text(h, cx).is_some());
}

#[gpui::test]
fn a_selection_that_is_not_empty_at_the_start_does_not_hide_the_blame(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 5);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    // Head at 0 with the anchor elsewhere: not the empty selection at 1:1.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(Selections::from_ranges(
                        vec![SelRange {
                            anchor: 3,
                            head: 0,
                            ..SelRange::cursor(0)
                        }],
                        0,
                    ))
                })
            });
        })
        .unwrap();
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
}

#[gpui::test]
fn each_whitespace_mode_keeps_its_own_blame(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 5);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    assert_eq!(reads(&h, cx), 1);
    settings(&h, cx, r#"{"git.blame.ignoreWhitespace": true}"#);
    until(&h, cx, "the other mode", |h, cx| reads(h, cx) == 2);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    // Back: the first mode's blame is still there.
    settings(&h, cx, "{}");
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(reads(&h, cx), 2);
}

fn tab_title(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .and_then(|d| d.diff.as_ref())
                .map(|d| d.change.title.clone())
        })
        .unwrap()
}

#[gpui::test]
fn opening_a_root_commit_compares_it_with_the_empty_tree(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "the first commit");
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    cursor_at(&h, cx, 5);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    let hash = git(&h.dir, &["rev-parse", "--short=7", "HEAD"]);
    run(&h, cx, "git.viewCommit");
    until(&h, cx, "the commit tab", |h, cx| tab_title(h, cx).is_some());
    assert_eq!(
        tab_title(&h, cx).unwrap(),
        format!("{} - the first commit", hash.trim())
    );
    // Everything in it was added: the original side is empty.
    until(&h, cx, "laid out", |h, cx| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_document()
                    .and_then(|d| d.diff.as_ref())
                    .is_some_and(|d| d.editor.read(cx).laid.base.is_some())
            })
            .unwrap()
    });
    let base = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            d.editor.read(cx).laid.base.clone().unwrap()
        })
        .unwrap();
    assert_eq!(base.as_str(), "");
}

fn open_diff(h: &Harness, cx: &mut TestAppContext, original: Side, modified: Side) {
    let file = h.dir.join("a.txt");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_change(
                Change {
                    file: file.clone(),
                    head_path: file,
                    original: Some(original),
                    modified,
                    title: "a.txt (diff)".into(),
                },
                nv_workspace::OpenMode::Preview,
                window,
                cx,
            )
        })
        .unwrap();
    until(h, cx, "diff laid out", |h, cx| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_document()
                    .and_then(|d| d.diff.as_ref())
                    .is_some_and(|d| d.editor.read(cx).laid.base.is_some())
            })
            .unwrap()
    });
}

fn pane_cursor(h: &Harness, cx: &mut TestAppContext, at: usize) {
    pane_cursor_unparked(h, cx, at);
    cx.run_until_parked();
}

/// [`pane_cursor`] without running the executor: for a test that bounds its own run.
fn pane_cursor_unparked(h: &Harness, cx: &mut TestAppContext, at: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let de = wb
                .active_document()
                .unwrap()
                .diff
                .as_ref()
                .unwrap()
                .editor
                .clone();
            let m = de.read(cx).modified.clone();
            m.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(Selections::from_ranges(vec![SelRange::cursor(at)], 0))
                })
            });
        })
        .unwrap();
}

#[gpui::test]
fn the_modified_side_of_a_working_tree_diff_is_blamed_by_the_files_lines(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    // Line 1 changed in the working tree: the pane has the old line first (removed row),
    // then the new one, then `TWO`.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range: 0..3,
                        new_text: "uno".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    open_diff(&h, cx, Side::Index, Side::WorkingTree);
    // `TWO` is line 2 of the file, whatever row it is on in the pane.
    let text = h
        .window
        .update(cx, |wb, _, cx| {
            let de = wb
                .active_document()
                .unwrap()
                .diff
                .as_ref()
                .unwrap()
                .editor
                .clone();
            de.read(cx).modified.read(cx).editor().text()
        })
        .unwrap();
    pane_cursor(&h, cx, text.find("TWO").unwrap() + 1);
    until(&h, cx, "the blame of line 2", |h, cx| {
        blame_text(h, cx).is_some_and(|t| t.contains("second commit") || t.contains("You"))
            || tooltip(h, cx).is_some_and(|t| t.contains("second commit"))
    });
    // The changed line has not been committed.
    pane_cursor(&h, cx, text.find("uno").unwrap() + 1);
    until(&h, cx, "not committed", |h, cx| {
        blame_text(h, cx).is_some_and(|t| t.contains("Not Committed Yet"))
    });
}

#[gpui::test]
fn the_staged_diffs_git_document_is_not_blamed(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    h.file("a.txt", "one\nTWO\nthree\nfour\nfive\n");
    git(&h.dir, &["add", "a.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    open_diff(&h, cx, Side::Head, Side::Index);
    pane_cursor(&h, cx, 5);
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(blame_text(&h, cx), None);
}

#[gpui::test]
fn a_settings_page_has_no_blame(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 5);
    until(&h, cx, "item", |h, cx| blame_text(h, cx).is_some());
    run(&h, cx, "workbench.action.openSettings");
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(blame_text(&h, cx), None);
}

#[gpui::test]
fn a_reply_for_an_older_head_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_commits(&h, cx);
    cursor_at(&h, cx, 5);
    // The read for the first HEAD is in flight when HEAD moves.
    git(
        &h.dir,
        &["commit", "-q", "--allow-empty", "-m", "third commit"],
    );
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cursor_at(&h, cx, 6);
    until(&h, cx, "the blame of the new head", |h, cx| {
        reads(h, cx) >= 2 && tooltip(h, cx).is_some_and(|t| t.contains("second commit"))
    });
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // One read per HEAD, and the item is the new HEAD's blame of the line.
    assert_eq!(reads(&h, cx), 2);
    assert!(tooltip(&h, cx).unwrap().contains("second commit"));
}

#[gpui::test]
fn the_same_document_in_two_groups_shows_the_annotation_in_the_active_group_only(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    two_commits(&h, cx);
    settings(&h, cx, r#"{"git.blame.editorDecoration.enabled": true}"#);
    cursor_at(&h, cx, 5);
    until(&h, cx, "annotation", |h, cx| !annotations(h, cx).is_empty());
    run(&h, cx, "workbench.action.splitEditor");
    cx.run_until_parked();
    // Every view of the document, and whether it is the one with the cursor.
    let views = |h: &Harness, cx: &mut TestAppContext| -> Vec<(bool, usize)> {
        h.window
            .update(cx, |wb, _, cx| {
                let d = wb
                    .documents
                    .iter()
                    .find(|d| d.path.as_ref().is_some_and(|p| p.ends_with("a.txt")))
                    .unwrap();
                let cursor = d.cursor_view().clone();
                d.views()
                    .map(|(_, v)| {
                        let n = v
                            .read(cx)
                            .editor()
                            .injections()
                            .filter(|(o, _)| *o == InjectOwner::GIT_BLAME)
                            .count();
                        (*v == cursor, n)
                    })
                    .collect()
            })
            .unwrap()
    };
    until(&h, cx, "the annotation in the cursor view only", |h, cx| {
        let v = views(h, cx);
        v.len() == 2 && v.iter().all(|(cursor, n)| *n == usize::from(*cursor))
    });
    // Focus moves between the groups with the selections of both views equal: the annotation
    // goes with it, each time.
    let mut annotated = Vec::new();
    for command in [
        "workbench.action.focusFirstEditorGroup",
        "workbench.action.focusSecondEditorGroup",
    ] {
        run(&h, cx, command);
        until(&h, cx, "the annotation follows the focus", |h, cx| {
            let v = views(h, cx);
            v.len() == 2 && v.iter().all(|(cursor, n)| *n == usize::from(*cursor))
        });
        annotated.push(views(&h, cx).iter().position(|(cursor, _)| *cursor));
    }
    assert_ne!(annotated[0], annotated[1], "the cursor view changed");
    // And back: refocusing the first group puts the annotation where it was.
    run(&h, cx, "workbench.action.focusFirstEditorGroup");
    until(&h, cx, "the annotation is back", |h, cx| {
        let v = views(h, cx);
        v.len() == 2 && v.iter().all(|(cursor, n)| *n == usize::from(*cursor))
    });
    assert_eq!(
        views(&h, cx).iter().position(|(cursor, _)| *cursor),
        annotated[0],
        "refocus"
    );
}

/// The window point on the annotation of the cursor line (`TWO`, offsets 4..7), or on the
/// text far from it.
fn annotation_point(
    h: &Harness,
    cx: &mut TestAppContext,
    on_annotation: bool,
) -> gpui::Point<gpui::Pixels> {
    let _ = h.bounds(cx, "hover-widget");
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let a = v.line_box(6).unwrap();
            // The annotation follows the text after a 50px margin; the start of line 1 is text.
            let (x, y) = if on_annotation {
                (a.x + 30.0, (a.top + a.bottom) / 2.0)
            } else {
                (a.x - 10.0, (a.top + a.bottom) / 2.0 - 18.0)
            };
            origin + point(px(x), px(y))
        })
        .unwrap()
}

fn move_mouse(h: &Harness, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
}

fn hover_rows(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.hover_widget().map(|w| w.read(cx).text().join("\n"))
        })
        .unwrap()
}

fn refreshes(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window.update(cx, |wb, _, _| wb.scm_refreshes()).unwrap()
}

fn logs(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window.update(cx, |wb, _, _| wb.git_blame_logs()).unwrap()
}

fn annotated(cx: &mut TestAppContext) -> Harness {
    let h = setup(cx);
    two_commits(&h, cx);
    settings(&h, cx, r#"{"git.blame.editorDecoration.enabled": true}"#);
    cursor_at(&h, cx, 5);
    until(&h, cx, "annotation", |h, cx| !annotations(h, cx).is_empty());
    h
}

#[gpui::test]
fn resting_on_an_annotation_shows_the_commit_as_markdown(cx: &mut TestAppContext) {
    let h = annotated(cx);
    // Let the setup's own refreshes (a late watcher event) land: count from here.
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let refreshes_before = refreshes(&h, cx);
    let at = annotation_point(&h, cx, true);
    move_mouse(&h, cx, at);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    until(&h, cx, "the hover", |h, cx| {
        hover_rows(h, cx).is_some_and(|t| t.contains("second commit") && t.contains("file changed"))
    });
    let t = hover_rows(&h, cx).unwrap();
    // The author, and the links by their words.
    assert!(t.contains("Test"), "{t}");
    assert!(t.contains("Copy") && t.contains("Settings"), "{t}");
    assert_eq!(logs(&h, cx), 1);
    // The hover's log is a read: it does not start a status refresh.
    assert_eq!(refreshes(&h, cx), refreshes_before, "no status refresh");
    // The same commit again: the log is kept per commit and asks nothing.
    let away = annotation_point(&h, cx, false);
    move_mouse(&h, cx, away);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    move_mouse(&h, cx, at);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    until(&h, cx, "the hover again", |h, cx| {
        hover_rows(h, cx).is_some()
    });
    assert_eq!(logs(&h, cx), 1);
}

#[gpui::test]
fn leaving_the_annotation_before_the_delay_shows_nothing_and_reads_nothing(
    cx: &mut TestAppContext,
) {
    let h = annotated(cx);
    let at = annotation_point(&h, cx, true);
    move_mouse(&h, cx, at);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    let at = annotation_point(&h, cx, false);
    move_mouse(&h, cx, at);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(hover_rows(&h, cx), None);
    assert_eq!(logs(&h, cx), 0);
}

#[gpui::test]
fn the_copy_commit_hash_link_puts_the_hash_on_the_clipboard(cx: &mut TestAppContext) {
    let h = annotated(cx);
    let hash = git(&h.dir, &["log", "-1", "--format=%H"])
        .trim()
        .to_string();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command_link_for_test(
                &format!("command:git.copyContentToClipboard?%5B%22{hash}%22%5D"),
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(hash));
}

fn diffs(h: &Harness, cx: &mut TestAppContext) -> u64 {
    h.window
        .update(cx, |wb, _, _| wb.git_blame_diffs())
        .unwrap()
}

#[gpui::test]
fn a_working_tree_tabs_text_is_diffed_once_per_layout_and_not_while_blame_is_off(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    two_commits(&h, cx);
    // Both blame settings off: opening the tab and moving in it diff nothing for blame.
    settings(
        &h,
        cx,
        r#"{"git.blame.statusBarItem.enabled": false, "git.blame.editorDecoration.enabled": false}"#,
    );
    open_diff(&h, cx, Side::Index, Side::WorkingTree);
    pane_cursor(&h, cx, 5);
    pane_cursor(&h, cx, 6);
    assert_eq!(diffs(&h, cx), 0);
    // On: one diff for this layout, however many events follow. From here every run of the
    // executor is bounded (`tick` for at most 500 turns), so a guard that is gone ends in a
    // failed assertion on the count and never in a loop: `run_until_parked` would not return
    // while a diff keeps re-arming itself.
    let bounded = |cx: &mut TestAppContext| {
        for _ in 0..500 {
            if !cx.executor().tick() {
                return;
            }
        }
        panic!("the executor was still running after 500 ticks");
    };
    let path = h.dir.join("user").join("settings.json");
    std::fs::write(&path, r#"{"git.blame.statusBarItem.enabled": true}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    pane_cursor_unparked(&h, cx, 5);
    let mut shown = false;
    for _ in 0..200 {
        bounded(cx);
        if blame_text(&h, cx).is_some() {
            shown = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(shown, "timed out: the blame");
    for _ in 0..20 {
        bounded(cx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The count from here: the layout was diffed (once or more, as a re-layout may add one),
    // and the moves that follow add none.
    let first = diffs(&h, cx);
    assert!(first >= 1, "the layout was diffed");
    for at in [6, 7, 5, 6] {
        pane_cursor_unparked(&h, cx, at);
        bounded(cx);
    }
    assert_eq!(diffs(&h, cx), first, "no diff per cursor move");
}

#[gpui::test]
fn a_status_refresh_does_not_blank_the_item_or_the_annotation(cx: &mut TestAppContext) {
    let h = annotated(cx);
    until(&h, cx, "the item", |h, cx| blame_text(h, cx).is_some());
    // The re-read the refresh starts has not landed when the blame is synced.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx);
            wb.git_blame_resync_for_test(cx);
        })
        .unwrap();
    assert!(blame_text(&h, cx).is_some(), "the item stays");
    assert_eq!(annotations(&h, cx).len(), 1, "the annotation stays");
}

#[gpui::test]
fn open_commit_with_a_hash_no_annotation_has_opens_nothing(cx: &mut TestAppContext) {
    let h = annotated(cx);
    let tabs = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.documents.len()).unwrap()
    };
    let before = tabs(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command_link_for_test(
                "command:git.viewCommit?%5B%22deadbeefdeadbeefdeadbeefdeadbeefdeadbeef%22%5D",
                window,
                cx,
            )
        })
        .unwrap();
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(tabs(&h, cx), before);
}

fn sidebar_visible(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap()
}

/// A click on `target` in a hover row of `trust`, handled as the rendered text handles it (the
/// window's root is not borrowed, as it is not in an event).
fn click_link(
    h: &Harness,
    cx: &mut TestAppContext,
    target: &str,
    trust: &nv_shell::markdown_view::LinkTrust,
) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, cx| {
        nv_shell::markdown_view::click_link_for_test(target, trust, window, cx)
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn the_blame_hover_runs_its_own_commands_and_nothing_a_commit_message_says(
    cx: &mut TestAppContext,
) {
    use nv_shell::markdown_view::LinkTrust;
    let h = setup(cx);
    let spy = "command:workbench.action.toggleSidebarVisibility";
    two_commits_saying(&h, cx, &format!("second commit [x]({spy})"));
    settings(&h, cx, r#"{"git.blame.editorDecoration.enabled": true}"#);
    cursor_at(&h, cx, 5);
    until(&h, cx, "annotation", |h, cx| !annotations(h, cx).is_empty());
    let at = annotation_point(&h, cx, true);
    move_mouse(&h, cx, at);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    until(&h, cx, "the hover", |h, cx| {
        hover_rows(h, cx).is_some_and(|t| t.contains("file changed"))
    });
    let links = h
        .window
        .update(cx, |wb, _, cx| wb.hover_widget().unwrap().read(cx).links())
        .unwrap();
    let own = LinkTrust::commands(&[
        "notvscode.git.showCommit",
        "notvscode.git.openLineOnHost",
        "git.viewCommit",
        "git.copyContentToClipboard",
        "workbench.action.openSettings",
    ]);
    assert!(!links.is_empty());
    assert!(
        links
            .iter()
            .all(|(t, trust)| *trust == own && !t.contains("toggleSidebar")),
        "{links:?}"
    );
    // The message is text: what it says about a command shows as it was written.
    assert!(
        hover_rows(&h, cx)
            .unwrap()
            .contains("toggleSidebarVisibility"),
        "{:?}",
        hover_rows(&h, cx)
    );
    // Positive control: the hover's own Copy link works under its trust.
    let hash = git(&h.dir, &["log", "-1", "--format=%H"])
        .trim()
        .to_string();
    let (copy, _) = links
        .iter()
        .find(|(t, _)| t.starts_with("command:git.copyContentToClipboard"))
        .unwrap();
    click_link(&h, cx, copy, &own);
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(hash));
    // A command outside its own does nothing, whatever put the link there.
    let before = sidebar_visible(&h, cx);
    click_link(&h, cx, spy, &own);
    assert_eq!(sidebar_visible(&h, cx), before, "the spy command ran");
    let send = "command:workbench.action.terminal.sendSequence?%5B%7B%22text%22%3A%22echo%20pwned%5Cn%22%7D%5D";
    click_link(&h, cx, send, &own);
    assert_eq!(sidebar_visible(&h, cx), before);
    // Control for the control: the same click under full trust does run it.
    click_link(&h, cx, spy, &LinkTrust::All);
    assert_ne!(sidebar_visible(&h, cx), before, "the spy command works");
}

#[gpui::test]
fn a_hover_on_another_commit_while_a_log_is_held_gets_its_details_when_it_ends(
    cx: &mut TestAppContext,
) {
    let h = annotated(cx);
    let hold = |h: &Harness, cx: &mut TestAppContext, held: bool| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.hold_blame_log_for_test(held, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    };
    hold(&h, cx, true);
    // A rests on the annotation of line 2 (the second commit).
    let a = annotation_point(&h, cx, true);
    move_mouse(&h, cx, a);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    // B: the cursor goes to line 1 (the first commit) and the pointer to its annotation.
    cursor_at(&h, cx, 1);
    until(&h, cx, "the annotation of line 1", |h, cx| {
        annotations(h, cx).first().is_some_and(|(o, _)| *o <= 3)
    });
    let _ = h.bounds(cx, "hover-widget");
    let b = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let origin = v.last_bounds().unwrap().origin;
            let l = v.line_box(1).unwrap();
            origin + point(px(l.x + 30.0), px((l.top + l.bottom) / 2.0))
        })
        .unwrap();
    move_mouse(&h, cx, b);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    assert_eq!(hover_rows(&h, cx), None, "nothing while the read is held");
    assert_eq!(logs(&h, cx), 0, "B started no second read");
    hold(&h, cx, false);
    until(&h, cx, "B's details", |h, cx| {
        hover_rows(h, cx).is_some_and(|t| t.contains("first commit") && t.contains("file changed"))
    });
    assert!(!hover_rows(&h, cx).unwrap().contains("second commit"));
}

/// Everything that is due, run inside an update of the window: the app is busy while the
/// background work finishes and its continuations run (AppKit's nested run loops).
fn park_while_busy(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |_, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    // A frame later, when the app is free: what was put off runs.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
}

#[gpui::test]
fn a_blame_that_lands_while_the_app_is_busy_still_shows(cx: &mut TestAppContext) {
    let h = setup(cx);
    settings(
        &h,
        cx,
        r#"{"git.blame.statusBarItem.enabled": false, "git.blame.editorDecoration.enabled": false}"#,
    );
    two_commits(&h, cx);
    cursor_at(&h, cx, 1);
    assert_eq!(blame_text(&h, cx), None, "blame is off");
    // Blame on: the read starts, and its result lands with the app busy.
    let path = h.dir.join("user").join("settings.json");
    std::fs::write(&path, r#"{"git.blame.statusBarItem.enabled": true}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    park_while_busy(&h, cx);
    until(&h, cx, "the blame", |h, cx| blame_text(h, cx).is_some());
}

#[gpui::test]
fn the_diff_of_a_working_tree_tab_that_lands_while_the_app_is_busy_still_blames(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    two_commits(&h, cx);
    settings(
        &h,
        cx,
        r#"{"git.blame.statusBarItem.enabled": false, "git.blame.editorDecoration.enabled": false}"#,
    );
    open_diff(&h, cx, Side::Index, Side::WorkingTree);
    pane_cursor(&h, cx, 5);
    // Blame on: the diff for this layout starts, and its result lands with the app busy.
    let path = h.dir.join("user").join("settings.json");
    std::fs::write(&path, r#"{"git.blame.statusBarItem.enabled": true}"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    park_while_busy(&h, cx);
    pane_cursor(&h, cx, 5);
    until(&h, cx, "the blame", |h, cx| blame_text(h, cx).is_some());
}
