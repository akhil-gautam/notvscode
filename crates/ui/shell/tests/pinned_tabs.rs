//! Pinned tabs (VS Code's sticky editors): Pin / Unpin Editor, the pin icon in the tab, pinned
//! tabs first, and the Close commands that leave them open.
mod support;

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
fn split_left_puts_the_clicked_editor_in_a_new_group_on_the_left(cx: &mut TestAppContext) {
    let h = setup(cx);
    three(&h, cx);
    run(&h, cx, "workbench.action.splitEditorLeft");
    assert_eq!(groups(&h, cx), [vec!["c.txt"], vec!["a.txt", "b.txt"]]);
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
fn split_right_from_a_tab_moves_that_editor_and_leaves_the_source_group_s_active_tab(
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
    assert_eq!(groups(&h, cx), [vec!["b.txt", "c.txt"], vec!["a.txt"]]);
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
