//! Stage, revert and unstage selected ranges, against real repositories.
use crate::support;

use gpui::TestAppContext;
use nv_shell::diff_editor::{Change, Side};
use nv_text::{SelRange, Selections};
use support::{
    Harness,
    git::{commit_all, git, init_repo, open_folder},
    setup,
};

const HEAD: &str = "one\ntwo\nthree\nfour\n";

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

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn select(h: &Harness, cx: &mut TestAppContext, ranges: &[(usize, usize)]) {
    let ranges: Vec<SelRange> = ranges
        .iter()
        .map(|(a, b)| SelRange {
            anchor: *a,
            head: *b,
            ..SelRange::cursor(*b)
        })
        .collect();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| e.set_selections(Selections::from_ranges(ranges, 0)))
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn index(h: &Harness) -> String {
    git(&h.dir, &["show", ":a.txt"])
}

fn notes(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.raw_message().to_string())
                .collect()
        })
        .unwrap()
}

/// `a.txt` committed, then lines 1 and 3 changed in the working tree; opened.
fn changed(h: &Harness, cx: &mut TestAppContext) {
    init_repo(&h.dir);
    h.file("a.txt", HEAD);
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    open_folder(h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
}

#[gpui::test]
fn stage_selected_ranges_stages_only_the_selected_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(1, 1)]);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "staged", |h, _| index(h) != HEAD);
    assert_eq!(index(&h), "ONE\ntwo\nthree\nfour\n");
    // The working tree is not touched.
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "ONE\ntwo\nTHREE\nfour\n"
    );
}

#[gpui::test]
fn stage_selected_ranges_follows_every_selection(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(1, 1), (9, 9)]);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "staged", |h, _| index(h) != HEAD);
    assert_eq!(index(&h), "ONE\ntwo\nTHREE\nfour\n");
}

#[gpui::test]
fn no_change_in_the_selection_says_so(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(5, 5)]);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "message", |h, cx| !notes(h, cx).is_empty());
    assert_eq!(
        notes(&h, cx),
        ["The selection range does not contain any changes."]
    );
    assert_eq!(index(&h), HEAD);
    // The same message is one notification; nothing was reverted or saved.
    run(&h, cx, "git.revertSelectedRanges");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(h.text(cx), "ONE\ntwo\nTHREE\nfour\n");
    assert!(!h.edited(cx));
    assert_eq!(notes(&h, cx).len(), 1);
}

#[gpui::test]
fn revert_selected_ranges_restores_the_index_text_for_those_lines_and_saves(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(1, 1)]);
    run(&h, cx, "git.revertSelectedRanges");
    until(&h, cx, "reverted", |h, cx| {
        h.text(cx) == "one\ntwo\nTHREE\nfour\n"
    });
    until(&h, cx, "saved", |h, _| {
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap() == "one\ntwo\nTHREE\nfour\n"
    });
    assert!(!h.edited(cx));
    assert_eq!(index(&h), HEAD);
}

fn open_staged(h: &Harness, cx: &mut TestAppContext) {
    let file = h.dir.join("a.txt");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_change(
                Change {
                    file: file.clone(),
                    head_path: file,
                    original: Some(Side::Head),
                    modified: Side::Index,
                    title: "a.txt (Index)".into(),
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

#[gpui::test]
fn unstage_selected_ranges_moves_lines_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    // A line added too, so the change is not the same size on both sides.
    h.file("a.txt", "top\nONE\ntwo\nadded\nTHREE\nfour\n");
    git(&h.dir, &["add", "a.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    open_staged(&h, cx);
    // The modified pane: unstage the added line only (line 4, byte 13).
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
                    e.set_selections(Selections::from_ranges(vec![SelRange::cursor(13)], 0))
                })
            });
        })
        .unwrap();
    run(&h, cx, "git.unstageSelectedRanges");
    until(&h, cx, "unstaged", |h, _| {
        index(h) != "top\nONE\ntwo\nadded\nTHREE\nfour\n"
    });
    // `added` and `THREE` replaced `three`: the selected `added` goes back to what the
    // change replaced, `THREE` stays staged (the extension's `t_` pairs them line by line).
    assert_eq!(index(&h), "top\nONE\ntwo\nthree\nTHREE\nfour\n");
}

#[gpui::test]
fn the_palette_lists_each_command_by_the_editor_it_is_for(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    let lists = |h: &Harness, cx: &mut TestAppContext, id: &str| {
        h.window
            .update(cx, |wb, _, cx| {
                nv_shell::git_blame::palette_lists(id, &wb.menu_context(cx))
            })
            .unwrap()
    };
    assert!(lists(&h, cx, "git.stageSelectedRanges"));
    assert!(lists(&h, cx, "git.revertSelectedRanges"));
    assert!(!lists(&h, cx, "git.unstageSelectedRanges"));
    assert!(lists(&h, cx, "git.blame.toggleStatusBarItem"));
    assert!(!lists(&h, cx, "git.viewCommit"));
    git(&h.dir, &["add", "a.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    open_staged(&h, cx);
    assert!(!lists(&h, cx, "git.stageSelectedRanges"));
    assert!(lists(&h, cx, "git.unstageSelectedRanges"));
}

#[gpui::test]
fn staging_right_after_an_edit_waits_for_the_diff_of_the_new_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    // An edit the quick diff has not seen yet: its changes are not for this text, so the
    // command does nothing (GE 634024) until they are.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    let len = e.rope().len_bytes();
                    e.apply_edits(&[nv_text::TextEdit {
                        range: len..len,
                        new_text: "five\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    let end = h.text(cx).len() - 2;
    select(&h, cx, &[(end, end)]);
    run(&h, cx, "git.stageSelectedRanges");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(index(&h), HEAD);
    assert!(notes(&h, cx).is_empty());
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    until(&h, cx, "the diff", |h, cx| {
        select(h, cx, &[(end, end)]);
        run(h, cx, "git.stageSelectedRanges");
        index(h) != HEAD
    });
    assert_eq!(index(&h), "one\ntwo\nthree\nfour\nfive\n");
}

/// `a.txt` committed and `new.txt` left untracked and opened, with every line selected.
fn untracked(h: &Harness, cx: &mut TestAppContext) {
    init_repo(&h.dir);
    h.file("a.txt", HEAD);
    commit_all(&h.dir, "first");
    h.file("new.txt", "alpha\nbeta\n");
    open_folder(h, cx, &h.dir);
    h.open(cx, &h.dir.join("new.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    select(h, cx, &[(0, 11)]);
}

#[gpui::test]
fn revert_on_an_untracked_file_leaves_it_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    untracked(&h, cx);
    run(&h, cx, "git.revertSelectedRanges");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(h.text(cx), "alpha\nbeta\n");
    assert_eq!(
        std::fs::read_to_string(h.dir.join("new.txt")).unwrap(),
        "alpha\nbeta\n"
    );
    assert!(!h.edited(cx));
}

#[gpui::test]
fn stage_on_an_untracked_file_stages_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    untracked(&h, cx);
    run(&h, cx, "git.stageSelectedRanges");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(git(&h.dir, &["status", "--porcelain"]).trim(), "?? new.txt");
}

#[gpui::test]
fn stage_on_a_conflicted_file_leaves_the_index_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", HEAD);
    commit_all(&h.dir, "first");
    git(&h.dir, &["checkout", "-q", "-b", "topic"]);
    h.file("a.txt", "one\ntwo\nTOPIC\nfour\n");
    commit_all(&h.dir, "topic");
    git(&h.dir, &["checkout", "-q", "-"]);
    h.file("a.txt", "one\ntwo\nMAIN\nfour\n");
    commit_all(&h.dir, "main");
    // Exits 1: the merge conflicts.
    let _ = std::process::Command::new("git")
        .args(["merge", "topic"])
        .current_dir(&h.dir)
        .output();
    let before = git(&h.dir, &["ls-files", "-s"]);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    select(&h, cx, &[(0, 20)]);
    run(&h, cx, "git.stageSelectedRanges");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(git(&h.dir, &["ls-files", "-s"]), before);
}

/// HEAD `one two three four`; the index drops `two` and `three` and adds `NEW`; the Index tab
/// opened.
fn staged_deletion(h: &Harness, cx: &mut TestAppContext, content: &str) {
    init_repo(&h.dir);
    h.file(
        "a.txt",
        &HEAD.replace('\n', if content.contains('\r') { "\r\n" } else { "\n" }),
    );
    git(&h.dir, &["config", "core.autocrlf", "false"]);
    commit_all(&h.dir, "first");
    h.file("a.txt", content);
    git(&h.dir, &["add", "a.txt"]);
    open_folder(h, cx, &h.dir);
    open_staged(h, cx);
}

fn select_in_pane(h: &Harness, cx: &mut TestAppContext, from: usize, to: usize) {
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
                    e.set_selections(Selections::from_ranges(
                        vec![SelRange {
                            anchor: from,
                            head: to,
                            ..SelRange::cursor(to)
                        }],
                        0,
                    ))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn pane_text(h: &Harness, cx: &mut TestAppContext) -> String {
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
            de.read(cx).modified.read(cx).editor().text()
        })
        .unwrap()
}

#[gpui::test]
fn unstage_side_by_side_keeps_a_staged_deletion_out_of_the_blank_padding(cx: &mut TestAppContext) {
    let h = setup(cx);
    staged_deletion(&h, cx, "one\nfour\nNEW\n");
    // Two padding rows stand for the deleted lines.
    let text = pane_text(&h, cx);
    assert_eq!(text, "one\n\n\nfour\nNEW\n");
    let at = text.find("NEW").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.unstageSelectedRanges");
    until(&h, cx, "unstaged", |h, _| index(h) != "one\nfour\nNEW\n");
    assert_eq!(index(&h), "one\nfour\n");
}

#[gpui::test]
fn unstage_inline_does_not_stage_the_removed_lines_as_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    staged_deletion(&h, cx, "one\nfour\nNEW\n");
    run(&h, cx, "toggle.diff.renderSideBySide");
    let text = pane_text(&h, cx);
    let at = text.rfind("NEW").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.unstageSelectedRanges");
    until(&h, cx, "unstaged", |h, _| index(h) != "one\nfour\nNEW\n");
    assert_eq!(index(&h), "one\nfour\n");
}

#[gpui::test]
fn unstage_keeps_the_line_endings_of_a_crlf_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    staged_deletion(&h, cx, "one\r\nfour\r\nNEW\r\n");
    let text = pane_text(&h, cx);
    let at = text.find("NEW").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.unstageSelectedRanges");
    until(&h, cx, "unstaged", |h, _| {
        index(h) != "one\r\nfour\r\nNEW\r\n"
    });
    assert_eq!(index(&h), "one\r\nfour\r\n");
}

fn open_working_diff(h: &Harness, cx: &mut TestAppContext) {
    let file = h.dir.join("a.txt");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_change(
                Change {
                    file: file.clone(),
                    head_path: file,
                    original: Some(Side::Index),
                    modified: Side::WorkingTree,
                    title: "a.txt (Working Tree)".into(),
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
                    .is_some_and(|d| d.editor.read(cx).laid.modified_source.is_some())
            })
            .unwrap()
    });
}

#[gpui::test]
fn stage_selected_ranges_works_from_the_working_tree_diff_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    // The file is open too: its document and quick diff are used.
    changed(&h, cx);
    open_working_diff(&h, cx);
    let text = pane_text(&h, cx);
    let at = text.find("THREE").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "staged", |h, _| index(h) != HEAD);
    assert_eq!(index(&h), "one\ntwo\nTHREE\nfour\n");
}

#[gpui::test]
fn revert_selected_ranges_works_from_the_working_tree_diff_tab_of_a_closed_file(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", HEAD);
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    open_folder(&h, cx, &h.dir);
    open_working_diff(&h, cx);
    let text = pane_text(&h, cx);
    let at = text.find("ONE").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.revertSelectedRanges");
    until(&h, cx, "reverted", |h, _| {
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap() == "one\ntwo\nTHREE\nfour\n"
    });
    assert_eq!(index(&h), HEAD);
}

fn focus_modified_pane(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| {
            use gpui::Focusable;
            let de = wb
                .active_document()
                .unwrap()
                .diff
                .as_ref()
                .unwrap()
                .editor
                .clone();
            let m = de.read(cx).modified.clone();
            let handle = m.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_k_cmd_n_unstages_from_the_modified_pane_of_an_index_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    staged_deletion(&h, cx, "one\nfour\nNEW\n");
    let text = pane_text(&h, cx);
    let at = text.find("NEW").unwrap();
    select_in_pane(&h, cx, at, at);
    focus_modified_pane(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-n");
    until(&h, cx, "unstaged", |h, _| index(h) != "one\nfour\nNEW\n");
    assert_eq!(index(&h), "one\nfour\n");
}

// A regression guard only: the stale tab closes with the status refresh, so the check that the
// file is in the index group is not reached by this test (it asserts silence, nothing more).
#[gpui::test]
fn unstage_in_a_stale_index_tab_is_silent(cx: &mut TestAppContext) {
    let h = setup(cx);
    staged_deletion(&h, cx, "one\nfour\nNEW\n");
    let text = pane_text(&h, cx);
    let at = text.find("NEW").unwrap();
    select_in_pane(&h, cx, at, at);
    // Unstage All elsewhere: the file is no longer in the index group (the tab may go too).
    git(&h.dir, &["reset", "-q"]);
    h.window
        .update(cx, |wb, window, cx| wb.refresh_scm(window, cx))
        .unwrap();
    cx.run_until_parked();
    run(&h, cx, "git.unstageSelectedRanges");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(notes(&h, cx).is_empty(), "{:?}", notes(&h, cx));
}

#[gpui::test]
fn the_commands_do_nothing_while_a_git_operation_runs(cx: &mut TestAppContext) {
    use nv_shell::git_remote::RemoteKind;
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(1, 1)]);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_remote(
                RemoteKind::Fetch,
                "Fetching",
                |repo, p| repo.fetch(&Default::default(), p),
                |_, _, _, _| {},
                window,
                cx,
            );
            assert!(wb.git_operation_in_progress());
            wb.run_command("git.stageSelectedRanges", window, cx);
            wb.run_command("git.revertSelectedRanges", window, cx);
        })
        .unwrap();
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(index(&h), HEAD);
    assert_eq!(h.text(cx), "ONE\ntwo\nTHREE\nfour\n");
}

// ---- text that is not valid UTF-8, and a side that could not be read --------------------

/// Let background work finish: these tests assert that nothing happened.
fn settle(cx: &mut TestAppContext) {
    for _ in 0..30 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn index_bytes(h: &Harness) -> Vec<u8> {
    let out = std::process::Command::new("git")
        .args(["cat-file", "blob", ":a.txt"])
        .current_dir(&h.dir)
        .output()
        .expect("git runs");
    assert!(out.status.success());
    out.stdout
}

const LATIN1_HEAD: &[u8] = b"one\ncaf\xe9\nthree\n";
const LATIN1_WORK: &[u8] = b"ONE\ncaf\xe9\nTHREE\n";

/// `a.txt` committed as Latin-1 with an invalid UTF-8 byte, then lines 1 and 3 changed (and
/// staged when `stage`); no editor opened.
fn latin1(h: &Harness, cx: &mut TestAppContext, stage: bool) {
    init_repo(&h.dir);
    std::fs::write(h.dir.join("a.txt"), LATIN1_HEAD).unwrap();
    commit_all(&h.dir, "first");
    std::fs::write(h.dir.join("a.txt"), LATIN1_WORK).unwrap();
    if stage {
        git(&h.dir, &["add", "a.txt"]);
    }
    open_folder(h, cx, &h.dir);
}

fn open_working_diff_laid(h: &Harness, cx: &mut TestAppContext) {
    let file = h.dir.join("a.txt");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_change(
                Change {
                    file: file.clone(),
                    head_path: file,
                    original: Some(Side::Index),
                    modified: Side::WorkingTree,
                    title: "a.txt (Working Tree)".into(),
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

#[gpui::test]
fn unstage_on_a_non_utf8_index_blob_leaves_the_index_byte_identical(cx: &mut TestAppContext) {
    let h = setup(cx);
    latin1(&h, cx, true);
    open_staged(&h, cx);
    let before = index_bytes(&h);
    assert_eq!(before, LATIN1_WORK);
    let text = pane_text(&h, cx);
    let at = text.find("THREE").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.unstageSelectedRanges");
    settle(cx);
    assert_eq!(index_bytes(&h), before);
}

#[gpui::test]
fn stage_from_the_tab_of_a_closed_non_utf8_file_leaves_the_index_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    latin1(&h, cx, false);
    open_working_diff_laid(&h, cx);
    let text = pane_text(&h, cx);
    let at = text.find("THREE").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.stageSelectedRanges");
    settle(cx);
    assert_eq!(index_bytes(&h), LATIN1_HEAD);
}

#[gpui::test]
fn revert_on_the_tab_of_a_closed_non_utf8_file_leaves_the_file_byte_identical(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    latin1(&h, cx, false);
    open_working_diff_laid(&h, cx);
    let text = pane_text(&h, cx);
    let at = text.find("THREE").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.revertSelectedRanges");
    settle(cx);
    assert_eq!(std::fs::read(h.dir.join("a.txt")).unwrap(), LATIN1_WORK);
}

#[gpui::test]
fn an_index_that_cannot_be_read_makes_every_command_silent(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", HEAD);
    commit_all(&h.dir, "first");
    h.file("a.txt", "ONE\ntwo\nTHREE\nfour\n");
    open_folder(&h, cx, &h.dir);
    // The index is damaged after the status was read: `git show :a.txt` fails.
    std::fs::write(h.dir.join(".git").join("index"), b"not an index").unwrap();
    open_working_diff_laid(&h, cx);
    let exact = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_document()
                .unwrap()
                .diff
                .as_ref()
                .unwrap()
                .editor
                .read(cx)
                .laid
                .base_exact
        })
        .unwrap();
    assert!(!exact, "a failed read is not an empty index");
    let text = pane_text(&h, cx);
    let at = text.find("ONE").unwrap();
    select_in_pane(&h, cx, at, at);
    run(&h, cx, "git.revertSelectedRanges");
    settle(cx);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "ONE\ntwo\nTHREE\nfour\n"
    );
}

#[gpui::test]
fn stage_right_after_a_refresh_does_nothing_until_the_new_read_lands(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(1, 1)]);
    // The refresh drops the index text the changes were made against and starts the re-read;
    // the read cannot land before the command, which therefore has no pair to work from.
    h.window
        .update(cx, |wb, window, cx| {
            wb.refresh_quick_diffs_for_test(window, cx);
            wb.run_command("git.stageSelectedRanges", window, cx);
        })
        .unwrap();
    settle(cx);
    assert_eq!(index(&h), HEAD);
    assert!(notes(&h, cx).is_empty(), "{:?}", notes(&h, cx));
}

#[gpui::test]
fn a_second_selected_range_stage_while_the_first_runs_is_silent(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    let at = |h: &Harness, cx: &mut TestAppContext, at: usize| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.active_view().unwrap().update(cx, |v, cx| {
                    v.update_editor(cx, |e| {
                        e.set_selections(Selections::from_ranges(vec![SelRange::cursor(at)], 0))
                    })
                });
                wb.run_command("git.stageSelectedRanges", window, cx);
            })
            .unwrap();
    };
    // A stage is an operation while it runs (nothing parks the app, so its git call has not
    // finished).
    at(&h, cx, 1);
    let running = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.git_operation_in_progress())
            .unwrap()
    };
    assert!(running(&h, cx), "a stage is an operation");
    until(&h, cx, "the first stage", |h, _| index(h) != HEAD);
    settle(cx);
    assert_eq!(index(&h), "ONE\ntwo\nthree\nfour\n");
    assert!(!running(&h, cx));
    // With a write held open, the second command is silent: the index does not change.
    h.window
        .update(cx, |wb, _, _| wb.hold_git_write_for_test(true))
        .unwrap();
    assert!(running(&h, cx), "a held write is an operation");
    at(&h, cx, 9);
    settle(cx);
    assert_eq!(
        index(&h),
        "ONE\ntwo\nthree\nfour\n",
        "silent while one runs"
    );
    // Released, the same command works.
    h.window
        .update(cx, |wb, _, _| wb.hold_git_write_for_test(false))
        .unwrap();
    assert!(!running(&h, cx));
    at(&h, cx, 9);
    until(&h, cx, "the second stage", |h, _| {
        index(h) == "ONE\ntwo\nTHREE\nfour\n"
    });
}

/// A repository whose HEAD is the ASCII `one\ntwo\n` and whose working file is `bytes`, opened
/// with `files.encoding` set to `encoding`.
fn encoded(h: &Harness, cx: &mut TestAppContext, encoding: &str, bytes: &[u8]) {
    init_repo(&h.dir);
    h.file("a.txt", "one\ntwo\n");
    commit_all(&h.dir, "first");
    std::fs::write(h.dir.join("a.txt"), bytes).unwrap();
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!(r#"{{"files.encoding": "{encoding}"}}"#)).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    open_folder(h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
}

#[gpui::test]
fn staging_from_a_latin_1_document_writes_its_bytes_not_utf_8(cx: &mut TestAppContext) {
    let h = setup(cx);
    encoded(&h, cx, "windows1252", b"one\ncaf\xe9\n");
    select(&h, cx, &[(6, 6)]);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "staged", |h, _| index_bytes(h) != b"one\ntwo\n");
    assert_eq!(index_bytes(&h), b"one\ncaf\xe9\n");
    assert_eq!(
        std::fs::read(h.dir.join("a.txt")).unwrap(),
        b"one\ncaf\xe9\n"
    );
}

#[gpui::test]
fn staging_from_a_document_with_a_utf_8_bom_keeps_the_bom(cx: &mut TestAppContext) {
    let h = setup(cx);
    encoded(&h, cx, "utf8", b"\xef\xbb\xbfone\ntwo\nTHREE\n");
    select(&h, cx, &[(9, 9)]);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "staged", |h, _| index_bytes(h) != b"one\ntwo\n");
    assert_eq!(index_bytes(&h), b"\xef\xbb\xbfone\ntwo\nTHREE\n");
}

#[gpui::test]
fn staging_from_a_committed_bom_file_keeps_exactly_one_bom(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    std::fs::write(h.dir.join("a.txt"), b"\xef\xbb\xbfone\ntwo\nthree\n").unwrap();
    commit_all(&h.dir, "first");
    std::fs::write(h.dir.join("a.txt"), b"\xef\xbb\xbfone\ntwo\nTHREE\n").unwrap();
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("a.txt"));
    cx.executor()
        .advance_clock(nv_shell::quick_diff::QUICK_DIFF_DELAY);
    cx.run_until_parked();
    select(&h, cx, &[(9, 9)]);
    run(&h, cx, "git.stageSelectedRanges");
    until(&h, cx, "staged", |h, _| {
        index_bytes(h) != b"\xef\xbb\xbfone\ntwo\nthree\n"
    });
    assert_eq!(index_bytes(&h), b"\xef\xbb\xbfone\ntwo\nTHREE\n");
}

#[gpui::test]
fn a_revert_whose_diff_finishes_while_the_app_is_busy_still_happens(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    select(&h, cx, &[(1, 1)]);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("git.revertSelectedRanges", window, cx)
        })
        .unwrap();
    // The work behind the command finishes inside an update of the window.
    h.window
        .update(cx, |_, _, cx| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    // A frame later, when the app is free: the revert that was put off lands.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    until(&h, cx, "the revert", |h, cx| {
        h.text(cx) == "one\ntwo\nTHREE\nfour\n"
    });
    // It is saved too.
    until(&h, cx, "the save", |h, _| {
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap() == "one\ntwo\nTHREE\nfour\n"
    });
}
