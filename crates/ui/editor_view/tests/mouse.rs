//! Mouse and wheel input on an EditorView. The test platform's text system advances every
//! char by 0.6 × 12px = 7.2px, so the gutter is 18 + 5 × 7.2 + 26 = 80px wide and rows are 18px.
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px,
};
use nv_editor::testing::{editor, marked};
use nv_editor_view::{EditorStyle, EditorView};
use nv_theme::Theme;

const TEXT_X: f32 = 80.0;
const CHAR: f32 = 7.2;
const ROW: f32 = 18.0;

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
