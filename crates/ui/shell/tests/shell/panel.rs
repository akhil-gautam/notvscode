//! The bottom panel: tabs, each view's toggle command, Hide Panel and maximize.
use crate::support;

use gpui::{Focusable, TestAppContext, px};
use nv_shell::panel::PanelView;
use support::{Harness, setup};

fn state(h: &Harness, cx: &mut TestAppContext) -> (bool, PanelView, bool) {
    h.window
        .update(cx, |wb, _, _| {
            (wb.panel_visible, wb.panel_view, wb.panel_maximized)
        })
        .unwrap()
}

#[gpui::test]
fn view_commands_show_their_view_or_hide_the_panel(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-m");
    cx.run_until_parked();
    assert_eq!(state(&h, cx), (true, PanelView::Problems, false));
    h.bounds(cx, "panel-tab-problems").expect("drawn");
    // A `CompositePart` title, like the side bar's: `AREA_HEIGHT_MODERN_UI` with floating
    // panels.
    let title = h.bounds(cx, "panel-title").unwrap();
    assert_eq!(title.size.height, px(32.));
    let indicator = h.bounds(cx, "panel-active-indicator").unwrap();
    let tab = h.bounds(cx, "panel-tab-problems").unwrap();
    assert_eq!(indicator.size.height, px(1.));
    // Under the label, which the tab pads 10px.
    assert_eq!(indicator.origin.x, tab.origin.x);
    cx.simulate_keystrokes(h.any, "shift-cmd-u");
    cx.run_until_parked();
    assert_eq!(state(&h, cx), (true, PanelView::Output, false));
    // The shown view's command hides the panel.
    cx.simulate_keystrokes(h.any, "shift-cmd-u");
    cx.run_until_parked();
    assert!(!state(&h, cx).0);
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert_eq!(state(&h, cx), (true, PanelView::Terminal, false));
    h.click(cx, "panel-tab-debug-console");
    assert_eq!(state(&h, cx).1, PanelView::DebugConsole);
    h.click(cx, "panel-close");
    assert!(!state(&h, cx).0);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    assert_eq!(state(&h, cx), (true, PanelView::DebugConsole, false));
}

#[gpui::test]
fn maximize_gives_the_panel_the_editor_area(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    let normal = h.bounds(cx, "panel-card").unwrap();
    // The default bottom panel is a third of the window's height (bundle `height / 3`).
    let window_height = h
        .window
        .update(cx, |_, w, _| w.viewport_size().height.as_f32())
        .unwrap();
    assert_eq!(normal.size.height, px(window_height / 3.0));
    h.click(cx, "panel-maximize");
    assert_eq!(state(&h, cx), (true, PanelView::Terminal, true));
    assert!(
        h.bounds(cx, "editor-card").is_none(),
        "the editor area is hidden"
    );
    let max = h.bounds(cx, "panel-card").unwrap();
    assert!(max.size.height > normal.size.height * 2.);
    h.click(cx, "panel-maximize");
    assert!(!state(&h, cx).2);
    h.bounds(cx, "editor-card").expect("back");
    // Maximizing while hidden shows the panel maximized.
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.toggleMaximizedPanel", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(state(&h, cx), (true, PanelView::Terminal, true));
}

#[gpui::test]
fn problems_says_there_are_none(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-m");
    cx.run_until_parked();
    let message = h.window.update(cx, |wb, _, _| wb.panel_message()).unwrap();
    assert_eq!(
        message,
        Some("No problems have been detected in the workspace.")
    );
    // `.markers-panel-container .message-box-container{line-height:22px;padding-left:20px}`
    let body = h.bounds(cx, "panel-body").unwrap();
    let drawn = h.bounds(cx, "panel-message").expect("the message is drawn");
    assert_eq!(drawn.origin, body.origin);
    assert_eq!(drawn.size.height, px(22.));
    h.click(cx, "panel-tab-ports");
    let message = h.window.update(cx, |wb, _, _| wb.panel_message()).unwrap();
    assert_eq!(
        message,
        Some("No forwarded ports. Forward a port to access your running services locally.")
    );
    h.click(cx, "panel-tab-output");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.panel_message()).unwrap(),
        None
    );
    assert!(h.bounds(cx, "panel-message").is_none());
}

#[gpui::test]
fn a_view_command_focuses_a_shown_panel_before_hiding_it(cx: &mut TestAppContext) {
    // VS Code's panel view-container toggle: `!isViewContainerVisible || !hasFocus(panel)`
    // opens and focuses it, otherwise it closes.
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    let focus = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                let editor = wb
                    .active_view()
                    .is_some_and(|v| v.focus_handle(cx).is_focused(window));
                (wb.panel_focus.contains_focused(window, cx), editor)
            })
            .unwrap()
    };
    let key = |cx: &mut TestAppContext, k: &str| {
        cx.simulate_keystrokes(h.any, k);
        cx.run_until_parked();
    };
    assert_eq!(focus(cx), (false, true));
    key(cx, "ctrl-`");
    assert_eq!(state(&h, cx), (true, PanelView::Terminal, false));
    assert_eq!(focus(cx), (true, false), "opening focuses the panel");
    key(cx, "ctrl-`");
    assert!(!state(&h, cx).0, "shown and focused: it closes");
    assert_eq!(
        focus(cx),
        (false, true),
        "and the editor gets the focus back"
    );
    key(cx, "ctrl-`");
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
    key(cx, "ctrl-`");
    assert_eq!(state(&h, cx), (true, PanelView::Terminal, false));
    assert_eq!(
        focus(cx),
        (true, false),
        "shown, focus elsewhere: it focuses"
    );
    // Another view's command, panel focused: that view shows.
    key(cx, "shift-cmd-u");
    assert_eq!(state(&h, cx), (true, PanelView::Output, false));
    assert_eq!(focus(cx), (true, false));
    // Hide Panel with the focus in it focuses the editor too.
    key(cx, "cmd-j");
    assert!(!state(&h, cx).0);
    assert_eq!(focus(cx), (false, true));
    key(cx, "cmd-j");
    assert_eq!(state(&h, cx), (true, PanelView::Output, false));
    assert_eq!(focus(cx), (true, false), "Toggle Panel opens it focused");
}

#[gpui::test]
fn panel_focus_follows_the_focus_in_the_panel(cx: &mut TestAppContext) {
    // VS Code's `panelFocus`: the panel part has the focus.
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    assert!(!h.context_true(cx, "panelFocus"));
    cx.simulate_keystrokes(h.any, "ctrl-`");
    cx.run_until_parked();
    assert!(h.context_true(cx, "panelFocus"), "opened focused");
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!h.context_true(cx, "panelFocus"), "the editor has it");
    assert!(state(&h, cx).0, "still shown");
    h.click(cx, "panel-body");
    assert!(h.context_true(cx, "panelFocus"), "a click in the panel");
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "panelFocus"), "hidden");
}
