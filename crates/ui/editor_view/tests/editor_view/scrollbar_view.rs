//! The editor's scrollbars show and hide like VS Code's: on a scroll for 500ms, while the
//! pointer is over the editor and while a slider is dragged; they fade out over 800ms, take
//! the pointer (an arrow) only while shown, and colour the slider on hover and drag.
use gpui::{
    CursorStyle, Entity, Focusable, Modifiers, MouseButton, Pixels, Point, ScrollDelta,
    ScrollWheelEvent, TestAppContext, VisualTestContext, point, px,
};
use nv_editor::testing::editor;
use nv_editor_view::{EditorStyle, EditorView, scrollbars::SliderState};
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

fn long_file(cx: &mut TestAppContext) -> (Entity<EditorView>, &mut VisualTestContext) {
    open(cx, &format!("|{}", "line\n".repeat(300)))
}

fn wait(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// (shown, opacity) of the vertical scrollbar now.
fn vertical(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (bool, f32) {
    let now = cx.executor().now();
    view.read_with(cx, |v, _| {
        let bar = v.scrollbars().vertical();
        (bar.is_visible(), bar.opacity(now))
    })
}

fn size(cx: &mut VisualTestContext) -> (f32, f32) {
    cx.update(|window, _| {
        let s = window.viewport_size();
        (s.width.as_f32(), s.height.as_f32())
    })
}

fn move_to(cx: &mut VisualTestContext, p: Point<Pixels>) {
    cx.simulate_mouse_move(p, None, Modifiers::default());
}

fn cursor(view: &Entity<EditorView>, cx: &mut VisualTestContext, p: Point<Pixels>) -> CursorStyle {
    view.read_with(cx, |v, _| v.cursor_style_at(p))
}

/// The test window starts with the pointer at its origin, over the editor: move it away and
/// let the scrollbars fade.
fn pointer_away(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    move_to(cx, point(px(-20.), px(-20.)));
    wait(cx, 2_000);
    assert_eq!(vertical(view, cx), (false, 0.0));
}

#[gpui::test]
fn a_scroll_shows_the_sliders_for_500ms_then_they_fade(cx: &mut TestAppContext) {
    let (view, cx) = long_file(cx);
    pointer_away(&view, cx);
    // A scroll with the pointer elsewhere (a page down, the cursor leaving the view).
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_scroll_row(10.0))
    });
    cx.run_until_parked();
    assert_eq!(vertical(&view, cx), (true, 0.0));
    wait(cx, 50);
    assert_eq!(vertical(&view, cx), (true, 0.5), "fading in over 100ms");
    wait(cx, 449);
    assert_eq!(vertical(&view, cx), (true, 1.0));
    wait(cx, 1);
    assert_eq!(vertical(&view, cx), (false, 1.0), "hidden: the fade starts");
    wait(cx, 400);
    assert_eq!(vertical(&view, cx), (false, 0.5));
    wait(cx, 400);
    assert_eq!(vertical(&view, cx), (false, 0.0));
}

#[gpui::test]
fn a_wheel_scroll_shows_the_sliders_while_the_pointer_stays(cx: &mut TestAppContext) {
    // The wheel only reaches the editor under the pointer, which is then over it.
    let (view, cx) = long_file(cx);
    pointer_away(&view, cx);
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(200.), px(100.)),
        delta: ScrollDelta::Lines(point(0.0, -3.0)),
        ..Default::default()
    });
    assert!(vertical(&view, cx).0);
    wait(cx, 2_000);
    assert_eq!(vertical(&view, cx), (true, 1.0));
}

#[gpui::test]
fn a_change_of_scroll_height_shows_the_sliders(cx: &mut TestAppContext) {
    // `onScroll` fires for dimension changes too: a new line grows the scroll height.
    let (view, cx) = long_file(cx);
    pointer_away(&view, cx);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.input_text(None, "x")).unwrap()
    });
    cx.run_until_parked();
    assert!(!vertical(&view, cx).0, "same size: no scroll event");
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.input_text(None, "\n")).unwrap()
    });
    cx.run_until_parked();
    assert!(vertical(&view, cx).0);
    wait(cx, 500);
    assert!(!vertical(&view, cx).0);
}

#[gpui::test]
fn the_pointer_over_the_editor_keeps_the_sliders_shown(cx: &mut TestAppContext) {
    let (view, cx) = long_file(cx);
    pointer_away(&view, cx);
    move_to(cx, point(px(200.), px(100.)));
    assert!(vertical(&view, cx).0);
    wait(cx, 5_000);
    assert_eq!(vertical(&view, cx), (true, 1.0), "no timeout while hovered");
    // Typing does not count as leaving.
    cx.simulate_input("x");
    wait(cx, 1_000);
    assert!(vertical(&view, cx).0);
    move_to(cx, point(px(-20.), px(-20.)));
    assert_eq!(vertical(&view, cx), (false, 1.0));
    wait(cx, 800);
    assert_eq!(vertical(&view, cx), (false, 0.0));
}

#[gpui::test]
fn a_shown_scrollbar_takes_the_pointer_as_an_arrow(cx: &mut TestAppContext) {
    let (view, cx) = long_file(cx);
    let (w, _) = size(cx);
    let bar = point(px(w - 5.0), px(300.));
    let text = point(px(200.), px(100.));
    move_to(cx, text);
    assert_eq!(cursor(&view, cx, bar), CursorStyle::Arrow);
    assert_eq!(cursor(&view, cx, text), CursorStyle::IBeam);
    move_to(cx, point(px(-20.), px(-20.)));
    wait(cx, 1_000);
    // `.invisible{pointer-events:none}`: the pointer goes through to the text.
    assert_eq!(cursor(&view, cx, bar), CursorStyle::IBeam);
}

#[gpui::test]
fn the_slider_is_coloured_on_hover_and_while_dragged(cx: &mut TestAppContext) {
    let (view, cx) = long_file(cx);
    let (w, h) = size(cx);
    let states = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.slider_states());
    let on_slider = point(px(w - 5.0), px(5.0));
    move_to(cx, point(px(w - 5.0), px(h - 5.0)));
    assert_eq!(
        states(cx),
        [SliderState::Normal, SliderState::Normal],
        "on the track"
    );
    move_to(cx, on_slider);
    assert_eq!(states(cx)[0], SliderState::Hovered);
    cx.simulate_mouse_down(on_slider, MouseButton::Left, Modifiers::default());
    assert_eq!(states(cx)[0], SliderState::Active);
    // Dragged outside the editor, it stays shown and active until the button comes up.
    let outside = point(px(w - 5.0), px(-40.0));
    cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
    wait(cx, 1_000);
    assert_eq!(states(cx)[0], SliderState::Active);
    assert!(vertical(&view, cx).0);
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    assert_eq!(states(cx)[0], SliderState::Normal);
    assert_eq!(
        vertical(&view, cx),
        (false, 1.0),
        "released outside: the fade starts"
    );
}
