//! Editor font zoom (`EditorZoom` `wR`, `FontInfo._create`, `_setupMouseWheelZoomListener`).
use gpui::{
    BorrowAppContext, Entity, Focusable, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext,
    VisualTestContext, point, px,
};
use nv_editor::testing::editor;
use nv_editor_view::{
    EditorStyle, EditorView,
    zoom::{EditorZoom, WheelZoom, wheel_modifier, zoomed},
};
use nv_theme::Theme;

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "{a} against {b}");
}

#[test]
fn the_level_is_clamped_to_minus_5_through_20() {
    let mut z = EditorZoom::default();
    assert!(z.set(25.0));
    assert_eq!(z.level(), 20.0);
    assert!(z.set(-9.0));
    assert_eq!(z.level(), -5.0);
    z.set(20.0);
    assert!(!z.set(20.0));
    assert!(z.set(2.5));
    assert_eq!(z.level(), 2.5);
}

#[test]
fn font_and_line_height_scale_by_a_tenth_per_level() {
    assert_eq!(zoomed(12.0, 18.0, 0.0), (12.0, 18.0));
    let (f, l) = zoomed(12.0, 18.0, 1.0);
    near(f, 13.2);
    assert_eq!(l, 19.0);
    let (f, l) = zoomed(12.0, 18.0, -1.0);
    near(f, 10.8);
    assert_eq!(l, 16.0);
    let (f, l) = zoomed(12.0, 18.0, 20.0);
    near(f, 36.0);
    assert_eq!(l, 54.0);
    let (f, l) = zoomed(12.0, 18.0, -5.0);
    near(f, 6.0);
    assert_eq!(l, 9.0);
    let (f, l) = zoomed(12.0, 18.0, 3.0);
    near(f, 15.6);
    assert_eq!(l, 23.0);
}

#[test]
fn the_line_height_is_truncated_not_rounded() {
    assert_eq!(zoomed(14.0, 21.0, 2.0).1, 25.0);
    assert_eq!(zoomed(10.0, 15.0, 1.0).1, 16.0);
}

#[test]
fn the_wheel_modifier_is_cmd_or_ctrl_without_shift_or_alt() {
    assert!(wheel_modifier(true, false, false, false));
    assert!(wheel_modifier(false, true, false, false));
    assert!(wheel_modifier(true, true, false, false));
    assert!(!wheel_modifier(true, false, true, false));
    assert!(!wheel_modifier(true, false, false, true));
    assert!(!wheel_modifier(false, false, false, false));
}

#[test]
fn a_physical_wheel_zooms_one_level_per_event() {
    let mut w = WheelZoom::default();
    assert_eq!(w.on_wheel(0, 3.0, true, true, 0.0), Some(1.0));
    assert_eq!(w.on_wheel(10, -0.2, true, true, 1.0), Some(0.0));
    assert_eq!(w.on_wheel(20, 3.0, true, false, 0.0), None);
    assert_eq!(w.on_wheel(30, -3.0, true, false, 0.0), None);
}

#[test]
fn a_trackpad_gesture_adds_a_fifth_of_the_accumulated_delta() {
    let mut w = WheelZoom::default();
    assert_eq!(w.on_wheel(0, 2.5, false, true, 0.0), Some(0.5));
    assert_eq!(w.on_wheel(20, 2.5, false, true, 0.5), Some(1.0));
    assert_eq!(w.on_wheel(40, 5.0, false, true, 1.0), Some(2.0));
}

#[test]
fn a_pause_over_50ms_starts_a_new_gesture_from_the_current_level() {
    let mut w = WheelZoom::default();
    w.on_wheel(0, 2.5, false, true, 0.0);
    w.on_wheel(20, 2.5, false, true, 0.5);
    w.on_wheel(40, 5.0, false, true, 1.0);
    assert_eq!(w.on_wheel(200, 5.0, false, true, 2.0), Some(3.0));
}

#[test]
fn the_modifier_is_latched_at_the_start_of_a_gesture() {
    let mut w = WheelZoom::default();
    assert_eq!(w.on_wheel(0, 5.0, false, true, 0.0), Some(1.0));
    assert_eq!(w.on_wheel(20, 5.0, false, false, 1.0), Some(2.0));
    let mut w = WheelZoom::default();
    assert_eq!(w.on_wheel(0, 5.0, false, false, 0.0), None);
    assert_eq!(w.on_wheel(20, 5.0, false, true, 0.0), None);
}

fn open(cx: &mut TestAppContext, wheel_zoom: bool) -> (Entity<EditorView>, &mut VisualTestContext) {
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        style.display.mouse_wheel_zoom = wheel_zoom;
        EditorView::new(editor(&format!("|abcdefgh\n{body}")), style, window, cx)
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn paint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn set_level(cx: &mut VisualTestContext, level: f64) {
    cx.update(|_, cx| {
        cx.update_global::<EditorZoom, _>(|z, _| {
            z.set(level);
        })
    });
    paint(cx);
}

fn second_row_y(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    view.read_with(cx, |v, _| v.last_plan().expect("a plan").rows[1].y)
}

#[gpui::test]
fn view_level_zoom_changes_the_effective_font_and_the_row_height(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, false);
    paint(cx);
    assert_eq!(second_row_y(&view, cx), 18.0);
    set_level(cx, 1.0);
    let (f, l) = view.read_with(cx, |v, cx| v.effective_font(cx));
    near(f.as_f32(), 13.2);
    assert_eq!(l.as_f32(), 19.0);
    assert_eq!(second_row_y(&view, cx), 19.0);
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 0.0);
    // A view created afterwards starts at the same size.
    let (other, cx) = open(cx, false);
    assert_eq!(second_row_y(&other, cx), 19.0);
    set_level(cx, 0.0);
    let (f, l) = other.read_with(cx, |v, cx| v.effective_font(cx));
    assert_eq!((f.as_f32(), l.as_f32()), (12.0, 18.0));
    assert_eq!(second_row_y(&other, cx), 18.0);
}

#[gpui::test]
fn every_open_view_follows_the_global(cx: &mut TestAppContext) {
    let (a, cx) = open(cx, false);
    let (b, cx) = open(cx, false);
    paint(cx);
    let before = (
        a.read_with(cx, |v, _| v.row_builds()),
        b.read_with(cx, |v, _| v.row_builds()),
    );
    set_level(cx, 2.0);
    assert!(a.read_with(cx, |v, _| v.row_builds()) > before.0);
    assert!(b.read_with(cx, |v, _| v.row_builds()) > before.1);
    set_level(cx, 0.0);
}

fn wheel(cx: &mut VisualTestContext, delta: ScrollDelta, modifiers: Modifiers) {
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(100.0), px(20.0)),
        delta,
        modifiers,
        ..Default::default()
    });
}

fn level(cx: &mut VisualTestContext) -> f64 {
    cx.update(|_, cx| cx.global::<EditorZoom>().level())
}

#[gpui::test]
fn the_wheel_zooms_only_with_the_setting_on_and_the_modifier_down(cx: &mut TestAppContext) {
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    let shift_cmd = Modifiers { shift: true, ..cmd };
    // Off by default: Cmd+wheel scrolls.
    let (view, cx) = open(cx, false);
    wheel(cx, ScrollDelta::Lines(point(0., -3.)), cmd);
    assert_eq!(level(cx), 0.0);
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 3.0);
    let (view, cx) = open(cx, true);
    wheel(cx, ScrollDelta::Lines(point(0., 3.)), cmd);
    assert_eq!(level(cx), 1.0);
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 0.0);
    wheel(cx, ScrollDelta::Lines(point(0., -1.)), cmd);
    assert_eq!(level(cx), 0.0);
    // Shift+Cmd scrolls.
    wheel(cx, ScrollDelta::Lines(point(0., -2.)), shift_cmd);
    assert_eq!(level(cx), 0.0);
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 2.0);
    // A trackpad (pixel) delta is `StandardWheelEvent.deltaY`, -deltaY / 40 ticks, and a gesture
    // adds a fifth of its ticks: 200 px is one level, 5 px is 1/40 of one.
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.set_scroll_row(0.0)));
    wheel(cx, ScrollDelta::Pixels(point(px(0.), px(200.0))), cmd);
    assert_eq!(level(cx), 1.0);
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 0.0);
    set_level(cx, 0.0);
}

#[gpui::test]
fn the_cache_is_rebuilt_when_the_font_size_changes(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, false);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(4)))
        })
    });
    paint(cx);
    let cursor_x = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let p = v.last_plan().expect("a plan");
            let c = p
                .rects
                .iter()
                .find(|r| r.kind == nv_editor_view::plan::RectKind::Cursor)
                .expect("a cursor");
            (c.x, p.text_x)
        })
    };
    let (x, text_x) = cursor_x(&view, cx);
    assert!((x - (text_x + 4.0 * 7.2 - 1.0)).abs() < 0.5, "{x} {text_x}");
    let before = view.read_with(cx, |v, _| v.row_builds());
    // Level 10 doubles the font: the shaped row must be made again at the new size, not
    // taken from the cache (a stale one puts the cursor at the old advance).
    set_level(cx, 10.0);
    assert_eq!(view.read_with(cx, |v, _| v.row_builds()), before + 1);
    let (x, text_x) = cursor_x(&view, cx);
    assert!(
        (x - (text_x + 4.0 * 14.4 - 1.0)).abs() < 0.5,
        "{x} {text_x}"
    );
    // A repaint at the same level reuses the rows.
    paint(cx);
    assert_eq!(view.read_with(cx, |v, _| v.row_builds()), before + 1);
    set_level(cx, 0.0);
}

#[gpui::test]
fn the_message_is_placed_at_the_zoomed_text_width(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, false);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.set_scroll_row(0.0)));
    set_level(cx, 10.0);
    // Level 10 doubles the 12px font: 14.4px per char on the test platform.
    view.update(cx, |v, cx| v.show_message("hi", 4, cx));
    paint(cx);
    let bounds = cx
        .debug_bounds("editor-message")
        .expect("the message renders");
    let text_x = view.read_with(cx, |v, _| v.last_plan().unwrap().text_x);
    assert!(
        (bounds.origin.x.as_f32() - (text_x + 4.0 * 14.4 - 6.0)).abs() < 0.5,
        "{:?} text_x {text_x}",
        bounds.origin
    );
    set_level(cx, 0.0);
}
