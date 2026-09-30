//! Timers that fire while the app is busy. AppKit runs the main queue inside nested run
//! loops (an activation, a window animation) while gpui is updating the app; a timer's
//! update then finds the app borrowed. It must not panic, and what it had to do still happens.
//! Each test fires the timer inside an update of the app, which is exactly that.
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
};
use nv_editor::testing::editor;
use nv_editor_view::{EditorStyle, EditorView};
use nv_theme::Theme;
use std::time::Duration;

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor(&text),
            EditorStyle::from_theme(&Theme::dark_2026()),
            window,
            cx,
        )
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

/// Lets `ms` pass inside an update of the app, running what becomes due then.
fn elapse_while_busy(cx: &mut VisualTestContext, ms: u64) {
    cx.update(|_, cx| {
        cx.background_executor()
            .advance_clock(Duration::from_millis(ms));
        cx.background_executor().run_until_parked();
    });
}

fn wait(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

#[gpui::test]
fn a_scrollbar_hide_that_finds_the_app_busy_hides_right_after(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &format!("|{}", "line\n".repeat(300)));
    cx.simulate_mouse_move(point(px(-20.), px(-20.)), None, Modifiers::default());
    wait(cx, 2_000);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_scroll_row(10.0))
    });
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.scrollbars().vertical().is_visible())
    };
    assert!(shown(cx));
    elapse_while_busy(cx, 600);
    assert!(shown(cx), "the hide could not run yet");
    wait(cx, 50);
    assert!(!shown(cx), "the hide ran once the app was free");
}

#[gpui::test]
fn a_blink_that_finds_the_app_busy_is_skipped(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|");
    let visible = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.cursor_visible());
    assert!(visible(cx));
    elapse_while_busy(cx, 510);
    assert!(visible(cx), "that blink was skipped");
    // The blinking goes on.
    wait(cx, 500);
    assert!(!visible(cx));
}

#[gpui::test]
fn a_drag_autoscroll_tick_that_finds_the_app_busy_is_skipped(cx: &mut TestAppContext) {
    let body: String = (0..300).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    let height = cx.update(|window, _| window.viewport_size().height.as_f32());
    cx.simulate_mouse_down(
        point(px(80.), px(5.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    let below = point(px(80.), px(height + 20.0));
    cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::default());
    elapse_while_busy(cx, 200);
    let scroll = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.editor().scroll_row());
    let before = scroll(cx);
    // The autoscroll goes on once the app is free.
    wait(cx, 200);
    assert!(scroll(cx) > before, "{} after {before}", scroll(cx));
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
}
