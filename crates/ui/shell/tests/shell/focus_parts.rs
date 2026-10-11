//! Full screen and the focus-part commands (F6 ring, Cmd+0, Focus into Panel / Secondary
//! Side Bar). Golden ring order from VS Code 1.141.0's `findVisibleNeighbour`.
use crate::support;

use gpui::TestAppContext;
use nv_shell::focus_parts::{FocusPart, next_part};
use support::{Harness, setup};

fn all(_: FocusPart) -> bool {
    true
}

#[test]
fn the_ring_forward_visits_the_visible_parts_and_skips_the_hidden_ones() {
    use FocusPart::*;
    assert_eq!(next_part(Some(Editor), true, all), Panel);
    assert_eq!(next_part(Some(Panel), true, all), AuxiliaryBar);
    assert_eq!(next_part(Some(AuxiliaryBar), true, all), SideBar);
    assert_eq!(next_part(Some(SideBar), true, all), Editor);
    assert_eq!(next_part(Some(Editor), true, |p| p != Panel), AuxiliaryBar);
    assert_eq!(next_part(Some(Editor), true, |p| p == Editor), Editor);
    assert_eq!(next_part(Some(SideBar), true, |p| p == Editor), Editor);
}

#[test]
fn the_ring_backward_is_the_reverse() {
    use FocusPart::*;
    assert_eq!(next_part(Some(Editor), false, all), SideBar);
    assert_eq!(next_part(Some(SideBar), false, all), AuxiliaryBar);
    assert_eq!(next_part(Some(AuxiliaryBar), false, all), Panel);
    assert_eq!(next_part(Some(Panel), false, all), Editor);
    assert_eq!(
        next_part(Some(Editor), false, |p| p != SideBar),
        AuxiliaryBar
    );
}

#[test]
fn no_focused_part_means_the_editor() {
    assert_eq!(next_part(None, true, all), FocusPart::Editor);
    assert_eq!(next_part(None, false, all), FocusPart::Editor);
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn open_a(h: &Harness, cx: &mut TestAppContext) {
    let path = h.file("a.txt", "a");
    h.open(cx, &path);
}

/// Which of the four focus keys hold, in ring order: editor, panel, aux bar, side bar.
fn focus(h: &Harness, cx: &mut TestAppContext) -> [bool; 4] {
    let ctx = h.context(cx);
    [
        ctx.is_true("editorTextFocus"),
        ctx.is_true("panelFocus"),
        ctx.is_true("auxiliaryBarFocus"),
        ctx.is_true("sideBarFocus"),
    ]
}

#[gpui::test]
fn f6_cycles_through_the_visible_parts(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.togglePanel");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.panel_visible
                && wb.aux_visible
                && wb.sidebar_visible)
            .unwrap()
    );
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    assert_eq!(
        focus(&h, cx),
        [true, false, false, false],
        "starts in the editor"
    );
    cx.simulate_keystrokes(h.any, "f6");
    assert_eq!(focus(&h, cx), [false, true, false, false], "panel");
    cx.simulate_keystrokes(h.any, "f6");
    assert_eq!(
        focus(&h, cx),
        [false, false, true, false],
        "secondary side bar"
    );
    cx.simulate_keystrokes(h.any, "f6");
    assert_eq!(focus(&h, cx), [false, false, false, true], "side bar");
    cx.simulate_keystrokes(h.any, "f6");
    assert_eq!(
        focus(&h, cx),
        [true, false, false, false],
        "back in the editor"
    );
    // The other way.
    cx.simulate_keystrokes(h.any, "shift-f6");
    assert_eq!(focus(&h, cx), [false, false, false, true], "side bar");
    cx.simulate_keystrokes(h.any, "shift-f6");
    assert_eq!(
        focus(&h, cx),
        [false, false, true, false],
        "secondary side bar"
    );
    cx.simulate_keystrokes(h.any, "shift-f6");
    assert_eq!(focus(&h, cx), [false, true, false, false], "panel");
    cx.simulate_keystrokes(h.any, "shift-f6");
    assert_eq!(focus(&h, cx), [true, false, false, false], "editor");
    // A hidden panel is skipped.
    run(&h, cx, "workbench.action.togglePanel");
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    cx.simulate_keystrokes(h.any, "f6");
    assert_eq!(
        focus(&h, cx),
        [false, false, true, false],
        "the panel is skipped"
    );
}

#[gpui::test]
fn cmd_0_focuses_the_side_bar_and_shows_it_when_hidden(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleSidebarVisibility");
    assert!(!h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap());
    assert!(!h.context_true(cx, "sideBarFocus"));
    cx.simulate_keystrokes(h.any, "cmd-0");
    assert!(h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap());
    assert!(h.context_true(cx, "sideBarFocus"));
    // With the Search view active the query input takes the focus.
    cx.simulate_keystrokes(h.any, "cmd-shift-f");
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    assert!(!h.context_true(cx, "sideBarFocus"));
    cx.simulate_keystrokes(h.any, "cmd-0");
    assert!(h.context_true(cx, "sideBarFocus"));
    assert!(
        h.context_true(cx, "searchViewletFocus"),
        "the query input has it"
    );
}

#[gpui::test]
fn focus_panel_and_focus_auxiliary_bar_show_the_part_and_focus_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    run(&h, cx, "workbench.action.focusPanel");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert!(h.context_true(cx, "panelFocus"));
    run(&h, cx, "workbench.action.toggleAuxiliaryBar");
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    assert!(!h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    run(&h, cx, "workbench.action.focusAuxiliaryBar");
    assert!(h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    assert!(h.context_true(cx, "auxiliaryBarFocus"));
    assert!(!h.context_true(cx, "panelFocus"));
}

#[gpui::test]
fn ctrl_cmd_f_toggles_full_screen_and_the_context_key_follows(cx: &mut TestAppContext) {
    let h = setup(cx);
    let full = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |_, window, _| window.is_fullscreen())
            .unwrap()
    };
    assert!(!full(cx));
    assert!(!h.context_true(cx, "isFullscreen"));
    cx.simulate_keystrokes(h.any, "ctrl-cmd-f");
    assert!(full(cx));
    assert!(h.context_true(cx, "isFullscreen"));
    cx.simulate_keystrokes(h.any, "ctrl-cmd-f");
    assert!(!full(cx));
    assert!(!h.context_true(cx, "isFullscreen"));
}
