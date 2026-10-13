//! Git blame: the status bar item and the editor annotation for the cursor lines, read once
//! per file and commit, found for edited lines through the quick diff; and the toggles.
use crate::support;

use gpui::TestAppContext;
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
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\nthree\nfour\n");
    commit_all(&h.dir, "first commit");
    h.file("a.txt", "one\nTWO\nthree\nfour\n");
    commit_all(&h.dir, "second commit");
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
    cx.run_until_parked();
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
