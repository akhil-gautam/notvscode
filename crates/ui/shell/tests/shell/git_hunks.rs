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
fn staging_right_after_an_edit_diffs_the_new_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed(&h, cx);
    // An edit the quick diff has not seen yet: its changes are not for this text.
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
    until(&h, cx, "staged", |h, _| index(h) != HEAD);
    assert_eq!(index(&h), "one\ntwo\nthree\nfour\nfive\n");
}
