//! The diff editor: Source Control rows and `git.openChange` open a change side by side,
//! read-only, rows aligned, scrolled together, and refreshed with the status.
use crate::support;

use gpui::{ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px};
use nv_editor_view::plan::LineKind;
use support::{
    Harness,
    git::{changed_repo, commit_all, init_repo, open_folder},
    setup,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The active diff tab's title and its panes' texts.
fn diff(h: &Harness, cx: &mut TestAppContext) -> (String, String, String) {
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().expect("a tab");
            let d = doc.diff.as_ref().expect("a diff tab").editor.read(cx);
            (
                doc.file_name(),
                d.original.read(cx).editor().text(),
                d.modified.read(cx).editor().text(),
            )
        })
        .unwrap()
}

/// Each pane's line backgrounds, numbers, and whether it is read-only.
type PaneLines = (
    Vec<(std::ops::Range<u32>, LineKind)>,
    Vec<Option<u32>>,
    bool,
);

fn panes(h: &Harness, cx: &mut TestAppContext) -> [PaneLines; 2] {
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let d = d.editor.read(cx);
            [&d.original, &d.modified].map(|v| {
                let v = v.read(cx);
                let decorations = v.decorations();
                (
                    decorations.lines.clone(),
                    decorations.numbers.clone().unwrap_or_default(),
                    v.editor().options.read_only,
                )
            })
        })
        .unwrap()
}

fn scroll_rows(h: &Harness, cx: &mut TestAppContext) -> [f32; 2] {
    h.window
        .update(cx, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let d = d.editor.read(cx);
            [&d.original, &d.modified].map(|v| v.read(cx).editor().scroll_row())
        })
        .unwrap()
}

#[gpui::test]
fn a_row_opens_its_change_side_by_side(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    // Rows: 0 Staged Changes, 1 c.txt, 2 Changes, 3 a.txt, 4 b.txt, 5 d/e.txt.
    h.assert_row_fills(
        cx,
        "scm-row-3",
        "scm-view",
        nv_shell::layout::LIST_ROW_INSET,
    );
    h.click(cx, "scm-row-3");
    assert_eq!(
        diff(&h, cx),
        (
            "a.txt (Working Tree)".into(),
            "one\n".into(),
            "two\n".into()
        )
    );
    let [original, modified] = panes(&h, cx);
    assert_eq!(
        original,
        (
            vec![(0..1, LineKind::Removed)],
            vec![Some(1), Some(2)],
            true
        )
    );
    assert_eq!(
        modified,
        (
            vec![(0..1, LineKind::Inserted)],
            vec![Some(1), Some(2)],
            true
        )
    );
    // Half the width on the left; the right less the 30px overview ruler.
    let body = h.bounds(cx, "editor-text").unwrap();
    let left = h.bounds(cx, "diff-original").unwrap();
    let right = h.bounds(cx, "diff-modified").unwrap();
    assert_eq!(left.size.width, body.size.width * 0.5);
    assert_eq!(
        right.size.width,
        body.size.width - left.size.width - px(30.)
    );
    // The file changes on disk: the diff follows the status.
    h.file("a.txt", "three\n");
    run(&h, cx, "git.refresh");
    assert_eq!(diff(&h, cx).2, "three\n");
    // A deleted file is one read-only editor on its HEAD text: VS Code has no left resource
    // for it and opens the right one alone. The preview tab is reused.
    h.click(cx, "scm-row-4");
    assert_eq!(diff(&h, cx).0, "b.txt (Deleted)");
    assert_eq!(diff(&h, cx).2, "bee\n");
    assert!(h.bounds(cx, "diff-original").is_none());
    assert!(h.bounds(cx, "diff-overview").is_none());
    assert_eq!(panes(&h, cx)[1], (vec![], vec![], true));
    assert!(!h.context_true(cx, "textCompareEditorActive"));
    assert_eq!(h.tabs(cx), 1);
    // A staged new file is its index text.
    h.click(cx, "scm-row-1");
    assert_eq!(diff(&h, cx).0, "c.txt (Index)");
    assert_eq!(diff(&h, cx).2, "staged\n");
    assert!(h.bounds(cx, "diff-original").is_none());
    // An untracked file opens itself.
    h.click(cx, "scm-row-5");
    let (path, is_diff) = h
        .window
        .update(cx, |wb, _, _| {
            let doc = wb.active_document().unwrap();
            (doc.path.clone(), doc.diff.is_some())
        })
        .unwrap();
    assert_eq!(path, Some(h.dir.join("d/e.txt")));
    assert!(!is_diff);
}

#[gpui::test]
fn open_changes_from_the_editor_and_scroll_both_panes(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    h.file("long.txt", &body);
    commit_all(&h.dir, "first");
    h.file("long.txt", &body.replace("100\n", "changed\n"));
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("long.txt"));
    run(&h, cx, "git.openChange");
    assert_eq!(diff(&h, cx).0, "long.txt (Working Tree)");
    assert_eq!(h.tabs(cx), 2);
    // `vscode.diff` with no `preview` option follows `workbench.editor.enablePreview`.
    let preview = h
        .window
        .update(cx, |wb, _, _| {
            let group = wb.groups.active_group();
            group.active_index().map(|i| group.tabs()[i].preview)
        })
        .unwrap();
    assert_eq!(preview, Some(true), "a preview tab");
    // From the diff tab, the same change is the same tab.
    run(&h, cx, "git.openChange");
    assert_eq!(h.tabs(cx), 2);
    // The wheel over either pane scrolls both.
    let left = h.bounds(cx, "diff-original").unwrap();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(ScrollWheelEvent {
        position: left.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });
    assert_eq!(scroll_rows(&h, cx), [3.0, 3.0]);
    let right = h.bounds(cx, "diff-modified").unwrap();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(ScrollWheelEvent {
        position: right.center(),
        delta: ScrollDelta::Lines(point(0., 2.)),
        ..Default::default()
    });
    assert_eq!(scroll_rows(&h, cx), [1.0, 1.0]);
    // A diff tab is never dirty and Save does nothing.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(cx.pending_prompt().is_none());
    assert!(!h.edited(cx));
}

/// Alt+Z in a diff tab's pane is that pane's own state (VS Code keeps the two models apart):
/// the toggle is not copied onto the other side.
#[gpui::test]
fn alt_z_in_one_diff_pane_leaves_the_other_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    let states = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let d = wb.active_document().unwrap().diff.as_ref().unwrap();
                let d = d.editor.read(cx);
                [&d.original, &d.modified].map(|v| v.read(cx).editor().word_wrap_override())
            })
            .unwrap()
    };
    h.click(cx, "diff-original");
    cx.simulate_keystrokes(h.any, "alt-z");
    cx.run_until_parked();
    assert_eq!(states(&h, cx), [Some(true), None]);
    h.click(cx, "diff-modified");
    cx.simulate_keystrokes(h.any, "alt-z");
    cx.run_until_parked();
    assert_eq!(states(&h, cx), [Some(true), Some(true)]);
    cx.simulate_keystrokes(h.any, "alt-z");
    cx.run_until_parked();
    assert_eq!(
        states(&h, cx),
        [Some(true), None],
        "the second toggle turns its own pane off"
    );
}

#[gpui::test]
fn keys_act_on_the_focused_pane(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    h.click(cx, "diff-original");
    assert!(h.context_true(cx, "editorTextFocus"));
    cx.simulate_keystrokes(h.any, "cmd-a cmd-c");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("one\n"),
        "the original pane's text"
    );
    let modified_untouched = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let d = d.editor.read(cx);
            d.modified
                .read(cx)
                .editor()
                .selections()
                .primary()
                .is_empty()
        })
        .unwrap();
    assert!(modified_untouched);
}

#[gpui::test]
fn toggle_inline_view_shows_one_pane(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    run(&h, cx, "toggle.diff.renderSideBySide");
    assert!(h.bounds(cx, "diff-original").is_none());
    // The removed line above the inserted one, each numbered in its own file.
    let (title, _, inline) = diff(&h, cx);
    assert_eq!(
        (title.as_str(), inline.as_str()),
        ("a.txt (Working Tree)", "one\ntwo\n")
    );
    let [_, pane] = panes(&h, cx);
    assert_eq!(
        pane,
        (
            vec![(0..1, LineKind::Removed), (1..2, LineKind::Inserted)],
            vec![Some(1), Some(1), Some(2)],
            true
        )
    );
    let glyph_margin = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).style().glyph_margin
        })
        .unwrap();
    // Only the (hidden) original turns it off (`_adjustOptionsForLeftHandSide`).
    assert!(
        glyph_margin,
        "the inline view is the modified editor, with its glyph margin"
    );
    // A diff opened meanwhile is inline too; toggling again puts both back side by side.
    run(&h, cx, "workbench.action.closeActiveEditor");
    h.click(cx, "scm-row-3");
    assert!(h.bounds(cx, "diff-original").is_none());
    assert_eq!(diff(&h, cx).2, "one\ntwo\n");
    run(&h, cx, "toggle.diff.renderSideBySide");
    assert!(h.bounds(cx, "diff-original").is_some());
    assert_eq!(diff(&h, cx).1, "one\n");
}

#[gpui::test]
fn toggle_inline_view_keeps_the_cursor_on_its_text(cx: &mut TestAppContext) {
    // VS Code keeps the modified editor, its model and cursor, across the toggle.
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    let pane = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            d.editor.read(cx).modified.clone()
        })
        .unwrap();
    h.window
        .update(cx, |_, _, cx| {
            pane.update(cx, |v, cx| v.update_editor(cx, |e| e.go_to_offset(2)))
        })
        .unwrap();
    run(&h, cx, "toggle.diff.renderSideBySide");
    assert_eq!(diff(&h, cx).2, "one\ntwo\n");
    assert_eq!(
        view_state(&h, cx, false).0.primary().head,
        6,
        "still in \"two\""
    );
    run(&h, cx, "toggle.diff.renderSideBySide");
    assert_eq!(diff(&h, cx).2, "two\n");
    assert_eq!(view_state(&h, cx, false).0.primary().head, 2);
}

#[gpui::test]
fn toggling_back_to_side_by_side_realigns_the_panes(cx: &mut TestAppContext) {
    // One line replaced by five: the inline view scrolls in rows the side-by-side panes do
    // not have. Back side by side the original follows the modified pane.
    let h = setup(cx);
    init_repo(&h.dir);
    let body: String = (0..80).map(|i| format!("line {i}\n")).collect();
    h.file("f.txt", &body);
    commit_all(&h.dir, "first");
    let five: String = (0..5).map(|i| format!("new {i}\n")).collect();
    h.file("f.txt", &body.replacen("line 20\n", &five, 1));
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.click(cx, "scm-row-1");
    let scroll_to = |row: f32, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let d = wb.active_document().unwrap().diff.as_ref().unwrap();
                let modified = d.editor.read(cx).modified.clone();
                modified.update(cx, |v, cx| v.set_scroll_position((row, 0.0), cx));
            })
            .unwrap();
        h.window
            .update(cx, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
    };
    scroll_to(30.0, cx);
    assert_eq!(scroll_rows(&h, cx), [30.0, 30.0]);
    run(&h, cx, "toggle.diff.renderSideBySide");
    scroll_to(45.0, cx);
    run(&h, cx, "toggle.diff.renderSideBySide");
    let [original, modified] = scroll_rows(&h, cx);
    // Inline row 45 is row 44 of the modified text (the removed line was above it).
    assert_eq!(modified, 44.0, "the modified pane kept its place");
    assert_eq!(original, modified, "the panes are aligned");
}

#[gpui::test]
fn a_toggle_found_after_a_newer_one_is_dropped(cx: &mut TestAppContext) {
    // The edit that maps a pane is found in the background: toggling again before it lands
    // leaves the last toggle's view, not the first one's.
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    let pane = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            d.editor.read(cx).modified.clone()
        })
        .unwrap();
    h.window
        .update(cx, |_, _, cx| {
            pane.update(cx, |v, cx| v.update_editor(cx, |e| e.go_to_offset(2)))
        })
        .unwrap();
    let toggle = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("toggle.diff.renderSideBySide", window, cx)
            })
            .unwrap()
    };
    // Twice: side by side again, as it was, with its cursor on the same text.
    toggle(cx);
    toggle(cx);
    cx.run_until_parked();
    assert!(h.bounds(cx, "diff-original").is_some());
    let (_, original, modified) = diff(&h, cx);
    assert_eq!((original.as_str(), modified.as_str()), ("one\n", "two\n"));
    assert_eq!(view_state(&h, cx, false).0.primary().head, 2);
    assert_eq!(scroll_rows(&h, cx), [0.0, 0.0]);
    // Three times: inline, the cursor in "two" of the inline text.
    toggle(cx);
    toggle(cx);
    toggle(cx);
    cx.run_until_parked();
    assert!(h.bounds(cx, "diff-original").is_none());
    assert_eq!(diff(&h, cx).2, "one\ntwo\n");
    assert_eq!(view_state(&h, cx, false).0.primary().head, 6);
}

#[gpui::test]
fn toggle_inline_view_leaves_a_single_version_alone(cx: &mut TestAppContext) {
    // A deleted file's tab is a plain editor: VS Code's toggle does not touch it.
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-4");
    assert_eq!(diff(&h, cx).0, "b.txt (Deleted)");
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let modified = d.editor.read(cx).modified.clone();
            modified.update(cx, |v, cx| v.update_editor(cx, |e| e.go_to_offset(2)));
        })
        .unwrap();
    let before = view_state(&h, cx, false);
    assert_eq!(before.0.primary().head, 2);
    run(&h, cx, "toggle.diff.renderSideBySide");
    assert_eq!(view_state(&h, cx, false), before);
}

/// A pane's selections and scroll.
fn view_state(
    h: &Harness,
    cx: &mut TestAppContext,
    original: bool,
) -> (nv_text::Selections, (f32, f32)) {
    h.window
        .update(cx, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let d = d.editor.read(cx);
            let v = if original { &d.original } else { &d.modified };
            let v = v.read(cx);
            (v.editor().selections().clone(), v.scroll_position())
        })
        .unwrap()
}

#[gpui::test]
fn a_refresh_keeps_each_panes_cursor_and_scroll(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    let wide = "x".repeat(300);
    let body: String = (0..60).map(|i| format!("{i} {wide}\n")).collect();
    h.file("long.txt", &body);
    commit_all(&h.dir, "first");
    let changed = body
        .replacen("\n10 ", "\nten ", 1)
        .replacen("\n40 ", "\nforty ", 1);
    h.file("long.txt", &changed);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("long.txt"));
    run(&h, cx, "git.openChange");
    cx.simulate_keystrokes(h.any, "alt-f5 shift-end");
    cx.run_until_parked();
    view_state(&h, cx, false);
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let modified = d.editor.read(cx).modified.clone();
            modified.update(cx, |v, cx| v.set_scroll_x(100.0, cx));
        })
        .unwrap();
    let modified = view_state(&h, cx, false);
    assert!(!modified.0.primary().is_empty());
    assert_eq!(modified.1.1, 100.0, "scrolled right");
    // Window focus and file changes refresh the status: nothing moves.
    run(&h, cx, "git.refresh");
    assert_eq!(view_state(&h, cx, false), modified);
    // Alt+F5 goes on from there (not back to the first change).
    cx.simulate_keystrokes(h.any, "alt-f5");
    cx.run_until_parked();
    let row = |s: &(nv_text::Selections, (f32, f32))| s.0.primary().head;
    let second = view_state(&h, cx, false);
    assert!(row(&second) > row(&modified));
    // A side whose text changed keeps its cursor too: staging rewrites the original.
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let original = d.editor.read(cx).original.clone();
            original.update(cx, |v, cx| v.update_editor(cx, |e| e.go_to_offset(500)));
        })
        .unwrap();
    let original = view_state(&h, cx, true);
    support::git::git(&h.dir, &["add", "long.txt"]);
    run(&h, cx, "git.refresh");
    let (text, now) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            let v = d.editor.read(cx).original.read(cx);
            (v.editor().text(), v.editor().selections().clone())
        })
        .unwrap();
    assert!(text.contains("\nten "), "the index has the change now");
    assert_eq!(now, original.0);
}

#[gpui::test]
fn a_refresh_moves_the_cursor_and_scroll_with_the_text(cx: &mut TestAppContext) {
    // VS Code edits a diff side's model, so its cursors and scroll follow the text.
    let h = setup(cx);
    init_repo(&h.dir);
    let body: String = (0..40).map(|i| format!("line {i}\n")).collect();
    h.file("f.txt", &body);
    commit_all(&h.dir, "first");
    let changed = body.replacen("line 25\n", "LINE 25\n", 1);
    h.file("f.txt", &changed);
    open_folder(&h, cx, &h.dir);
    // Rows: 0 Changes, 1 f.txt (no editor on the file, so the working tree is read).
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.click(cx, "scm-row-1");
    let modified = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let d = wb.active_document().unwrap().diff.as_ref().unwrap();
                d.editor.read(cx).modified.clone()
            })
            .unwrap()
    };
    let at = changed.find("LINE 25").unwrap() + 2;
    let pane = modified(&h, cx);
    h.window
        .update(cx, |_, _, cx| {
            pane.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.go_to_offset(at));
                v.set_scroll_position((20.0, 0.0), cx);
            })
        })
        .unwrap();
    let before = view_state(&h, cx, false);
    assert_eq!(before.1.0, 20.0);
    // Three lines arrive at the top of the working tree.
    h.file("f.txt", &format!("new 1\nnew 2\nnew 3\n{changed}"));
    run(&h, cx, "git.refresh");
    let (selections, (row, _)) = view_state(&h, cx, false);
    let pane = modified(&h, cx);
    let text = h
        .window
        .update(cx, |_, _, cx| pane.read(cx).editor().text())
        .unwrap();
    assert!(text.starts_with("new 1\n"), "{text:?}");
    let head = selections.primary().head;
    assert!(text[head..].starts_with("NE 25"), "{:?}", &text[head..]);
    assert_eq!(row, 23.0);
}

#[gpui::test]
fn a_refresh_keeps_a_cursor_on_a_replaced_line_on_that_line(cx: &mut TestAppContext) {
    // The cursor and the top row stay on the row the change replaced, the column clamped
    // to its new length (not moved to the line after it).
    let h = setup(cx);
    init_repo(&h.dir);
    let lines = |row25: &str| -> String {
        (0..40)
            .map(|i| {
                if i == 25 {
                    format!("{row25}\n")
                } else {
                    format!("line {i}\n")
                }
            })
            .collect()
    };
    h.file("f.txt", &format!("{}end\n", lines("old line 25")));
    commit_all(&h.dir, "first");
    let before = lines("old line 25");
    h.file("f.txt", &before);
    open_folder(&h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    h.click(cx, "scm-row-1");
    let row25 = before.find("old line 25").unwrap();
    let pane = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            d.editor.read(cx).modified.clone()
        })
        .unwrap();
    h.window
        .update(cx, |_, _, cx| {
            pane.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.go_to_offset(row25 + 8));
                v.set_scroll_position((25.0, 0.0), cx);
            })
        })
        .unwrap();
    assert_eq!(view_state(&h, cx, false).1.0, 25.0);
    let after = lines("new 25");
    h.file("f.txt", &after);
    run(&h, cx, "git.refresh");
    let (selections, (row, _)) = view_state(&h, cx, false);
    let text = h
        .window
        .update(cx, |_, _, cx| pane.read(cx).editor().text())
        .unwrap();
    assert!(text.starts_with(&after), "{text:?}");
    let new25 = after.find("new 25").unwrap();
    assert_eq!(
        selections.primary().head,
        new25 + "new 25".len(),
        "row 25, clamped"
    );
    assert_eq!(row, 25.0);
}

#[gpui::test]
fn alt_f5_goes_from_change_to_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    init_repo(&h.dir);
    let body: String = (0..60).map(|i| format!("{i}\n")).collect();
    h.file("long.txt", &body);
    commit_all(&h.dir, "first");
    let changed = body.replace("10\n", "ten\n").replace("40\n", "forty\n");
    h.file("long.txt", &changed);
    open_folder(&h, cx, &h.dir);
    h.open(cx, &h.dir.join("long.txt"));
    run(&h, cx, "git.openChange");
    assert!(h.context_true(cx, "textCompareEditorVisible"));
    assert!(h.context_true(cx, "textCompareEditorActive"));
    assert!(h.context_true(cx, "isInDiffEditor"));
    let line = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .cursor_position()
                    .0
            })
            .unwrap()
    };
    cx.simulate_keystrokes(h.any, "alt-f5");
    cx.run_until_parked();
    assert_eq!(line(&h, cx), 11);
    cx.simulate_keystrokes(h.any, "alt-f5");
    cx.run_until_parked();
    assert_eq!(line(&h, cx), 41);
    // Past the last change it wraps to the first; back from the first to the last.
    cx.simulate_keystrokes(h.any, "alt-f5");
    cx.run_until_parked();
    assert_eq!(line(&h, cx), 11);
    cx.simulate_keystrokes(h.any, "shift-alt-f5");
    cx.run_until_parked();
    assert_eq!(line(&h, cx), 41);
    // The second change is revealed in the middle of the pane.
    let top = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().scroll_row()
        })
        .unwrap();
    assert!(top > 0.0 && top < 40.0, "{top}");
}

/// A diff tab's refresh count and git base, by the file it shows.
fn refreshed(
    h: &Harness,
    cx: &mut TestAppContext,
    name: &str,
) -> (u64, Option<std::sync::Arc<String>>) {
    h.window
        .update(cx, |wb, _, cx| {
            let d = wb
                .documents
                .iter()
                .filter_map(|d| d.diff.as_ref())
                .find(|d| d.change.file.ends_with(name))
                .expect("its diff tab")
                .editor
                .read(cx);
            (d.generation(), d.laid.base.clone())
        })
        .unwrap()
}

#[gpui::test]
fn a_buffer_edit_refreshes_only_its_own_diffs_after_the_typing_stops_and_reads_no_blob(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    init_repo(&h.dir);
    h.file("a.txt", "a\n");
    h.file("b.txt", "b\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "a2\n");
    h.file("b.txt", "b2\n");
    open_folder(&h, cx, &h.dir);
    for name in ["a.txt", "b.txt"] {
        h.open(cx, &h.dir.join(name));
        run(&h, cx, "git.openChange");
        // A preview tab would give way to the next diff.
        run(&h, cx, "workbench.action.keepEditor");
    }
    let before_a = refreshed(&h, cx, "a.txt");
    let before_b = refreshed(&h, cx, "b.txt");
    assert!(before_a.1.is_some(), "the HEAD text is held");
    // Back to a.txt's own tab and type twice, 100 ms apart.
    h.window
        .update(cx, |wb, window, cx| {
            let g = wb.groups.active_index();
            let at = wb
                .groups
                .active_group()
                .tabs()
                .iter()
                .position(|t| {
                    wb.doc(t.doc)
                        .is_some_and(|d| d.path.as_deref() == Some(&h.dir.join("a.txt")))
                })
                .unwrap();
            wb.activate(g, at, window, cx);
        })
        .unwrap();
    cx.simulate_input(h.any, "X");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    cx.simulate_input(h.any, "Y");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(
        refreshed(&h, cx, "a.txt").0,
        before_a.0,
        "typing is still going: no refresh yet"
    );
    // The bundle's diff editor waits 200 ms (WB ~2085465): nothing at 199 ms, one at 200.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(99));
    cx.run_until_parked();
    assert_eq!(
        refreshed(&h, cx, "a.txt").0,
        before_a.0,
        "not before 200 ms after the last edit"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1));
    cx.run_until_parked();
    let after_a = refreshed(&h, cx, "a.txt");
    assert_eq!(after_a.0, before_a.0 + 1, "one refresh once it stopped");
    assert_eq!(
        refreshed(&h, cx, "b.txt").0,
        before_b.0,
        "b.txt's diff left alone"
    );
    assert!(
        std::sync::Arc::ptr_eq(after_a.1.as_ref().unwrap(), before_a.1.as_ref().unwrap()),
        "the HEAD blob was not read again"
    );
}

/// G1F1 M-1: a pane whose text changed is moved through the edit by a task that may find
/// the app busy (a nested AppKit loop); it moves a frame later instead of panicking.
#[gpui::test]
fn a_pane_moved_through_an_edit_while_the_app_is_busy_moves_a_frame_later(cx: &mut TestAppContext) {
    let h = setup(cx);
    changed_repo(&h, cx);
    h.click(cx, "scm-row-3");
    let pane = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap().diff.as_ref().unwrap();
            d.editor.read(cx).modified.clone()
        })
        .unwrap();
    h.window
        .update(cx, |_, _, cx| {
            pane.update(cx, |v, cx| v.update_editor(cx, |e| e.go_to_offset(2)))
        })
        .unwrap();
    // Inline, the modified pane's text changes: its edit is found in the background ...
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("toggle.diff.renderSideBySide", window, cx)
        })
        .unwrap();
    assert_eq!(diff(&h, cx).2, "two\n", "not moved yet");
    // ... and comes back while the app is busy.
    h.any
        .update(cx, |_, _, cx| cx.background_executor().run_until_parked())
        .unwrap();
    crate::busy_app::next_frame(cx);
    assert_eq!(diff(&h, cx).2, "one\ntwo\n");
    assert_eq!(
        view_state(&h, cx, false).0.primary().head,
        6,
        "still in \"two\""
    );
}
