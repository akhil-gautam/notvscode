//! Mouse and wheel input on an EditorView. The test platform's text system advances every
//! char by 0.6 × 12px = 7.2px, so the gutter is 18 + round(3 × 7.2) + 26 = 66px wide and rows are 18px.
use gpui::{
    Entity, EntityInputHandler, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px,
};
use nv_editor::testing::{editor, marked};
use nv_editor_view::{EditorStyle, EditorView, plan::RectKind};
use nv_theme::Theme;
use std::time::Duration;

const TEXT_X: f32 = 66.0;
const CHAR: f32 = 7.2;
const ROW: f32 = 18.0;

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        // Without the minimap, so the text area reaches the right edge.
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        EditorView::new(editor(&text), style, window, cx)
    });
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    // The test platform does not activate new windows, and focus events need an active one.
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, _| marked(v.editor()))
}

/// Window position of text column `col` (chars) on row `row`, a bit right of the boundary.
fn at(row: u32, col: u32) -> Point<Pixels> {
    point(
        px(TEXT_X + col as f32 * CHAR + 1.0),
        px(row as f32 * ROW + 5.0),
    )
}

fn click(cx: &mut VisualTestContext, pos: Point<Pixels>, count: usize, modifiers: Modifiers) {
    cx.simulate_event(MouseDownEvent {
        position: pos,
        modifiers,
        button: MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: pos,
        modifiers,
        button: MouseButton::Left,
        click_count: count,
    });
}

#[gpui::test]
fn clicks_place_the_cursor_and_select_words_and_lines(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|hello world\nsecond");
    click(cx, at(1, 2), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "hello world\nse|cond");
    click(cx, at(0, 8), 2, Modifiers::default());
    assert_eq!(text(&view, cx), "hello «world|»\nsecond");
    click(cx, at(0, 1), 3, Modifiers::default());
    assert_eq!(text(&view, cx), "«hello world\n|»second");
    // Past the end of a line lands at its end; below the last row at the document end.
    click(cx, at(1, 40), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "hello world\nsecond|");
    click(cx, at(9, 0), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "hello world\nsecond|");
    // The left half of the last char is before it.
    click(cx, at(1, 5), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "hello world\nsecon|d");
}

#[gpui::test]
fn shift_and_alt_clicks(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "ab|cdef");
    click(cx, at(0, 5), 1, Modifiers::shift());
    assert_eq!(text(&view, cx), "ab«cde|»f");
    click(cx, at(0, 0), 1, Modifiers::default());
    click(cx, at(0, 3), 1, Modifiers::alt());
    // Alt-click keeps the first cursor primary (VS Code `createCursor`).
    assert_eq!(text(&view, cx), "‖abc|def");
}

#[gpui::test]
fn dragging_extends_the_selection(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|abc\ndef");
    cx.simulate_mouse_down(at(0, 1), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(at(1, 2), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at(1, 2), MouseButton::Left, Modifiers::default());
    assert_eq!(text(&view, cx), "a«bc\nde|»f");
    // Moving without the button does not select.
    cx.simulate_mouse_move(at(0, 0), None, Modifiers::default());
    assert_eq!(text(&view, cx), "a«bc\nde|»f");
}

#[gpui::test]
fn the_wheel_scrolls_by_rows_and_clamps(cx: &mut TestAppContext) {
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    let wheel = |cx: &mut VisualTestContext, delta: ScrollDelta| {
        cx.simulate_event(ScrollWheelEvent {
            position: at(1, 1),
            delta,
            ..Default::default()
        })
    };
    wheel(cx, ScrollDelta::Lines(point(0., -3.)));
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 3.0);
    wheel(cx, ScrollDelta::Pixels(point(px(0.), px(9.))));
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 2.5);
    wheel(cx, ScrollDelta::Lines(point(0., 100.)));
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 0.0);
}

fn wheel(cx: &mut VisualTestContext, delta: ScrollDelta) {
    cx.simulate_event(ScrollWheelEvent {
        position: at(1, 1),
        delta,
        ..Default::default()
    });
}

/// Paint a frame and return the view's horizontal scroll offset.
fn scroll_x(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    view.read_with(cx, |v, _| v.scroll_x())
}

#[gpui::test]
fn horizontal_wheel_scrolls_and_clicks_hit_test_through_the_offset(cx: &mut TestAppContext) {
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("|{long}\nshort"));
    scroll_x(&view, cx);
    wheel(cx, ScrollDelta::Pixels(point(px(-100.), px(0.))));
    assert_eq!(scroll_x(&view, cx), 100.0);
    // VS Code `scrollPredominantAxis`: the smaller axis of a diagonal delta is dropped.
    wheel(cx, ScrollDelta::Pixels(point(px(-30.), px(-10.))));
    assert_eq!(scroll_x(&view, cx), 130.0);
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 0.0);
    // 1px right of the gutter is text x 131: nearest boundary after 18 chars (129.6).
    click(cx, at(0, 0), 1, Modifiers::default());
    assert_eq!(
        text(&view, cx),
        format!("{}|{}\nshort", &long[..18], &long[18..])
    );
    wheel(cx, ScrollDelta::Pixels(point(px(1000.), px(0.))));
    assert_eq!(scroll_x(&view, cx), 0.0);
    wheel(cx, ScrollDelta::Pixels(point(px(-100_000.), px(0.))));
    // Clamped at scrollWidth - contentWidth: the longest line + 4 chars + the vertical
    // scrollbar (VS Code `_computeContentWidth`) past the text area.
    let width = cx.update(|window, _| window.viewport_size().width.as_f32());
    let max = (400.0f32 * CHAR).ceil() + 4.0 * CHAR + 14.0 - (width - TEXT_X);
    assert!((scroll_x(&view, cx) - max).abs() <= 1.0, "max {max}");
}

#[gpui::test]
fn a_12px_horizontal_scrollbar_shows_only_for_long_lines(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &format!("|{}", "x".repeat(400)));
    scroll_x(&view, cx);
    let thumb = view.read_with(cx, |v, _| {
        v.last_plan()
            .unwrap()
            .rects
            .iter()
            .find(|r| r.kind == RectKind::HorizontalScrollbarThumb)
            .copied()
    });
    let thumb = thumb.expect("long line shows the horizontal scrollbar");
    let height = cx.update(|window, _| window.viewport_size().height.as_f32());
    assert_eq!((thumb.x, thumb.y, thumb.h), (TEXT_X, height - 12.0, 12.0));
}

#[gpui::test]
fn short_lines_have_no_horizontal_scrollbar(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|short");
    scroll_x(&view, cx);
    let kinds: Vec<RectKind> = view.read_with(cx, |v, _| {
        v.last_plan()
            .unwrap()
            .rects
            .iter()
            .map(|r| r.kind)
            .collect()
    });
    assert!(
        !kinds.contains(&RectKind::HorizontalScrollbarThumb),
        "{kinds:?}"
    );
}

#[gpui::test]
fn the_cursor_is_revealed_horizontally(cx: &mut TestAppContext) {
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("{long}|"));
    scroll_x(&view, cx);
    cx.simulate_input("y");
    // VS Code `_computeScrollLeftToReveal`: the cursor plus 15px right padding must fit in
    // the viewport minus the vertical scrollbar.
    let width = cx.update(|window, _| window.viewport_size().width.as_f32());
    let cursor = (401.0 * CHAR).round();
    assert_eq!(scroll_x(&view, cx), cursor + 15.0 - (width - TEXT_X - 14.0));
    view.update(cx, |v, cx| {
        v.run_command("cursorHome", &nv_command::Args::none(), cx);
    });
    assert_eq!(scroll_x(&view, cx), 0.0);
}

#[gpui::test]
fn dragging_past_the_bottom_keeps_scrolling_while_the_button_is_held(cx: &mut TestAppContext) {
    let body: String = (0..300).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    let height = cx.update(|window, _| window.viewport_size().height.as_f32());
    cx.simulate_mouse_down(at(0, 1), MouseButton::Left, Modifiers::default());
    let below = point(px(TEXT_X + 1.0), px(height + 20.0));
    cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let (scroll, head_row) = view.read_with(cx, |v, _| {
        let ed = v.editor();
        (
            ed.scroll_row(),
            ed.display_point(ed.selections().primary().head).row,
        )
    });
    assert!(scroll > 1.0, "scrolled {scroll}");
    // The selection follows to the last visible row (VS Code `_execute`).
    let last_visible = (scroll + (height - 0.1) / ROW).floor() as u32;
    assert_eq!(head_row, last_visible);
    // Releasing the button (outside the editor) stops it.
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    let stopped = view.read_with(cx, |v, _| v.editor().scroll_row());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), stopped);
    assert!(!view.read_with(cx, |v, _| v.editor().is_dragging()));
}

#[gpui::test]
fn dragging_above_selects_to_the_first_visible_row_start(cx: &mut TestAppContext) {
    let body: String = (0..300).map(|i| format!("{i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{body}"));
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_scroll_row(100.0))
    });
    cx.run_until_parked();
    cx.simulate_mouse_down(at(3, 1), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        point(px(TEXT_X + 30.0), px(-40.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    let (scroll, head) = view.read_with(cx, |v, _| {
        let ed = v.editor();
        (ed.scroll_row(), ed.selections().primary().head)
    });
    assert!(scroll < 100.0, "scrolled {scroll}");
    let expected = view.read_with(cx, |v, _| {
        v.editor().rope().line_to_byte(scroll.floor() as usize)
    });
    assert_eq!(head, expected);
    cx.simulate_mouse_up(
        point(px(TEXT_X), px(-40.0)),
        MouseButton::Left,
        Modifiers::default(),
    );
}

#[gpui::test]
fn clicks_land_on_the_nearest_boundary_of_any_glyph(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|héllo");
    let x = |chars: f32| point(px(TEXT_X + chars * CHAR), px(5.0));
    // Right half of the second glyph (é, two bytes) goes after it.
    click(cx, x(1.75), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "hé|llo");
    // Left half of it goes before.
    click(cx, x(1.25), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "h|éllo");
    click(cx, x(2.75), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "hél|lo");
}

fn drag(
    cx: &mut VisualTestContext,
    from: Point<Pixels>,
    to: Point<Pixels>,
    count: usize,
    m: Modifiers,
) {
    cx.simulate_event(MouseDownEvent {
        position: from,
        modifiers: m,
        button: MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_mouse_move(to, MouseButton::Left, m);
    cx.simulate_event(MouseUpEvent {
        position: to,
        modifiers: m,
        button: MouseButton::Left,
        click_count: count,
    });
}

#[gpui::test]
fn shift_drag_extends_from_the_anchor(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "ab|cdef\nghij");
    drag(cx, at(0, 4), at(1, 1), 1, Modifiers::shift());
    assert_eq!(text(&view, cx), "ab«cdef\ng|»hij");
    // Dragging up and left of the anchor reverses it.
    drag(cx, at(1, 2), at(0, 1), 1, Modifiers::shift());
    assert_eq!(text(&view, cx), "a«|b»cdef\nghij");
}

#[gpui::test]
fn alt_drag_selects_with_the_added_cursor(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|abcdef\nghij");
    drag(cx, at(1, 1), at(1, 3), 1, Modifiers::alt());
    assert_eq!(text(&view, cx), "‖abcdef\ng«hi|»j");
}

#[gpui::test]
fn double_click_drag_extends_by_words(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "|one two three");
    drag(cx, at(0, 1), at(0, 5), 2, Modifiers::default());
    assert_eq!(text(&view, cx), "«one two|» three");
}

#[gpui::test]
fn a_click_during_composition_commits_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "ab|");
    view.update_in(cx, |v, window, cx| {
        v.replace_and_mark_text_in_range(None, "に", None, window, cx);
    });
    click(cx, at(0, 1), 1, Modifiers::default());
    view.update_in(cx, |v, window, cx| {
        assert_eq!(v.marked_text_range(window, cx), None);
    });
    assert_eq!(text(&view, cx), "a|bに");
    // The next composition starts at the click, not over the old marked text.
    view.update_in(cx, |v, window, cx| {
        v.replace_and_mark_text_in_range(None, "ほ", None, window, cx);
        v.replace_text_in_range(None, "ほ", window, cx);
    });
    assert_eq!(text(&view, cx), "aほ|bに");
}

#[gpui::test]
fn dragging_past_the_right_edge_scrolls_and_selects_to_the_line_end(cx: &mut TestAppContext) {
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("|{long}\n{long}"));
    scroll_x(&view, cx);
    let width = cx.update(|window, _| window.viewport_size().width.as_f32());
    cx.simulate_mouse_down(at(0, 1), MouseButton::Left, Modifiers::default());
    // Over the vertical scrollbar counts as right of the text (VS Code `outsidePosition`).
    let right = point(px(width - 5.0), px(ROW + 5.0));
    cx.simulate_mouse_move(right, MouseButton::Left, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let (scrolled, head) = view.read_with(cx, |v, _| {
        (v.scroll_x(), v.editor().selections().primary().head)
    });
    // At least VS Code's minimum speed, 30 fullwidth chars (12px) a second, halved.
    assert!(
        scrolled >= 0.2 * 30.0 * 12.0 * 0.5 - 12.0,
        "scrolled {scrolled}"
    );
    // The selection goes to the end of the pointer's line, and is not revealed there.
    assert_eq!(head, 2 * 400 + 1);
    assert!(scroll_x(&view, cx) < 2000.0);
    cx.simulate_mouse_up(right, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    let stopped = scroll_x(&view, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    assert_eq!(scroll_x(&view, cx), stopped);
}

#[gpui::test]
fn dragging_over_the_gutter_scrolls_left_and_selects_to_the_line_start(cx: &mut TestAppContext) {
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("|{long}\n{long}"));
    scroll_x(&view, cx);
    wheel(cx, ScrollDelta::Pixels(point(px(-1000.), px(0.))));
    assert_eq!(scroll_x(&view, cx), 1000.0);
    cx.simulate_mouse_down(at(0, 1), MouseButton::Left, Modifiers::default());
    let before = scroll_x(&view, cx);
    let left = point(px(TEXT_X - 30.0), px(ROW + 5.0));
    cx.simulate_mouse_move(left, MouseButton::Left, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let (scrolled, head) = view.read_with(cx, |v, _| {
        (v.scroll_x(), v.editor().selections().primary().head)
    });
    assert!(
        scrolled < before && scrolled > 0.0,
        "scrolled {before} -> {scrolled}"
    );
    assert_eq!(head, 401);
    cx.simulate_mouse_up(left, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn alt_wheel_scrolls_five_times_as_far(cx: &mut TestAppContext) {
    let body: String = (0..200).map(|i| format!("{i}\n")).collect();
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("|{long}\n{body}"));
    scroll_x(&view, cx);
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };
    let wheel = |cx: &mut VisualTestContext, delta: ScrollDelta| {
        cx.simulate_event(ScrollWheelEvent {
            position: at(1, 1),
            delta,
            modifiers: alt,
            ..Default::default()
        })
    };
    // `editor.fastScrollSensitivity` (5) multiplies both axes while alt is held.
    wheel(cx, ScrollDelta::Pixels(point(px(0.), px(-9.))));
    assert_eq!(view.read_with(cx, |v, _| v.editor().scroll_row()), 2.5);
    wheel(cx, ScrollDelta::Pixels(point(px(-20.), px(0.))));
    assert_eq!(scroll_x(&view, cx), 100.0);
}

/// The painted slider of `kind` (element-relative, which is window-relative here).
fn thumb(view: &Entity<EditorView>, cx: &mut VisualTestContext, kind: RectKind) -> (f32, f32) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        let r = v
            .last_plan()
            .unwrap()
            .rects
            .iter()
            .find(|r| r.kind == kind)
            .copied()
            .unwrap();
        if kind == RectKind::ScrollbarThumb {
            (r.y, r.h)
        } else {
            (r.x, r.w)
        }
    })
}

fn state(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (String, f32, f32, bool) {
    view.read_with(cx, |v, _| {
        (
            marked(v.editor()),
            v.editor().scroll_row(),
            v.scroll_x(),
            v.editor().is_dragging(),
        )
    })
}

#[gpui::test]
fn the_vertical_scrollbar_scrolls_and_never_selects(cx: &mut TestAppContext) {
    // VS Code `editor.scrollbar.scrollByPage` is false: a track click centres the slider on
    // the pointer (`getDesiredScrollPositionFromOffset`), then the slider drags from there.
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("|{long}\n{}", "line\n".repeat(300)));
    let (w, h) = cx.update(|window, _| {
        let s = window.viewport_size();
        (s.width.as_f32(), s.height.as_f32())
    });
    let (top, size) = thumb(&view, cx, RectKind::ScrollbarThumb);
    assert_eq!(top, 0.0);
    let before = text(&view, cx);
    let y = h * 0.75;
    let down = point(px(w - 5.0), px(y));
    cx.simulate_mouse_down(down, MouseButton::Left, Modifiers::default());
    let (top, _) = thumb(&view, cx, RectKind::ScrollbarThumb);
    assert!(
        (top + size / 2.0 - y).abs() <= 1.0,
        "{top} + {size}/2 vs {y}"
    );
    let (sel, row, _, dragging) = state(&view, cx);
    assert_eq!(sel, before);
    assert!(row > 0.0);
    assert!(!dragging, "no text drag");
    // Dragging moves the slider by the pointer's movement, and never scrolls sideways.
    let moved = point(px(w - 5.0), px(y - 40.0));
    cx.simulate_mouse_move(moved, MouseButton::Left, Modifiers::default());
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let (after, _) = thumb(&view, cx, RectKind::ScrollbarThumb);
    assert!((after - (top - 40.0)).abs() <= 1.0, "{after} vs {top} - 40");
    let (sel, moved_row, x, _) = state(&view, cx);
    assert_eq!((sel.as_str(), x), (before.as_str(), 0.0));
    assert!(moved_row < row);
    cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::default());
    // A press on the slider itself does not jump: it only drags.
    let on = point(px(w - 5.0), px(after + 2.0));
    cx.simulate_mouse_down(on, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(on, MouseButton::Left, Modifiers::default());
    assert_eq!(thumb(&view, cx, RectKind::ScrollbarThumb).0, after);
    assert_eq!(text(&view, cx), before);
}

#[gpui::test]
fn the_vertical_scrollbar_lies_right_of_the_minimap(cx: &mut TestAppContext) {
    // VS Code puts the minimap left of the vertical scrollbar: a press on the scrollbar
    // track scrolls there, it is not a minimap click.
    let content = format!("|{}", "line\n".repeat(300));
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor(&content),
            EditorStyle::from_theme(&Theme::dark_2026()),
            window,
            cx,
        )
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let (w, h) = cx.update(|window, _| {
        let s = window.viewport_size();
        (s.width.as_f32(), s.height.as_f32())
    });
    let (_, size) = thumb(&view, cx, RectKind::ScrollbarThumb);
    let y = h * 0.75;
    let down = point(px(w - 5.0), px(y));
    cx.simulate_mouse_down(down, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(down, MouseButton::Left, Modifiers::default());
    let (top, _) = thumb(&view, cx, RectKind::ScrollbarThumb);
    assert!(
        (top + size / 2.0 - y).abs() <= 1.0,
        "{top} + {size}/2 vs {y}"
    );
    assert_eq!(text(&view, cx), format!("|{}", "line\n".repeat(300)));
}

#[gpui::test]
fn the_horizontal_scrollbar_scrolls_and_never_selects(cx: &mut TestAppContext) {
    let long = "x".repeat(400);
    let (view, cx) = open(cx, &format!("|{long}\nshort"));
    let (w, h) = cx.update(|window, _| {
        let s = window.viewport_size();
        (s.width.as_f32(), s.height.as_f32())
    });
    let (left, size) = thumb(&view, cx, RectKind::HorizontalScrollbarThumb);
    assert_eq!(left, TEXT_X);
    // Just right of the slider, on the track.
    let x = TEXT_X + size + 50.0;
    assert!(x < w - 14.0);
    let down = point(px(x), px(h - 4.0));
    cx.simulate_mouse_down(down, MouseButton::Left, Modifiers::default());
    let (left, _) = thumb(&view, cx, RectKind::HorizontalScrollbarThumb);
    assert!(
        (left + size / 2.0 - x).abs() <= 1.0,
        "{left} + {size}/2 vs {x}"
    );
    let (sel, row, scrolled, dragging) = state(&view, cx);
    assert_eq!(
        (sel, row, dragging),
        (format!("|{long}\nshort"), 0.0, false)
    );
    assert!(scrolled > 0.0);
    let moved = point(px(x - 30.0), px(h - 4.0));
    cx.simulate_mouse_move(moved, MouseButton::Left, Modifiers::default());
    let (after, _) = thumb(&view, cx, RectKind::HorizontalScrollbarThumb);
    assert!(
        (after - (left - 30.0)).abs() <= 1.0,
        "{after} vs {left} - 30"
    );
    cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::default());
    assert_eq!(state(&view, cx).0, format!("|{long}\nshort"));
}

#[gpui::test]
fn without_a_scrollbar_the_strip_is_text(cx: &mut TestAppContext) {
    // `.monaco-scrollable-element>.invisible{opacity:0;pointer-events:none}`: a scrollbar
    // that is not needed lets the click through.
    let (view, cx) = open(cx, "|ab");
    let w = cx.update(|window, _| window.viewport_size().width.as_f32());
    click(cx, point(px(w - 5.0), px(5.0)), 1, Modifiers::default());
    assert_eq!(text(&view, cx), "ab|");
}
