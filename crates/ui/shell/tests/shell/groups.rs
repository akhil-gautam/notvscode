//! Editor groups in the shell: preview tabs, split, focus and move by keyboard, close groups,
//! tab clicks and drags, the sash.
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext, px};
use nv_workspace::OpenMode;
use support::{Harness, setup};

/// Every group's tabs: `>[a.txt *~b.txt]` = active group `>`, active tab `*`, preview `~`.
fn show(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .enumerate()
                .map(|(gi, g)| {
                    let tabs: Vec<String> = g
                        .tabs()
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            let active = if g.active_index() == Some(i) { "*" } else { "" };
                            let preview = if t.preview { "~" } else { "" };
                            let name = wb.doc(t.doc).map(|d| d.file_name()).unwrap_or_default();
                            format!("{active}{preview}{name}")
                        })
                        .collect();
                    let mark = if gi == wb.groups.active_index() {
                        ">"
                    } else {
                        ""
                    };
                    format!("{mark}[{}]", tabs.join(" "))
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap()
}

fn open_with(h: &Harness, cx: &mut TestAppContext, name: &str, mode: OpenMode) {
    let path = h.file(name, name);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, mode, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_all(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    for n in names {
        open_with(h, cx, n, OpenMode::Pinned);
    }
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

#[gpui::test]
fn preview_tabs_are_replaced_until_edited_or_kept(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_with(&h, cx, "a.txt", OpenMode::Preview);
    open_with(&h, cx, "b.txt", OpenMode::Preview);
    assert_eq!(show(&h, cx), ">[*~b.txt]");
    assert_eq!(h.tabs(cx), 1, "the replaced preview document is gone");
    // Editing pins the preview; the next preview opens beside it.
    cx.simulate_input(h.any, "x");
    open_with(&h, cx, "c.txt", OpenMode::Preview);
    assert_eq!(show(&h, cx), ">[b.txt *~c.txt]");
    // cmd+k enter: Keep Editor.
    keys(&h, cx, "cmd-k enter");
    assert_eq!(show(&h, cx), ">[b.txt *c.txt]");
    // A pinned open of the preview document pins it too.
    open_with(&h, cx, "d.txt", OpenMode::Preview);
    open_with(&h, cx, "d.txt", OpenMode::Pinned);
    assert_eq!(show(&h, cx), ">[b.txt c.txt *d.txt]");
}

#[gpui::test]
fn split_focus_and_move_between_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-\\");
    // The split copies the active editor into the new group.
    assert_eq!(show(&h, cx), "[a.txt *b.txt] >[*b.txt]");
    assert_eq!(h.title(cx), "b.txt");
    assert!(h.context_true(cx, "editorTextFocus"));
    keys(&h, cx, "cmd-1");
    assert_eq!(show(&h, cx), ">[a.txt *b.txt] [*b.txt]");
    assert_eq!(h.title(cx), "b.txt");
    // Typing goes to the focused group's editor and shows in the other: one text.
    cx.simulate_input(h.any, "1");
    assert_eq!(h.text(cx), "1b.txt");
    keys(&h, cx, "cmd-2");
    assert_eq!(h.text(cx), "1b.txt");
    // ctrl+cmd+left moves the editor into the previous group, which shows it already; the
    // emptied group closes.
    keys(&h, cx, "ctrl-cmd-left");
    assert_eq!(show(&h, cx), ">[a.txt *b.txt]");
    // ctrl+cmd+right into the next group, creating it.
    keys(&h, cx, "ctrl-cmd-right");
    assert_eq!(show(&h, cx), "[*a.txt] >[*b.txt]");
    // cmd+3 opens a third, empty group; cmd+w closes it (activeEditorGroupEmpty).
    keys(&h, cx, "cmd-3");
    assert_eq!(show(&h, cx), "[*a.txt] [*b.txt] >[]");
    assert!(h.context_true(cx, "activeEditorGroupEmpty"));
    assert!(h.context_true(cx, "multipleEditorGroups"));
    keys(&h, cx, "cmd-w");
    assert_eq!(show(&h, cx), "[*a.txt] >[*b.txt]");
    // cmd+4 with two groups does nothing (only one past the last is created).
    keys(&h, cx, "cmd-4");
    assert_eq!(show(&h, cx), "[*a.txt] >[*b.txt]");
}

#[gpui::test]
fn splitting_a_single_editor_shows_it_in_both_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "cmd-\\");
    assert_eq!(show(&h, cx), "[*a.txt] >[*a.txt]");
    assert_eq!(h.title(cx), "a.txt");
    // A file opened now lands in the focused (new) group.
    open_all(&h, cx, &["b.txt"]);
    assert_eq!(show(&h, cx), "[*a.txt] >[a.txt *b.txt]");
    // Opening a file the active group shows switches to it there.
    open_all(&h, cx, &["a.txt"]);
    assert_eq!(show(&h, cx), "[*a.txt] >[*a.txt b.txt]");
    // Opening one only another group shows switches to it there.
    keys(&h, cx, "cmd-1");
    open_all(&h, cx, &["b.txt"]);
    assert_eq!(show(&h, cx), "[*a.txt] >[a.txt *b.txt]");
}

#[gpui::test]
fn tab_index_and_move_in_group_keys(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-1");
    assert_eq!(show(&h, cx), ">[*a.txt b.txt c.txt]");
    keys(&h, cx, "cmd-9");
    assert_eq!(show(&h, cx), ">[a.txt b.txt *c.txt]");
    keys(&h, cx, "cmd-k shift-cmd-left");
    assert_eq!(show(&h, cx), ">[a.txt *c.txt b.txt]");
    keys(&h, cx, "alt-cmd-t");
    assert_eq!(show(&h, cx), ">[*c.txt]");
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn close_all_asks_once_for_every_dirty_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-1");
    cx.simulate_input(h.any, "x");
    keys(&h, cx, "ctrl-3");
    cx.simulate_input(h.any, "y");
    keys(&h, cx, "cmd-k cmd-w");
    // One confirmation lists both dirty editors (VS Code `showSaveConfirm`).
    let (message, detail) = cx.pending_prompt().expect("asks first");
    assert_eq!(
        message,
        "Do you want to save the changes to the following 2 files?"
    );
    assert!(detail.starts_with("a.txt\nc.txt\n"), "{detail}");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "no second prompt");
    assert_eq!(show(&h, cx), ">[]");
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "a.txt"
    );
}

#[gpui::test]
fn close_all_across_groups_stops_on_cancel(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    cx.simulate_input(h.any, "x");
    keys(&h, cx, "cmd-\\");
    open_all(&h, cx, &["c.txt", "d.txt"]);
    cx.simulate_input(h.any, "y");
    assert_eq!(show(&h, cx), "[a.txt *b.txt] >[b.txt c.txt *d.txt]");
    keys(&h, cx, "cmd-k cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    // Cancel keeps every editor, clean ones too, in every group.
    assert!(!cx.has_pending_prompt(), "one prompt for both groups");
    assert_eq!(show(&h, cx), "[a.txt *b.txt] >[b.txt c.txt *d.txt]");
    // Save All saves both and closes everything.
    keys(&h, cx, "cmd-k cmd-w");
    cx.simulate_prompt_answer("Save All");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(show(&h, cx), ">[]");
    assert_eq!(
        std::fs::read_to_string(h.dir.join("b.txt")).unwrap(),
        "xb.txt"
    );
    assert_eq!(
        std::fs::read_to_string(h.dir.join("d.txt")).unwrap(),
        "yd.txt"
    );
}

#[gpui::test]
fn clicking_and_dragging_tabs(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    h.click(cx, "tab-0");
    assert_eq!(show(&h, cx), ">[*a.txt b.txt c.txt]");
    // Drag c.txt onto a.txt: it goes before it.
    let from = h.bounds(cx, "tab-2").unwrap().center();
    let to = h.bounds(cx, "tab-0").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(show(&h, cx), ">[*c.txt a.txt b.txt]");
    // The right half of a tab drops after it (VS Code `getTabDragOverLocation`), so a tab
    // reaches the end by dropping on the last one; a 2px drop line marks the gap.
    let from = h.bounds(cx, "tab-0").unwrap().center();
    let last = h.bounds(cx, "tab-2").unwrap();
    let to = gpui::point(last.right() - px(4.), last.center().y);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    let line = h.bounds(cx, "tab-drop-line").expect("drawn while dragging");
    assert_eq!(line.size.width, px(2.));
    assert_eq!(line.left(), last.right());
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(show(&h, cx), ">[a.txt b.txt *c.txt]");
    assert!(
        h.bounds(cx, "tab-drop-line").is_none(),
        "gone after the drop"
    );
    // The left half of a tab drops before it.
    let from = h.bounds(cx, "tab-2").unwrap().center();
    let second = h.bounds(cx, "tab-1").unwrap();
    let to = gpui::point(second.left() + px(4.), second.center().y);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    let line = h.bounds(cx, "tab-drop-line").expect("drawn while dragging");
    assert_eq!(line.left(), second.left());
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(show(&h, cx), ">[a.txt *c.txt b.txt]");
    h.click(cx, "tab-2");
    h.click(cx, "tab-1");
    h.click(cx, "tab-0");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    let from = h.bounds(cx, "tab-1").unwrap().center();
    let to = h.bounds(cx, "tab-0").unwrap().center();
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(show(&h, cx), ">[*c.txt a.txt b.txt]");

    // Drag a tab onto the other group's editor to move it there.
    keys(&h, cx, "cmd-\\");
    // The split copies the active editor: the source group keeps all its tabs.
    assert_eq!(show(&h, cx), "[*c.txt a.txt b.txt] >[*c.txt]");
    let from = h.bounds(cx, "tab-1").unwrap().center();
    let to = h.bounds(cx, "group-1").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(show(&h, cx), "[*c.txt b.txt] >[c.txt *a.txt]");
}

#[gpui::test]
fn groups_share_the_editor_card_and_the_sash_resizes_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-\\");
    let card = h.bounds(cx, "editor-card").unwrap();
    let g0 = h.bounds(cx, "group-0").unwrap();
    let g1 = h.bounds(cx, "group-1").unwrap();
    let inner = f32::from(card.size.width) - 2.;
    assert!(
        (f32::from(g0.size.width) - inner / 2.).abs() < 1.5,
        "{g0:?}"
    );
    assert!((f32::from(g1.origin.x) - f32::from(g0.origin.x + g0.size.width)).abs() < 0.5);
    // Drag the sash to a quarter of the card.
    let sash = h.bounds(cx, "sash-0").unwrap().center();
    let target = gpui::point(card.origin.x + card.size.width / 4., sash.y);
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(sash, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(target, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(target, Some(gpui::MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(target, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    let sizes = h
        .window
        .update(cx, |wb, _, _| wb.groups.sizes().to_vec())
        .unwrap();
    assert!((sizes[0] - 0.25).abs() < 0.02, "{sizes:?}");
}

fn palette_labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| {
                    q.picker
                        .read(cx)
                        .items()
                        .iter()
                        .map(|i| i.label.clone())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

/// `workbench.action.closeEditorsToTheRight` (palette only; VS Code binds no key): the
/// tabs right of the active one close, dirty ones asking first, and the active editor is
/// pinned. Close Other Editors pins the editor it keeps too.
#[gpui::test]
fn close_editors_to_the_right_and_close_others_pin_the_kept_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_with(&h, cx, "a.txt", OpenMode::Pinned);
    open_with(&h, cx, "b.txt", OpenMode::Preview);
    open_all(&h, cx, &["c.txt", "d.txt"]);
    cx.simulate_input(h.any, "y");
    keys(&h, cx, "ctrl-2");
    assert_eq!(show(&h, cx), ">[a.txt *~b.txt c.txt d.txt]");
    keys(&h, cx, "cmd-shift-p");
    cx.simulate_input(h.any, "close editors to the right");
    assert_eq!(
        palette_labels(&h, cx),
        ["View: Close Editors to the Right in Group"]
    );
    keys(&h, cx, "enter");
    // c.txt was clean and is gone; d.txt asks first.
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(show(&h, cx), ">[a.txt *b.txt]");
    assert_eq!(h.tabs(cx), 2);
    // Nothing to the right: nothing happens.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeEditorsToTheRight", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(show(&h, cx), ">[a.txt *b.txt]");
    open_with(&h, cx, "e.txt", OpenMode::Preview);
    assert_eq!(show(&h, cx), ">[a.txt b.txt *~e.txt]");
    keys(&h, cx, "alt-cmd-t");
    assert_eq!(show(&h, cx), ">[*e.txt]");
}

#[gpui::test]
fn a_moved_preview_arrives_pinned_and_the_targets_preview_stays(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    open_with(&h, cx, "p.txt", OpenMode::Preview);
    keys(&h, cx, "cmd-\\");
    open_with(&h, cx, "x.txt", OpenMode::Preview);
    keys(&h, cx, "cmd-1");
    open_with(&h, cx, "q.txt", OpenMode::Preview);
    // The split moved `p` into the new group pinned, so `x` did not replace it.
    assert_eq!(show(&h, cx), ">[a.txt *~q.txt] [p.txt *~x.txt]");
    // ctrl+cmd+right: the moved preview arrives pinned (VS Code `doMoveEditorAcrossGroups`,
    // `pinned: true`); the next group's preview stays.
    keys(&h, cx, "ctrl-cmd-right");
    assert_eq!(show(&h, cx), "[*a.txt] >[p.txt ~x.txt *q.txt]");
    assert_eq!(h.tabs(cx), 4);
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn focus_left_and_right_wrap_next_and_previous_wrap(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    // Cmd+2 and Cmd+3 make empty groups, which the next files open in.
    keys(&h, cx, "cmd-2");
    open_all(&h, cx, &["b.txt"]);
    keys(&h, cx, "cmd-3");
    open_all(&h, cx, &["c.txt"]);
    keys(&h, cx, "cmd-2");
    assert_eq!(show(&h, cx), "[*a.txt] >[*b.txt] [*c.txt]");
    run(&h, cx, "workbench.action.focusRightGroup");
    assert_eq!(show(&h, cx), "[*a.txt] [*b.txt] >[*c.txt]");
    run(&h, cx, "workbench.action.focusNextGroup");
    assert_eq!(show(&h, cx), ">[*a.txt] [*b.txt] [*c.txt]");
    // VS Code's `findGroup(scope, active, true)`: left and right wrap around the edges.
    run(&h, cx, "workbench.action.focusLeftGroup");
    assert_eq!(show(&h, cx), "[*a.txt] [*b.txt] >[*c.txt]");
    run(&h, cx, "workbench.action.focusRightGroup");
    assert_eq!(show(&h, cx), ">[*a.txt] [*b.txt] [*c.txt]");
    run(&h, cx, "workbench.action.focusPreviousGroup");
    assert_eq!(show(&h, cx), "[*a.txt] [*b.txt] >[*c.txt]");
    // Closed groups' tab strip scroll positions are forgotten.
    keys(&h, cx, "cmd-k w");
    keys(&h, cx, "cmd-k w");
    assert_eq!(show(&h, cx), ">[*b.txt]");
    let scrolls = h
        .window
        .update(cx, |wb, _, _| wb.tab_scroll_groups())
        .unwrap();
    assert!(scrolls <= 1, "{scrolls} scroll handles for one group");
}

#[gpui::test]
fn the_dirty_prompt_shows_the_editor_it_asks_about(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl-1");
    cx.simulate_input(h.any, "x");
    keys(&h, cx, "ctrl-3");
    assert_eq!(show(&h, cx), ">[a.txt b.txt *c.txt]");
    // cmd+k w: Close All Editors in Group; a.txt is revealed before it is asked about.
    keys(&h, cx, "cmd-k w");
    assert!(cx.has_pending_prompt());
    // Nothing closes before the question is answered.
    assert_eq!(show(&h, cx), ">[*a.txt b.txt c.txt]");
    assert_eq!(h.title(cx), "a.txt");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(show(&h, cx), ">[*a.txt b.txt c.txt]");
}

/// A group that closes while the sash is being dragged must not take the drag handler down
/// with an out-of-range slice: the handler runs on the frame drawn before the change.
#[gpui::test]
fn a_group_closing_mid_drag_does_not_panic_the_sash(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "cmd-\\");
    keys(&h, cx, "cmd-\\");
    let groups = h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap();
    assert_eq!(groups, 3);
    let sash = h.bounds(cx, "sash-1").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(sash, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(
        gpui::point(sash.x - px(20.), sash.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    // The group closes behind the drag's back; no frame is drawn before the next move.
    h.window
        .update(cx, |wb, _, _| {
            while wb.groups.len() > 1 {
                let last = wb.groups.len() - 1;
                wb.groups.close_group(last);
            }
        })
        .unwrap();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(
        gpui::point(sash.x - px(30.), sash.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    vcx.simulate_mouse_up(sash, gpui::MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
}

fn ask(cx: &mut TestAppContext) -> String {
    let (message, _) = cx.pending_prompt().expect("a prompt");
    message
        .trim_start_matches("Do you want to save the changes you made to ")
        .trim_end_matches('?')
        .to_string()
}

/// Close Others asks about the unsaved editors most recently used first (VS Code's
/// `MOST_RECENTLY_ACTIVE`), and a Cancel on any of them closes nothing, tabs already
/// answered included.
#[gpui::test]
fn close_others_asks_most_recently_used_first_and_a_cancel_closes_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    cx.simulate_input(h.any, "x"); // d
    keys(&h, cx, "ctrl-2");
    cx.simulate_input(h.any, "x"); // b
    keys(&h, cx, "ctrl-3");
    cx.simulate_input(h.any, "x"); // c
    keys(&h, cx, "ctrl-1");
    let close_others = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("workbench.action.closeOtherEditors", window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    };
    close_others(cx);
    // Used last to first: c, b, d (tab order would be b, c, d).
    assert_eq!(ask(cx), "c.txt");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(ask(cx), "b.txt");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        show(&h, cx),
        ">[a.txt *b.txt c.txt d.txt]",
        "Cancel on the second question closes nothing (the editor asked about is shown)"
    );
    // The tab answered "Don't Save" keeps its edit when a later question is cancelled.
    let kept = h
        .window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .find(|d| d.file_name() == "c.txt")
                .map(|d| (d.primary_view().read(cx).editor().text(), d.is_dirty(cx)))
        })
        .unwrap();
    assert_eq!(kept, Some(("xc.txt".to_string(), true)));
    // The questions moved the order; use them as the user did, a last.
    keys(&h, cx, "ctrl-4");
    keys(&h, cx, "ctrl-2");
    keys(&h, cx, "ctrl-3");
    keys(&h, cx, "ctrl-1");
    close_others(cx);
    for expected in ["c.txt", "b.txt", "d.txt"] {
        assert_eq!(ask(cx), expected);
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
    }
    assert_eq!(show(&h, cx), ">[*a.txt]");
}

/// A tab that was clean when the close began and is edited while an earlier tab's save runs
/// is asked about, not closed with its edit.
#[gpui::test]
fn a_tab_edited_during_a_slow_save_is_asked_about_not_closed(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "ctrl-1");
    cx.simulate_input(h.any, "x"); // a is unsaved, b is clean
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeEditorsInGroup", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(ask(cx), "a.txt");
    cx.simulate_prompt_answer("Save");
    // Until a's write is running, nothing else happens.
    for _ in 0..1_000 {
        let flying = h
            .window
            .update(cx, |wb, _, _| {
                wb.documents
                    .iter()
                    .any(|d| d.file_name() == "a.txt" && d.save_in_flight())
            })
            .unwrap();
        if flying {
            break;
        }
        assert!(cx.executor().tick(), "the save never started");
    }
    // The user types into b meanwhile.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb
                .documents
                .iter()
                .find(|d| d.file_name() == "b.txt")
                .map(|d| d.primary_view().clone())
                .unwrap();
            view.update(cx, |v, cx| v.update_editor(cx, |e| e.input_text(None, "y")))
                .ok();
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(ask(cx), "b.txt", "b has an edit nobody agreed to lose");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 2, "Cancel keeps both tabs");
}

/// A tab answered "Don't Save" and then edited while a later tab's save runs is asked again:
/// the answer covered the text it was given for, not what was typed after.
#[gpui::test]
fn a_tab_edited_after_dont_save_is_asked_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "ctrl-1");
    cx.simulate_input(h.any, "x");
    keys(&h, cx, "ctrl-2");
    cx.simulate_input(h.any, "x"); // both unsaved
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeEditorsInGroup", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let declined = ask(cx);
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    let saved = ask(cx);
    assert_ne!(declined, saved);
    cx.simulate_prompt_answer("Save");
    for _ in 0..1_000 {
        let flying = h
            .window
            .update(cx, |wb, _, _| {
                wb.documents
                    .iter()
                    .any(|d| d.file_name() == saved && d.save_in_flight())
            })
            .unwrap();
        if flying {
            break;
        }
        assert!(cx.executor().tick(), "the save never started");
    }
    // The user keeps typing in the tab they declined.
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb
                .documents
                .iter()
                .find(|d| d.file_name() == declined)
                .map(|d| d.primary_view().clone())
                .unwrap();
            view.update(cx, |v, cx| v.update_editor(cx, |e| e.input_text(None, "y")))
                .ok();
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        ask(cx),
        declined,
        "the edit after Don't Save is asked about"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 2, "Cancel keeps both tabs");
}
