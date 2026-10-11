//! Pinned tabs (VS Code's sticky editors): Pin / Unpin Editor, the pin icon in the tab, pinned
//! tabs first, and the Close commands that leave them open.
use crate::support;

use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};
use nv_command::Args;
use support::{Harness, setup};

/// Open `a.txt` .. `c.txt` (c is active) and return their tab labels in order.
fn three(h: &Harness, cx: &mut TestAppContext) {
    for name in ["a.txt", "b.txt", "c.txt"] {
        let p = h.file(name, name);
        h.open(cx, &p);
    }
}

/// The tab labels in order, `^` before a pinned one.
fn tabs(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let g = wb.groups.active_group();
            g.tabs()
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let name = wb.doc(t.doc)?.file_name();
                    Some(format!("{}{name}", if g.is_sticky(i) { "^" } else { "" }))
                })
                .collect()
        })
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(command, &Args::none(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn right_click(h: &Harness, cx: &mut TestAppContext, selector: &'static str) {
    let b = h.bounds(cx, selector).expect("drawn");
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(b.center(), MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(b.center(), MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
}

fn menu(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .unwrap_or_default()
        .iter()
        .map(|e| match e {
            nv_widgets::context_menu::Entry::Separator => "|".to_string(),
            nv_widgets::context_menu::Entry::Item(i) => format!(
                "{}{}{}",
                i.label,
                i.keybinding
                    .as_ref()
                    .map(|k| format!(" {k}"))
                    .unwrap_or_default(),
                if i.enabled { "" } else { "~" }
            ),
            nv_widgets::context_menu::Entry::Submenu(s) => format!("{} >", s.label),
        })
        .collect()
}

#[gpui::test]
fn pin_editor_moves_the_active_tab_first_and_unpin_puts_it_after_the_pinned_ones(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor");
    assert_eq!(tabs(&h, cx), ["^c.txt", "a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.unpinEditor");
    assert_eq!(tabs(&h, cx), ["c.txt", "a.txt", "b.txt"]);
}

#[gpui::test]
fn cmd_k_shift_enter_pins_and_unpins_the_active_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-k shift-enter");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["^c.txt", "a.txt", "b.txt"]);
    assert!(h.context_true(cx, "activeEditorIsPinned"));
    cx.simulate_keystrokes(h.any, "cmd-k shift-enter");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["c.txt", "a.txt", "b.txt"]);
}

#[gpui::test]
fn a_pinned_tab_shows_the_pin_in_place_of_the_close_button_and_clicking_it_unpins(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx);
    assert!(h.bounds(cx, "tab-pin-glyph-0").is_none());
    run(&h, cx, "workbench.action.pinEditor");
    assert!(h.bounds(cx, "tab-pin-glyph-0").is_some());
    assert!(
        h.bounds(cx, "tab-close-glyph-0").is_none(),
        "no close glyph on a pinned tab"
    );
    h.click(cx, "tab-close-0");
    assert_eq!(tabs(&h, cx), ["c.txt", "a.txt", "b.txt"]);
}

#[gpui::test]
fn a_new_tab_never_opens_among_the_pinned_ones(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor");
    // a.txt (now second) is activated, then d.txt opens right of it.
    h.click(cx, "tab-1");
    let d = h.file("d.txt", "d");
    h.open(cx, &d);
    assert_eq!(tabs(&h, cx), ["^c.txt", "a.txt", "d.txt", "b.txt"]);
}

#[gpui::test]
fn close_others_close_saved_and_close_all_leave_pinned_tabs_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor"); // c
    h.click(cx, "tab-2"); // b.txt
    run(&h, cx, "workbench.action.closeOtherEditors");
    assert_eq!(tabs(&h, cx), ["^c.txt", "b.txt"]);
    run(&h, cx, "workbench.action.closeUnmodifiedEditors");
    assert_eq!(tabs(&h, cx), ["^c.txt"]);
    let d = h.file("d.txt", "d");
    h.open(cx, &d);
    run(&h, cx, "workbench.action.closeEditorsInGroup");
    assert_eq!(tabs(&h, cx), ["^c.txt"]);
}

#[gpui::test]
fn close_to_the_right_leaves_pinned_tabs_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    // Pin b and c, then close to the right of b: a goes, c (pinned) stays.
    h.click(cx, "tab-1");
    run(&h, cx, "workbench.action.pinEditor"); // b first
    h.click(cx, "tab-2"); // c is last
    run(&h, cx, "workbench.action.pinEditor");
    h.click(cx, "tab-0"); // the first pinned tab
    run(&h, cx, "workbench.action.closeEditorsToTheRight");
    assert_eq!(tabs(&h, cx), ["^b.txt", "^c.txt"]);
}

#[gpui::test]
fn the_tab_menu_offers_pin_or_unpin(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    right_click(&h, cx, "tab-0");
    let m = menu(&h, cx);
    assert!(m.contains(&"Pin ⌘K ⇧Enter".to_string()), "{m:?}");
    assert!(!m.iter().any(|e| e.starts_with("Unpin")));
    // Keep Open and Pin share the preview group, Keep Open first.
    let keep = m.iter().position(|e| e.starts_with("Keep Open")).unwrap();
    assert_eq!(m[keep + 1], "Pin ⌘K ⇧Enter");
    cx.simulate_keystrokes(h.any, "escape");
    run(&h, cx, "workbench.action.pinEditor");
    right_click(&h, cx, "tab-0");
    let m = menu(&h, cx);
    assert!(m.contains(&"Unpin ⌘K ⇧Enter".to_string()), "{m:?}");
    assert!(!m.iter().any(|e| e.starts_with("Pin ")));
}

#[gpui::test]
fn pin_from_the_tab_menu_pins_the_clicked_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    right_click(&h, cx, "tab-0");
    let m = menu(&h, cx);
    let at = m.iter().position(|e| e.starts_with("Pin ")).unwrap();
    // The keyboard skips separators and dimmed entries.
    let downs = m[..=at]
        .iter()
        .filter(|e| *e != "|" && !e.ends_with('~'))
        .count();
    cx.simulate_keystrokes(h.any, &format!("{}enter", "down ".repeat(downs)));
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["^a.txt", "b.txt", "c.txt"]);
}

/// The labels of the submenu called `label` in the open menu.
fn submenu(h: &Harness, cx: &mut TestAppContext, label: &str) -> Vec<String> {
    let entries = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .unwrap_or_default();
    entries
        .iter()
        .find_map(|e| match e {
            nv_widgets::context_menu::Entry::Submenu(s) if s.label == label => Some(
                s.entries
                    .iter()
                    .map(|e| match e {
                        nv_widgets::context_menu::Entry::Separator => "|".to_string(),
                        nv_widgets::context_menu::Entry::Item(i) => i.label.to_string(),
                        nv_widgets::context_menu::Entry::Submenu(s) => s.label.to_string(),
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

fn groups(h: &Harness, cx: &mut TestAppContext) -> Vec<Vec<String>> {
    h.window
        .update(cx, |wb, _, _| {
            (0..wb.groups.len())
                .map(|g| {
                    wb.group_docs(g)
                        .into_iter()
                        .filter_map(|d| wb.doc(d).map(|d| d.file_name()))
                        .collect()
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn the_tab_menu_has_a_split_and_move_submenu_with_the_directions_a_row_of_groups_has(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx);
    right_click(&h, cx, "tab-0");
    assert_eq!(
        submenu(&h, cx, "Split & Move"),
        ["Split Left", "Split Right", "|", "Move Left", "Move Right"]
    );
}

#[gpui::test]
fn split_left_shows_the_clicked_editor_in_a_new_group_on_the_left(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.splitEditorLeft");
    assert_eq!(
        groups(&h, cx),
        [vec!["c.txt"], vec!["a.txt", "b.txt", "c.txt"]],
        "the editor is copied: the source group keeps it"
    );
}

#[gpui::test]
fn move_left_and_right_send_the_editor_to_the_neighbouring_group_or_a_new_one(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx);
    // No group on the left: a new one is made there.
    run(&h, cx, "workbench.action.moveEditorToLeftGroup");
    assert_eq!(groups(&h, cx), [vec!["c.txt"], vec!["a.txt", "b.txt"]]);
    run(&h, cx, "workbench.action.moveEditorToRightGroup");
    assert_eq!(groups(&h, cx), [vec!["a.txt", "b.txt", "c.txt"]]);
}

#[gpui::test]
fn split_right_from_a_tab_copies_that_editor_and_leaves_the_source_group_s_active_tab(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx);
    let a = h.window.update(cx, |wb, _, _| wb.group_docs(0)[0]).unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.splitEditor",
                &nv_shell::groups::target_args(0, a),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        groups(&h, cx),
        [vec!["a.txt", "b.txt", "c.txt"], vec!["a.txt"]]
    );
    let source_active = h
        .window
        .update(cx, |wb, _, _| {
            wb.groups.groups()[0]
                .active_doc()
                .and_then(|d| wb.doc(d).map(|d| d.file_name()))
        })
        .unwrap();
    assert_eq!(source_active.as_deref(), Some("c.txt"));
}

/// The tabs of group `g` in order, `^` before a pinned one.
fn group_tabs(h: &Harness, cx: &mut TestAppContext, g: usize) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let group = &wb.groups.groups()[g];
            group
                .tabs()
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let name = wb.doc(t.doc)?.file_name();
                    Some(format!(
                        "{}{name}",
                        if group.is_sticky(i) { "^" } else { "" }
                    ))
                })
                .collect()
        })
        .unwrap()
}

fn doc_named(h: &Harness, cx: &mut TestAppContext, name: &str) -> nv_shell::documents::DocId {
    let name = name.to_string();
    h.window
        .update(cx, |wb, _, _| {
            wb.documents
                .iter()
                .find(|d| d.file_name() == name)
                .map(|d| d.id)
                .unwrap()
        })
        .unwrap()
}

/// `closeAllEditors` has `excludeSticky`: pinned tabs stay, and the one question lists only
/// the unpinned editors that have unsaved changes.
#[gpui::test]
fn close_all_editors_leaves_pinned_tabs_open_and_asks_only_about_the_others(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx);
    cx.simulate_input(h.any, "x"); // c.txt is dirty
    run(&h, cx, "workbench.action.pinEditor");
    h.click(cx, "tab-2"); // b.txt
    cx.simulate_input(h.any, "y"); // dirty too
    run(&h, cx, "workbench.action.closeAllEditors");
    let (message, _) = cx.pending_prompt().expect("one question");
    assert_eq!(
        message, "Do you want to save the changes you made to b.txt?",
        "pinned c.txt is not asked about"
    );
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["^c.txt"]);
    assert!(h.edited(cx), "the pinned editor kept its unsaved text");
}

/// The same across groups, with nothing pinned: everything closes.
#[gpui::test]
fn close_all_editors_without_pinned_tabs_closes_every_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.moveEditorToRightGroup");
    run(&h, cx, "workbench.action.closeAllEditors");
    assert_eq!(h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(), 1);
    assert_eq!(h.tabs(cx), 0);
}

/// A document pinned in one group and open unpinned in another: Close All closes only the
/// unpinned copy (`bsi.doCloseAll` calls `group.closeAllEditors({excludeSticky: true})` per
/// group) and Reopen Closed Editor brings that copy back.
#[gpui::test]
fn close_all_editors_keeps_a_tab_pinned_in_one_group_when_it_is_open_unpinned_in_another(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let a = h.file("a.txt", "a.txt");
    h.open(cx, &a);
    run(&h, cx, "workbench.action.pinEditor");
    run(&h, cx, "workbench.action.splitEditorRight");
    assert_eq!(group_tabs(&h, cx, 0), ["^a.txt"]);
    assert_eq!(group_tabs(&h, cx, 1), ["a.txt"]);
    run(&h, cx, "workbench.action.closeAllEditors");
    assert_eq!(group_tabs(&h, cx, 0), ["^a.txt"], "the pinned tab stays");
    assert!(
        h.context_true(cx, "canReopenClosedEditor"),
        "the closed unpinned copy was recorded"
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-t");
    cx.run_until_parked();
    assert!(
        !h.context_true(cx, "canReopenClosedEditor"),
        "the one closed editor was reopened"
    );
    assert_eq!(
        group_tabs(&h, cx, 0),
        ["^a.txt"],
        "group 2 is gone, so the copy lands where a.txt already is"
    );
}

/// Dropping a tab on the pinned region pins it; dropping a pinned tab outside unpins it
/// (`EditorGroupModel.moveEditor`).
#[gpui::test]
fn dragging_a_tab_across_the_pinned_boundary_pins_or_unpins_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor"); // c
    assert_eq!(tabs(&h, cx), ["^c.txt", "a.txt", "b.txt"]);
    let b = doc_named(&h, cx, "b.txt");
    h.window
        .update(cx, |wb, window, cx| wb.drop_tab(b, 0, Some(0), window, cx))
        .unwrap();
    assert_eq!(tabs(&h, cx), ["^b.txt", "^c.txt", "a.txt"]);
    // Out to the end: unpinned.
    h.window
        .update(cx, |wb, window, cx| wb.drop_tab(b, 0, None, window, cx))
        .unwrap();
    assert_eq!(tabs(&h, cx), ["^c.txt", "a.txt", "b.txt"]);
    // Within the unpinned ones nothing changes.
    let a = doc_named(&h, cx, "a.txt");
    h.window
        .update(cx, |wb, window, cx| wb.drop_tab(a, 0, None, window, cx))
        .unwrap();
    assert_eq!(tabs(&h, cx), ["^c.txt", "b.txt", "a.txt"]);
}

/// A pinned tab moved to another group stays pinned there.
#[gpui::test]
fn a_pinned_tab_moved_to_another_group_stays_pinned(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor"); // c
    run(&h, cx, "workbench.action.moveEditorToRightGroup");
    assert_eq!(group_tabs(&h, cx, 0), ["a.txt", "b.txt"]);
    assert_eq!(group_tabs(&h, cx, 1), ["^c.txt"]);
    // And back, in front of a tab that was pinned already.
    run(&h, cx, "workbench.action.moveEditorToLeftGroup");
    assert_eq!(group_tabs(&h, cx, 0), ["^c.txt", "a.txt", "b.txt"]);
    // Splitting a pinned tab copies it, and a copy is not pinned (VS Code's
    // `doMoveOrCopyEditorAcrossGroups` keeps `sticky` for a move only).
    let c = doc_named(&h, cx, "c.txt");
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.splitEditor",
                &nv_shell::groups::target_args(0, c),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(group_tabs(&h, cx, 0), ["^c.txt", "a.txt", "b.txt"]);
    assert_eq!(group_tabs(&h, cx, 1), ["c.txt"]);
}

/// Don't Save discards what the question named. An editor that became unsaved while it was up
/// was not named: it is asked about on its own and stays until the answer.
#[gpui::test]
fn dont_save_does_not_discard_an_editor_that_became_dirty_during_the_question(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    three(&h, cx); // c.txt is active
    cx.simulate_input(h.any, "x");
    run(&h, cx, "workbench.action.closeAllEditors");
    let first = cx.pending_prompt().expect("asks about c.txt").0;
    assert!(
        first.contains("c.txt") && !first.contains("b.txt"),
        "{first}"
    );
    let b = h.dir.join("b.txt");
    h.open(cx, &b);
    cx.simulate_input(h.any, "y");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    let second = cx.pending_prompt().expect("asks about b.txt").0;
    assert!(
        second.contains("b.txt") && !second.contains("c.txt"),
        "{second}"
    );
    assert_eq!(tabs(&h, cx).len(), 3, "nothing closed yet");
    assert_eq!(h.text(cx), "yb.txt");
    // Cancel keeps all of it.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx).len(), 3);
    assert_eq!(h.text(cx), "yb.txt");
    // Asked again, Don't Save closes everything.
    run(&h, cx, "workbench.action.closeAllEditors");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(tabs(&h, cx).is_empty());
}

/// Cmd+W on a pinned tab does not close it (`workbench.editor.preventPinnedEditorClose`,
/// default "keyboardAndMouse"): the first unpinned editor is shown instead.
#[gpui::test]
fn cmd_w_on_a_pinned_tab_shows_the_first_unpinned_editor_instead(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor"); // c, active
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["^c.txt", "a.txt", "b.txt"]);
    assert_eq!(h.title(cx), "a.txt");
    // An unpinned tab closes as ever.
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["^c.txt", "b.txt"]);
    // With only pinned tabs left nothing closes.
    run(&h, cx, "workbench.action.closeOtherEditors");
    h.click(cx, "tab-0");
    run(&h, cx, "workbench.action.closeEditorsInGroup");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["^c.txt"]);
}

/// From the tab menu (the command gets the tab) and with the setting off, a pinned tab
/// closes.
#[gpui::test]
fn a_pinned_tab_closes_from_its_menu_or_when_the_setting_is_never(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor"); // c
    let c = doc_named(&h, cx, "c.txt");
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.closeActiveEditor",
                &nv_shell::groups::target_args(0, c),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx), ["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.pinEditor"); // b? the active one
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{"workbench.editor.preventPinnedEditorClose": "never"}"#,
                ))
                .unwrap()
        })
        .unwrap();
    let before = tabs(&h, cx).len();
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(tabs(&h, cx).len(), before - 1);
}

/// Cmd+W on the pinned active tab with the setting at `value` (JSON): whether it closed.
fn cmd_w_closes_pinned(cx: &mut TestAppContext, value: &str) -> bool {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.pinEditor"); // c, active
    let json = format!(r#"{{"workbench.editor.preventPinnedEditorClose": {value}}}"#);
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(&json)).unwrap())
        .unwrap();
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    !tabs(&h, cx).iter().any(|t| t == "^c.txt")
}

/// The keyboard is blocked for `keyboard` and `keyboardAndMouse`; `mouse` and `never` let
/// Cmd+W close the pinned tab.
#[gpui::test]
fn keyboard_and_keyboard_and_mouse_block_cmd_w_on_a_pinned_tab(cx: &mut TestAppContext) {
    assert!(!cmd_w_closes_pinned(cx, r#""keyboard""#));
}

#[gpui::test]
fn keyboard_and_mouse_blocks_cmd_w_on_a_pinned_tab(cx: &mut TestAppContext) {
    assert!(!cmd_w_closes_pinned(cx, r#""keyboardAndMouse""#));
}

#[gpui::test]
fn mouse_alone_lets_cmd_w_close_a_pinned_tab(cx: &mut TestAppContext) {
    assert!(cmd_w_closes_pinned(cx, r#""mouse""#));
}

/// A value outside the setting's enum falls back to VS Code's default: the keyboard is
/// blocked.
#[gpui::test]
fn an_unknown_value_blocks_cmd_w_like_the_default(cx: &mut TestAppContext) {
    assert!(!cmd_w_closes_pinned(cx, r#""whenever""#));
}

#[gpui::test]
fn a_value_of_the_wrong_type_blocks_cmd_w_like_the_default(cx: &mut TestAppContext) {
    assert!(!cmd_w_closes_pinned(cx, "7"));
}

/// `.sticky.dirty .action-label:not(:hover)` shows `pinned-dirty`; under the pointer it is
/// the plain pin.
#[gpui::test]
fn a_dirty_pinned_tab_shows_the_pin_under_the_pointer(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    cx.simulate_input(h.any, "x");
    run(&h, cx, "workbench.action.pinEditor");
    assert!(h.bounds(cx, "tab-pinned-dirty-glyph-0").is_some());
    assert!(h.bounds(cx, "tab-pin-glyph-0").is_none());
    let b = h.bounds(cx, "tab-close-0").expect("drawn");
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(b.center(), None, Modifiers::none());
    vcx.run_until_parked();
    assert!(h.bounds(cx, "tab-pin-glyph-0").is_some());
    assert!(h.bounds(cx, "tab-pinned-dirty-glyph-0").is_none());
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(
        gpui::point(gpui::px(900.), gpui::px(500.)),
        None,
        Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(h.bounds(cx, "tab-pinned-dirty-glyph-0").is_some());
}

/// Middle-click on a tab closes it (VS Code's `auxclick`); a pinned tab stays unless
/// `workbench.editor.preventPinnedEditorClose` lets the mouse close it.
#[gpui::test]
fn middle_click_closes_a_tab_but_not_a_pinned_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    let middle = |h: &Harness, cx: &mut TestAppContext, selector: &'static str| {
        let at = h.bounds(cx, selector).unwrap().center();
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
        vcx.simulate_mouse_up(at, MouseButton::Middle, Modifiers::none());
        vcx.run_until_parked();
    };
    middle(&h, cx, "tab-1");
    assert_eq!(tabs(&h, cx), ["a.txt", "c.txt"]);
    run(&h, cx, "workbench.action.firstEditorInGroup");
    run(&h, cx, "workbench.action.pinEditor");
    assert_eq!(tabs(&h, cx), ["^a.txt", "c.txt"]);
    middle(&h, cx, "tab-0");
    assert_eq!(
        tabs(&h, cx),
        ["^a.txt", "c.txt"],
        "pinned: the mouse cannot close it"
    );
}

/// `bsi.run` case 1 reverts what it asked about: "Don't Save" for a document that a pinned tab
/// in another group keeps open leaves that tab with the saved text.
#[gpui::test]
fn close_all_editors_dont_save_reverts_a_document_a_pinned_tab_keeps(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a.txt");
    h.open(cx, &a);
    run(&h, cx, "workbench.action.pinEditor");
    run(&h, cx, "workbench.action.splitEditorRight");
    cx.simulate_input(h.any, "x");
    assert!(h.edited(cx));
    run(&h, cx, "workbench.action.closeAllEditors");
    assert!(cx.pending_prompt().is_some());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(group_tabs(&h, cx, 0), ["^a.txt"]);
    assert!(!h.edited(cx), "the pinned tab shows the saved text");
}
