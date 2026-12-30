//! Selected-text drag and drop wired to the mouse (`editor.dragAndDrop`), VS Code 1.143.0
//! `DragAndDropController` and `MouseHandler` DND branch. The test platform's char advance is
//! 7.2px, line height 18px. Each `dnd_gN_*` group maps to job behaviour N.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{
    Entity, Focusable, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
    Point, Render, TestAppContext, VisualTestContext, Window, div, point, prelude::*, px, size,
};
use nv_command::Args;
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with, marked},
};
use nv_editor_view::{
    EditorStyle, EditorView,
    plan::{Rect, RectKind},
    style::hsla,
};
use nv_text::{Buffer, SelRange, Selections, SharedBuffer};
use nv_theme::Theme;
use std::time::Duration;

const BOX_W: f32 = 480.0;
const BOX_H: f32 = 220.0;

struct HostWrap(Entity<EditorView>);

impl Render for HostWrap {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        div().w(px(BOX_W)).h(px(BOX_H)).child(self.0.clone())
    }
}

struct Pair(Entity<EditorView>, Entity<EditorView>);

impl Render for Pair {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        div()
            .size_full()
            .flex()
            .child(div().w(px(BOX_W)).h(px(BOX_H)).child(self.0.clone()))
            .child(
                div()
                    .w(px(BOX_W))
                    .h(px(BOX_H))
                    .ml(px(20.))
                    .child(self.1.clone()),
            )
    }
}

fn style_dark() -> EditorStyle {
    EditorStyle {
        minimap: None,
        ..EditorStyle::from_theme(&Theme::dark_2026())
    }
}

fn activate(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&handle, cx);
    });
    paint(cx);
}

fn open_with(
    cx: &mut TestAppContext,
    make_editor: impl FnOnce() -> Editor + 'static,
    style: EditorStyle,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    // Build one editor for the view; `make_editor` closure form keeps call sites terse.
    let ed = make_editor();
    let (host, cx) = cx.add_window_view(move |window, cx| {
        HostWrap(cx.new(|cx| EditorView::new(ed, style, window, cx)))
    });
    let view = host.read_with(cx, |h, _| h.0.clone());
    cx.simulate_resize(size(px(700.), px(500.)));
    activate(&view, cx);
    (view, cx)
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    options: EditorOptions,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    open_with(cx, move || editor_with(&text, None, options), style_dark())
}

fn open_pair(
    cx: &mut TestAppContext,
    ed1: Editor,
    ed2: Editor,
) -> (
    Entity<EditorView>,
    Entity<EditorView>,
    &mut VisualTestContext,
) {
    let style = style_dark();
    let (pair, cx) = cx.add_window_view(move |window, cx| {
        let v1 = cx.new(|cx| EditorView::new(ed1, style.clone(), window, cx));
        let v2 = cx.new(|cx| EditorView::new(ed2, style, window, cx));
        Pair(v1, v2)
    });
    let (v1, v2) = pair.read_with(cx, |p, _| (p.0.clone(), p.1.clone()));
    cx.simulate_resize(size(px(1200.), px(500.)));
    activate(&v1, cx);
    activate(&v2, cx);
    (v1, v2, cx)
}

fn paint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, _| v.editor().text())
}

fn marked_text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, _| marked(v.editor()))
}

/// Window position of display row `row`, char column `col` (a point 1px right of the boundary).
fn pos(view: &Entity<EditorView>, cx: &VisualTestContext, row: u32, col: u32) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let b = v.last_bounds().expect("bounds");
        let p = v.last_plan().expect("plan");
        let y = p
            .rows
            .iter()
            .find(|r| r.row == row)
            .map(|r| r.y)
            .unwrap_or_else(|| {
                (row as f32 - v.editor().scroll_row()) * v.style().line_height.as_f32()
            });
        point(
            b.origin.x + px(p.text_x - p.scroll_x + col as f32 * 7.2 + 1.0),
            b.origin.y + px(y + 5.0),
        )
    })
}

fn pos_at_offset(
    view: &Entity<EditorView>,
    cx: &VisualTestContext,
    offset: usize,
) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let b = v.last_bounds().expect("bounds");
        let p = v.last_plan().expect("plan");
        let dp = v.editor().display_point(offset);
        let y = p
            .rows
            .iter()
            .find(|r| r.row == dp.row)
            .map(|r| r.y)
            .unwrap_or_else(|| {
                (dp.row as f32 - v.editor().scroll_row()) * v.style().line_height.as_f32()
            });
        point(
            b.origin.x + px(p.text_x - p.scroll_x + dp.column as f32 * 7.2 + 1.0),
            b.origin.y + px(y + 5.0),
        )
    })
}

fn gutter_pos(
    view: &Entity<EditorView>,
    cx: &VisualTestContext,
    row: u32,
    dx: f32,
) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let b = v.last_bounds().expect("bounds");
        let p = v.last_plan().expect("plan");
        let y = p
            .rows
            .iter()
            .find(|r| r.row == row)
            .map(|r| r.y)
            .unwrap_or(0.0);
        point(b.origin.x + px(dx), b.origin.y + px(y + 5.0))
    })
}

/// The drop indicator rect: a 2px-wide row-height bar that is not the cursor, at the target
/// position (or the only non-cursor 2px bar newly present).
fn indicator_rect(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Option<Rect> {
    paint(cx);
    view.read_with(cx, |v, _| {
        let p = v.last_plan()?;
        let lh = v.style().line_height.as_f32();
        p.rects
            .iter()
            .find(|r| r.w == 2.0 && (r.h - lh).abs() < 0.01 && r.kind != RectKind::Cursor)
            .copied()
    })
}

fn select(view: &Entity<EditorView>, cx: &mut VisualTestContext, a: usize, b: usize) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(Selections::single(SelRange::new(a, b)))
        })
    });
}

macro_rules! down {
    ($cx:expr, $p:expr, $m:expr) => {{
        let p = $p;
        $cx.simulate_mouse_down(p, MouseButton::Left, $m)
    }};
}
macro_rules! up {
    ($cx:expr, $p:expr, $m:expr) => {{
        let p = $p;
        $cx.simulate_mouse_up(p, MouseButton::Left, $m)
    }};
}
macro_rules! move_left {
    ($cx:expr, $p:expr, $m:expr) => {{
        let p = $p;
        $cx.simulate_mouse_move(p, MouseButton::Left, $m)
    }};
}

fn set_selection_and_paint(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    a: usize,
    b: usize,
) {
    select(view, cx, a, b);
    paint(cx);
}

fn expected_drop(text_src: &str, sel: std::ops::Range<usize>, target: usize, copy: bool) -> String {
    let mut ed = Editor::from_text(text_src);
    ed.set_selections(Selections::single(SelRange::new(sel.start, sel.end)));
    assert!(
        ed.drop_text(sel, target, copy),
        "reference drop must succeed"
    );
    ed.text()
}

// ---- Group 1 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g1_press_move_release_moves_text(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    let p_press = pos(&view, cx, 0, 1);
    let p_target = pos(&view, cx, 0, 5);
    down!(cx, p_press, Modifiers::default());
    // DND press does not collapse the selection on mousedown (`_dispatchMouse` skipped).
    assert_eq!(marked_text(&view, cx), "«ab|»cd ef");
    move_left!(cx, p_target, Modifiers::default());
    up!(cx, p_target, Modifiers::default());
    assert_eq!(text(&view, cx), "cd abef");
    assert_eq!(marked_text(&view, cx), "cd «ab|»ef");
    assert!(
        indicator_rect(&view, cx).is_none(),
        "indicator cleared on drop"
    );
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
        gpui::CursorStyle::IBeam
    );
}

#[gpui::test]
fn dnd_g1_alt_at_drop_copies_and_modifier_is_read_at_drop(cx: &mut TestAppContext) {
    // Alt held at drop: copy.
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    let p_press = pos(&view, cx, 0, 1);
    let p_target = pos(&view, cx, 0, 5);
    down!(cx, p_press, Modifiers::default());
    move_left!(cx, p_target, Modifiers::default());
    cx.simulate_modifiers_change(Modifiers::alt());
    up!(cx, p_target, Modifiers::alt());
    assert_eq!(text(&view, cx), expected_drop("abcd ef", 0..2, 5, true));
    assert_eq!(text(&view, cx), "abcd abef");
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        5..7
    );

    // Alt pressed mid-drag then released before drop: move (Alt read at the drop).
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    let p_press = pos(&view, cx, 0, 1);
    let p_target = pos(&view, cx, 0, 5);
    down!(cx, p_press, Modifiers::default());
    move_left!(cx, p_target, Modifiers::default());
    cx.simulate_modifiers_change(Modifiers::alt());
    cx.simulate_modifiers_change(Modifiers::default());
    up!(cx, p_target, Modifiers::default());
    assert_eq!(text(&view, cx), "cd abef");
}

#[gpui::test]
fn dnd_g1_alt_at_press_does_not_start_drag(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    let p_press = pos(&view, cx, 0, 1);
    let p_target = pos(&view, cx, 0, 5);
    down!(cx, p_press, Modifiers::alt());
    move_left!(cx, p_target, Modifiers::alt());
    up!(cx, p_target, Modifiers::alt());
    assert_eq!(text(&view, cx), "abcd ef");
    assert_eq!(view.read_with(cx, |v, _| v.editor().selections().len()), 1);
}

// ---- Group 2 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g2_press_release_inside_selection_collapses_at_position(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "one «two|» three", EditorOptions::default());
    let p = pos(&view, cx, 0, 6);
    down!(cx, p, Modifiers::default());
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        4..7
    );
    up!(cx, p, Modifiers::default());
    assert_eq!(text(&view, cx), "one two three");
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        6..6
    );
    assert_eq!(marked_text(&view, cx), "one tw|o three");
}

#[gpui::test]
fn dnd_g2_press_outside_selection_is_plain_selection_drag(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    down!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        5..5
    );
    move_left!(cx, pos(&view, cx, 0, 7), Modifiers::default());
    up!(cx, pos(&view, cx, 0, 7), Modifiers::default());
    assert_eq!(text(&view, cx), "abcd ef");
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        5..7
    );
}

fn click_count(cx: &mut VisualTestContext, p: Point<Pixels>, count: usize) {
    cx.simulate_event(MouseDownEvent {
        position: p,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: p,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: count,
    });
}

#[gpui::test]
fn dnd_g2_double_and_triple_clicks_behave_as_now(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«f|»oo bar", EditorOptions::default());
    let p1 = pos(&view, cx, 0, 1);
    click_count(cx, p1, 2);
    assert_eq!(marked_text(&view, cx), "«foo|» bar");
    // A press of detail 2 followed by a drag must not move the selected word's text.
    cx.simulate_event(MouseDownEvent {
        position: pos(&view, cx, 0, 1),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    move_left!(cx, pos(&view, cx, 0, 6), Modifiers::default());
    up!(cx, pos(&view, cx, 0, 6), Modifiers::default());
    assert_eq!(text(&view, cx), "foo bar");

    // Triple click selects the line, never starts a text move.
    let (view, cx) = open(cx, "«a|»bc\ndef\nghi", EditorOptions::default());
    click_count(cx, pos(&view, cx, 0, 1), 3);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        0..4
    );
    cx.simulate_event(MouseDownEvent {
        position: pos(&view, cx, 0, 2),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 3,
        first_mouse: false,
    });
    move_left!(cx, pos(&view, cx, 1, 1), Modifiers::default());
    up!(cx, pos(&view, cx, 1, 1), Modifiers::default());
    assert_eq!(text(&view, cx), "abc\ndef\nghi");
}

#[gpui::test]
fn dnd_g2_shift_alt_cmd_and_non_primary_presses(cx: &mut TestAppContext) {
    // Shift click inside the selection extends from the anchor as now.
    let (view, cx) = open(cx, "one «two|» three", EditorOptions::default());
    down!(cx, pos(&view, cx, 0, 5), Modifiers::shift());
    up!(cx, pos(&view, cx, 0, 5), Modifiers::shift());
    assert_eq!(text(&view, cx), "one two three");
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        4..5
    );

    // Alt click inside the selection adds a cursor, starts no drag.
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    click_count_mod(cx, pos(&view, cx, 0, 1), Modifiers::alt());
    assert_eq!(view.read_with(cx, |v, _| v.editor().selections().len()), 1);
    assert_eq!(text(&view, cx), "abcd ef");

    // Cmd click inside the selection collapses the cursor at the click as now.
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    click_count_mod(
        cx,
        pos(&view, cx, 0, 1),
        Modifiers {
            platform: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(text(&view, cx), "abcd ef");
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        1..1
    );

    // A press inside a NON-primary selection starts no text move (T19-03).
    let (view, cx) = open(cx, "«‖ab» «cd|»\nend", EditorOptions::default());
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary_index()),
        0
    );
    down!(cx, pos(&view, cx, 0, 4), Modifiers::default());
    move_left!(cx, pos(&view, cx, 1, 1), Modifiers::default());
    up!(cx, pos(&view, cx, 1, 1), Modifiers::default());
    assert_eq!(text(&view, cx), "ab cd\nend");
}

fn click_count_mod(cx: &mut VisualTestContext, p: Point<Pixels>, m: Modifiers) {
    down!(cx, p, m);
    up!(cx, p, m);
}

// ---- Group 3 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g3_indicator_colours_and_cursor_follow_bundle(cx: &mut TestAppContext) {
    // Theme border colours: vs-dark #AEAFAD, vs #000, hc-black #fff, hc-light #000.
    for (theme, border_rgb) in [
        (Theme::dark_2026(), 0xAEAFAD),
        (Theme::light_2026(), 0x000000),
        (
            Theme::builtin("Default High Contrast").expect("hc-black builtin"),
            0xFFFFFF,
        ),
        (
            Theme::builtin("Default High Contrast Light").expect("hc-light builtin"),
            0x000000,
        ),
    ] {
        let style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&theme)
        };
        let (view, cx) = open_with(
            cx,
            move || editor_with("«ab|»cd ef\nline2", None, EditorOptions::default()),
            style,
        );
        let p_press = pos(&view, cx, 0, 1);
        let p_target = pos(&view, cx, 1, 2);
        down!(cx, p_press, Modifiers::default());
        move_left!(cx, p_target, Modifiers::default());
        let r = indicator_rect(&view, cx).expect("drop indicator rect shown outside source");
        assert!((r.w - 2.0).abs() < 0.01);
        let want_border = {
            let c = nv_theme::Rgba::rgb(
                ((border_rgb >> 16) & 0xff) as u8,
                ((border_rgb >> 8) & 0xff) as u8,
                (border_rgb & 0xff) as u8,
            );
            Some(hsla(c))
        };
        assert_eq!(
            view.read_with(cx, |v, _| v.style().rect_color(r.kind, true)),
            want_border,
            "dnd-target border colour for theme {:?}",
            theme.kind
        );
        // Default mouse style during drag is CSS `default` (arrow).
        assert_eq!(
            view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
            gpui::CursorStyle::Arrow
        );

        // Over the source selection the indicator is removed.
        move_left!(cx, p_press, Modifiers::default());
        assert!(indicator_rect(&view, cx).is_none());
        move_left!(cx, p_target, Modifiers::default());
        assert!(indicator_rect(&view, cx).is_some());

        // Alt while dragging -> CSS `copy`; Alt release -> `default` (read on mouse moves too).
        move_left!(cx, p_target, Modifiers::alt());
        assert_eq!(
            view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
            gpui::CursorStyle::DragCopy
        );
        move_left!(cx, p_target, Modifiers::default());
        assert_eq!(
            view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
            gpui::CursorStyle::Arrow
        );
        cx.simulate_modifiers_change(Modifiers::alt());
        assert_eq!(
            view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
            gpui::CursorStyle::DragCopy
        );
        cx.simulate_modifiers_change(Modifiers::default());
        assert_eq!(
            view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
            gpui::CursorStyle::Arrow
        );

        // Drop or cancel returns the cursor to `text` (IBeam).
        up!(cx, p_target, Modifiers::default());
        assert!(indicator_rect(&view, cx).is_none());
        assert_eq!(
            view.read_with(cx, |v, _| v.cursor_style_at(p_target)),
            gpui::CursorStyle::IBeam
        );
    }
}

#[gpui::test]
fn dnd_g3_target_scrolled_into_view_and_no_held_edge_autoscroll(cx: &mut TestAppContext) {
    let body: String = (0..80).map(|i| format!("line{i:02}\n")).collect();
    let marked_src = format!("«line00|»\n{body}");
    let (view, cx) = open(cx, &marked_src, EditorOptions::default());
    // Trim selection to "line00" (0..6).
    set_selection_and_paint(&view, cx, 0, 6);
    let press = pos(&view, cx, 0, 2);
    down!(cx, press, Modifiers::default());
    // Move to a visible row below the source: visible already, no scroll needed.
    move_left!(cx, pos(&view, cx, 3, 2), Modifiers::default());
    let scroll_visible = view.read_with(cx, |v, _| v.editor().scroll_row());
    assert_eq!(scroll_visible, 0.0);
    assert!(indicator_rect(&view, cx).is_some());

    // Drag past the bottom edge: the target position is revealed into view.
    let bottom_outside = point(
        px(120.0),
        view.read_with(cx, |v, _| v.last_bounds().unwrap().bottom()) + px(35.),
    );
    move_left!(cx, bottom_outside, Modifiers::default());
    paint(cx);
    let scroll_after_edge = view.read_with(cx, |v, _| v.editor().scroll_row());
    assert!(
        scroll_after_edge > 0.0,
        "target past bottom edge revealed into view"
    );

    // Bundle DND has no continuous drag-scrolling timer: holding still past the edge does not keep scrolling.
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    paint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().scroll_row()),
        scroll_after_edge,
        "no timer autoscroll while held past edge"
    );
    assert!(indicator_rect(&view, cx).is_some());
    up!(cx, pos(&view, cx, 5, 2), Modifiers::default());
}

// ---- Group 4 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g4_drop_on_line_number_margin_lands_on_that_line(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»\nline1\nline2\nline3", EditorOptions::default());
    // Line numbers column (glyph margin is 0..18, numbers 18..40, lane 40..66).
    let target_offset = 9; // start of "line2" in "ab\nline1\nline2\nline3" (3 + 6 = 9)
    let expected = expected_drop("ab\nline1\nline2\nline3", 0..2, target_offset, false);
    down!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    let mpos = gutter_pos(&view, cx, 2, 25.0);
    move_left!(cx, mpos, Modifiers::default());
    up!(cx, mpos, Modifiers::default());
    assert_eq!(text(&view, cx), expected);
    assert_eq!(text(&view, cx), "\nline1\nabline2\nline3");

    // Pressing on the margin itself never starts a text drag.
    let before = text(&view, cx);
    let m1 = gutter_pos(&view, cx, 1, 25.0);
    down!(cx, m1, Modifiers::default());
    move_left!(cx, pos(&view, cx, 3, 2), Modifiers::default());
    up!(cx, pos(&view, cx, 3, 2), Modifiers::default());
    assert_eq!(text(&view, cx), before);
}

#[gpui::test]
fn dnd_g4_drop_outside_editor_does_nothing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef\nline1\nline2", EditorOptions::default());
    let press = pos(&view, cx, 0, 1);
    let target = pos(&view, cx, 1, 2);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    // Outside this editor's bounds (below its 220px box, still inside the window).
    let outside = view.read_with(cx, |v, _| {
        let b = v.last_bounds().unwrap();
        point(b.origin.x + px(100.), b.bottom() + px(40.))
    });
    move_left!(cx, outside, Modifiers::default());
    up!(cx, outside, Modifiers::default());
    assert_eq!(text(&view, cx), "abcd ef\nline1\nline2");
    assert_eq!(marked_text(&view, cx), "«ab|»cd ef\nline1\nline2");
    assert!(indicator_rect(&view, cx).is_none());
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_style_at(target)),
        gpui::CursorStyle::IBeam
    );
}

#[gpui::test]
fn dnd_g4_drop_over_another_editor_never_moves_text_between_editors(cx: &mut TestAppContext) {
    // Two different documents.
    let (v1, v2, cx) = open_pair(cx, editor("«ab|»cd ef"), Editor::from_text("second"));
    let p1 = pos(&v1, cx, 0, 1);
    let p2 = pos(&v2, cx, 0, 3);
    down!(cx, p1, Modifiers::default());
    move_left!(cx, p2, Modifiers::default());
    up!(cx, p2, Modifiers::default());
    assert_eq!(text(&v1, cx), "abcd ef");
    assert_eq!(text(&v2, cx), "second");

    // Two views sharing one document: a drop over the other view is not a drop in this editor.
    let shared = SharedBuffer::new(Buffer::new("abcd ef\nline2"));
    let mut e1 = Editor::from_shared(shared.clone(), None, EditorOptions::default());
    e1.set_selections(Selections::single(SelRange::new(0, 2)));
    let e2 = Editor::from_shared(shared, None, EditorOptions::default());
    let (v1, v2, cx) = open_pair(cx, e1, e2);
    let p1 = pos(&v1, cx, 0, 1);
    let p2 = pos(&v2, cx, 0, 3);
    down!(cx, p1, Modifiers::default());
    move_left!(cx, p2, Modifiers::default());
    up!(cx, p2, Modifiers::default());
    v2.update(cx, |v, cx| v.catch_up(cx));
    assert_eq!(text(&v1, cx), "abcd ef\nline2");
    assert_eq!(text(&v2, cx), "abcd ef\nline2");
}

// ---- Group 5 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g5_blur_cancels_drag_cleanly(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef\nline1", EditorOptions::default());
    let press = pos(&view, cx, 0, 1);
    let target = pos(&view, cx, 1, 2);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());

    cx.deactivate_window();
    paint(cx);
    assert!(
        indicator_rect(&view, cx).is_none(),
        "blur removes drop indicator"
    );
    assert_eq!(
        view.read_with(cx, |v, _| v.cursor_style_at(target)),
        gpui::CursorStyle::IBeam
    );
    cx.update(|window, _| window.activate_window());
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), "abcd ef\nline1");
    assert_eq!(marked_text(&view, cx), "«ab|»cd ef\nline1");
}

#[gpui::test]
fn dnd_g5_escape_and_non_modifier_keys_cancel_modifiers_do_not(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef\nline1", EditorOptions::default());
    let press = pos(&view, cx, 0, 1);
    let target = pos(&view, cx, 1, 2);

    // Escape cancels the drag; a later button release does not drop text.
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    // A modifier key does not cancel.
    cx.simulate_modifiers_change(Modifiers::shift());
    assert!(indicator_rect(&view, cx).is_some());
    cx.simulate_modifiers_change(Modifiers::default());
    cx.simulate_keystrokes("escape");
    assert!(indicator_rect(&view, cx).is_none(), "Escape cancels drag");
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), "abcd ef\nline1");

    // A non-modifier key also cancels (`K5t` keydown monitor); the key's own action proceeds.
    set_selection_and_paint(&view, cx, 0, 2);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    cx.simulate_event(KeyDownEvent {
        keystroke: gpui::Keystroke::parse("x").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    paint(cx);
    assert!(
        indicator_rect(&view, cx).is_none(),
        "non-modifier keydown cancels drag"
    );
    let after_key = text(&view, cx);
    up!(cx, target, Modifiers::default());
    assert_eq!(
        text(&view, cx),
        after_key,
        "release after cancel does not move text"
    );
}

#[gpui::test]
fn dnd_g5_release_outside_window_ends_drag_cleanly(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, "«ab|»cd ef\nline1", EditorOptions::default());
    let press = pos(&view, cx, 0, 1);
    let target = pos(&view, cx, 1, 2);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());

    // Release outside the window bounds (window is 700x500): window listeners still end the gesture.
    let far = point(px(1200.), px(900.));
    up!(cx, far, Modifiers::default());
    // Also simulate a subsequent move with no button pressed (buttons changed outside the window).
    cx.simulate_mouse_move(target, None, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_none());
    assert_eq!(text(&view, cx), "abcd ef\nline1");

    // A fresh click works normally afterwards.
    down!(cx, pos(&view, cx, 1, 1), Modifiers::default());
    up!(cx, pos(&view, cx, 1, 1), Modifiers::default());
    assert_eq!(text(&view, cx), "abcd ef\nline1");
    assert!(view.read_with(cx, |v, _| v.editor().selections().primary().is_empty()));
}

#[gpui::test]
fn dnd_g5_document_edit_mid_drag_never_moves_wrong_text(cx: &mut TestAppContext) {
    // Local edit through update_editor (e.g. typing/command while drag held).
    let (view, cx) = open(cx, "«ab|»cd ef\nline1", EditorOptions::default());
    let press = pos(&view, cx, 0, 1);
    let target = pos(&view, cx, 1, 3);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.input_text(Some(0..0), "PREFIX-").unwrap();
        });
    });
    paint(cx);
    assert!(indicator_rect(&view, cx).is_none(), "edit cancels drag");
    let after_edit = text(&view, cx);
    up!(cx, target, Modifiers::default());
    assert_eq!(
        text(&view, cx),
        after_edit,
        "release must not move wrong text"
    );

    // Remote edit from a second view of the same buffer, followed by catch_up (shell's sync).
    let shared = SharedBuffer::new(Buffer::new("abcd ef\nline1"));
    let mut e1 = Editor::from_shared(shared.clone(), None, EditorOptions::default());
    e1.set_selections(Selections::single(SelRange::new(0, 2)));
    let e2 = Editor::from_shared(shared, None, EditorOptions::default());
    let (v1, v2, cx) = open_pair(cx, e1, e2);
    let p1 = pos(&v1, cx, 0, 1);
    let target = pos(&v1, cx, 1, 3);
    down!(cx, p1, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&v1, cx).is_some());
    v2.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.input_text(Some(0..0), "REMOTE-").unwrap();
        });
    });
    v1.update(cx, |v, cx| v.catch_up(cx));
    paint(cx);
    assert!(
        indicator_rect(&v1, cx).is_none(),
        "remote edit cancels drag"
    );
    let after_remote = text(&v1, cx);
    up!(cx, target, Modifiers::default());
    assert_eq!(
        text(&v1, cx),
        after_remote,
        "release after remote edit moves nothing"
    );
    assert!(after_remote.starts_with("REMOTE-abcd ef"));

    // Replacing/closing the model mid-drag cancels cleanly.
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    down!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    move_left!(cx, pos(&view, cx, 0, 4), Modifiers::default());
    view.update(cx, |v, cx| v.set_editor(Editor::from_text("fresh"), cx));
    paint(cx);
    assert!(indicator_rect(&view, cx).is_none());
    move_left!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    up!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    assert_eq!(text(&view, cx), "fresh");

    // Window closed mid-drag does not panic.
    let (view, cx) = open(cx, "«ab|»cd ef", EditorOptions::default());
    down!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    move_left!(cx, pos(&view, cx, 0, 4), Modifiers::default());
    cx.update(|window, _| window.remove_window());
}

#[gpui::test]
fn dnd_g5_escape_cancels_even_if_keybinding_stops_propagation(cx: &mut TestAppContext) {
    // Like the shell's keymap interceptor: a binding claims Escape and stops propagation.
    cx.update(|app| {
        app.intercept_keystrokes(|ev, _, cx| {
            if ev.keystroke.key == "escape" {
                cx.stop_propagation();
            }
        })
        .detach();
    });
    let (view, cx) = open(cx, "«ab|»cd ef\nline1", EditorOptions::default());
    let press = pos(&view, cx, 0, 1);
    let target = pos(&view, cx, 1, 2);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    cx.simulate_keystrokes("escape");
    assert!(
        indicator_rect(&view, cx).is_none(),
        "Escape cancels drag before keymap"
    );
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), "abcd ef\nline1");
}

// ---- Group 6 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g6_drag_and_drop_off_selects_by_mouse(cx: &mut TestAppContext) {
    let opts = EditorOptions {
        drag_and_drop: false,
        ..EditorOptions::default()
    };
    let (view, cx) = open(cx, "«ab|»cd ef", opts.clone());
    down!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    move_left!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    up!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    let mut ref_ed = editor("«ab|»cd ef");
    ref_ed.mouse_down(1, nv_editor::ClickKind::Single, false, false);
    ref_ed.mouse_drag(5);
    ref_ed.mouse_up();
    assert_eq!(text(&view, cx), "abcd ef");
    assert_eq!(marked_text(&view, cx), marked(&ref_ed));
    assert_ne!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        0..2
    );
}

#[gpui::test]
fn dnd_g6_column_selection_on_selects_by_mouse(cx: &mut TestAppContext) {
    let opts = EditorOptions {
        column_selection: true,
        ..EditorOptions::default()
    };
    let (view, cx) = open(cx, "«ab|»cd ef", opts.clone());
    down!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    move_left!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    up!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    let mut ref_ed = editor_with("«ab|»cd ef", None, opts);
    ref_ed.mouse_down(1, nv_editor::ClickKind::Single, false, false);
    ref_ed.mouse_drag(5);
    ref_ed.mouse_up();
    assert_eq!(text(&view, cx), "abcd ef");
    assert_eq!(marked_text(&view, cx), marked(&ref_ed));
}

#[gpui::test]
fn dnd_g6_read_only_selects_by_mouse(cx: &mut TestAppContext) {
    let opts = EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    };
    let (view, cx) = open(cx, "«ab|»cd ef", opts.clone());
    down!(cx, pos(&view, cx, 0, 1), Modifiers::default());
    move_left!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    up!(cx, pos(&view, cx, 0, 5), Modifiers::default());
    let mut ref_ed = editor_with("«ab|»cd ef", None, opts);
    ref_ed.mouse_down(1, nv_editor::ClickKind::Single, false, false);
    ref_ed.mouse_drag(5);
    ref_ed.mouse_up();
    assert_eq!(text(&view, cx), "abcd ef");
    assert_eq!(marked_text(&view, cx), marked(&ref_ed));
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        1..5
    );
}

// ---- Group 7 -------------------------------------------------------------------------------

#[gpui::test]
fn dnd_g7_two_views_of_one_document_and_one_undo(cx: &mut TestAppContext) {
    let shared = SharedBuffer::new(Buffer::new("abcd efgh\nijkl mnop"));
    let mut e1 = Editor::from_shared(shared.clone(), None, EditorOptions::default());
    e1.set_selections(Selections::single(SelRange::new(5, 9))); // "efgh"
    let e2 = Editor::from_shared(shared, None, EditorOptions::default());
    let (v1, v2, cx) = open_pair(cx, e1, e2);
    let target_off = 12; // line 1 col 2
    let expected = expected_drop("abcd efgh\nijkl mnop", 5..9, target_off, false);
    down!(cx, pos(&v1, cx, 0, 6), Modifiers::default());
    move_left!(cx, pos(&v1, cx, 1, 2), Modifiers::default());
    up!(cx, pos(&v1, cx, 1, 2), Modifiers::default());
    v2.update(cx, |v, cx| v.catch_up(cx));
    assert_eq!(text(&v1, cx), expected);
    assert_eq!(text(&v2, cx), expected);

    // One undo restores the text for both views.
    v1.update(cx, |v, cx| v.run_command("undo", &Args::none(), cx));
    v2.update(cx, |v, cx| v.catch_up(cx));
    assert_eq!(text(&v1, cx), "abcd efgh\nijkl mnop");
    assert_eq!(text(&v2, cx), "abcd efgh\nijkl mnop");
}

#[gpui::test]
fn dnd_g7_wrapped_lines_drag(cx: &mut TestAppContext) {
    let src = "abcdefghij klmnopqrst uvwxyz\nsecond line";
    let style = EditorStyle {
        minimap: None,
        word_wrap: nv_settings::WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..style_dark()
    };
    let (view, cx) = open_with(
        cx,
        move || editor_with(&format!("|{src}"), None, EditorOptions::default()),
        style,
    );
    let (sel_start, sel_end) = (src.find("klm").unwrap(), src.find("klm").unwrap() + 3);
    set_selection_and_paint(&view, cx, sel_start, sel_end);
    assert!(
        view.read_with(cx, |v, _| v.editor().display_row_count()) >= 4,
        "line wrapped"
    );

    let press = pos_at_offset(&view, cx, sel_start + 1);
    let target_off = src.len();
    let target = pos_at_offset(&view, cx, target_off);
    let expected = expected_drop(src, sel_start..sel_end, target_off, false);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), expected);
    view.update(cx, |v, cx| v.run_command("undo", &Args::none(), cx));
    assert_eq!(text(&view, cx), src);
}

#[gpui::test]
fn dnd_g7_folded_regions_drop_after_fold(cx: &mut TestAppContext) {
    let tree = "a\n    b\n        c\n        d\n    e\nh\ni";
    let mut ed = editor_with(&format!("|{tree}"), None, EditorOptions::default());
    ed.refresh_folding();
    ed.fold_toggle(&[1]);
    assert_eq!(ed.folded_ranges().len(), 1, "region folded");
    let collapsed_text = ed.text();
    // Select "i" on the last line (find byte range).
    let i_off = tree.rfind("\ni").unwrap() + 1;
    ed.set_selections(Selections::single(SelRange::new(i_off, i_off + 1)));
    let (view, cx) = open_with(cx, move || ed, style_dark());
    // Target: start of line "h" (visible line after the fold).
    let h_off = tree.find("\nh").unwrap() + 1;
    let target_off = h_off;
    let mut ref_ed = editor_with(&format!("|{tree}"), None, EditorOptions::default());
    ref_ed.set_selections(Selections::single(SelRange::new(i_off, i_off + 1)));
    assert!(ref_ed.drop_text(i_off..i_off + 1, target_off, false));

    let press = pos_at_offset(&view, cx, i_off);
    let target = pos_at_offset(&view, cx, target_off);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    assert!(indicator_rect(&view, cx).is_some());
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), ref_ed.text());
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().folded_ranges().len()),
        1,
        "fold region preserved"
    );
    view.update(cx, |v, cx| v.run_command("undo", &Args::none(), cx));
    assert_eq!(text(&view, cx), collapsed_text);
}

#[gpui::test]
fn dnd_g7_multibyte_text_drag(cx: &mut TestAppContext) {
    let src = "αβ 🦀水 cd";
    let s = src.find("🦀").unwrap();
    let e = s + "🦀".len() + "水".len();
    let marked_src = format!("{}«{}»{}", &src[..s], &src[s..e], &src[e..]);
    let (view, cx) = open(cx, &marked_src, EditorOptions::default());
    // Target: after " cd" (end of string).
    let target_off = src.len();
    let expected = expected_drop(src, s..e, target_off, false);
    let press = pos_at_offset(&view, cx, s + "🦀".len());
    let target = pos_at_offset(&view, cx, target_off);
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), expected);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().selections().primary().range()),
        (target_off - (e - s))..target_off
    );
    view.update(cx, |v, cx| v.run_command("undo", &Args::none(), cx));
    assert_eq!(text(&view, cx), src);
}

#[gpui::test]
fn dnd_g7_crlf_drag_preserves_line_endings_and_one_undo(cx: &mut TestAppContext) {
    let src = "ab\r\ncd\r\nef\r\ngh";
    // Select "cd\r\n" (bytes 4..8) including its CRLF.
    let (s, e) = (4usize, 8usize);
    let marked_src = "ab\r\n«cd|»\r\nef\r\ngh";
    let (view, cx) = open(cx, marked_src, EditorOptions::default());
    set_selection_and_paint(&view, cx, s, e);
    let target_off = src.len(); // end of "gh"
    let expected = expected_drop(src, s..e, target_off, false);
    let press = pos(&view, cx, 1, 1); // inside "cd" on display row 1
    let target = pos(&view, cx, 3, 2); // end of "gh" on display row 3
    down!(cx, press, Modifiers::default());
    move_left!(cx, target, Modifiers::default());
    up!(cx, target, Modifiers::default());
    assert_eq!(text(&view, cx), expected);
    assert!(!text(&view, cx).contains("\r\r"));
    view.update(cx, |v, cx| v.run_command("undo", &Args::none(), cx));
    assert_eq!(text(&view, cx), src);
}

#[gpui::test]
fn c09_drop_while_sticky_focused_leaves_text_selection_and_version(cx: &mut TestAppContext) {
    use nv_settings::StickyModel;
    let src = format!(
        "fn outer() {{\n    filler one\n    filler two\n    «ab|»cd ef\n{}}}\n",
        "    more words here\n".repeat(40)
    );
    let mut style = style_dark();
    style.display.sticky_scroll.default_model = StickyModel::Indentation;
    let (view, cx) = open_with(
        cx,
        move || editor_with(&src, None, EditorOptions::default()),
        style,
    );
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.refresh_folding();
            ed.set_scroll_row(2.0);
        })
    });
    paint(cx);

    let before_text = text(&view, cx);
    let before_version = view.read_with(cx, |v, _| v.editor().version());
    let before_marked = marked_text(&view, cx);

    let p_press = pos(&view, cx, 3, 4);
    let p_target = pos(&view, cx, 3, 8);
    down!(cx, p_press, Modifiers::default());
    move_left!(cx, p_target, Modifiers::default());

    // Sticky scroll takes the focus mid-gesture (e.g. Focus Sticky Scroll command).
    view.update(cx, |v, cx| {
        v.run_command("editor.action.focusStickyScroll", &Args::none(), cx)
    });
    assert!(view.read_with(cx, |v, _| v.sticky_focused().is_some()));
    up!(cx, p_target, Modifiers::default());

    assert_eq!(text(&view, cx), before_text, "drop changed nothing");
    assert_eq!(marked_text(&view, cx), before_marked, "selection unchanged");
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().version()),
        before_version
    );
}
