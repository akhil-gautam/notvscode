//! The bottom panel: tabs, each view's toggle command, Hide Panel and maximize.
mod support;

use gpui::{TestAppContext, px};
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
    assert_eq!(normal.size.height, px(nv_shell::layout::PANEL_HEIGHT));
    h.click(cx, "panel-maximize");
    assert_eq!(state(&h, cx), (true, PanelView::Terminal, true));
    assert!(
        h.bounds(cx, "editor-card").is_none(),
        "the editor area is hidden"
    );
    let max = h.bounds(cx, "panel-card").unwrap();
    assert!(max.size.height > normal.size.height * 3.);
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
    let body = h.bounds(cx, "panel-body").unwrap();
    assert!(body.size.height > px(100.));
}
