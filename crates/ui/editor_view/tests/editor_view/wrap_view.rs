//! Soft wrap in the view: the wrapping column, wrapped rows, numbers by line, the cursor and
//! selection on wrapped rows, the wrap indicator and Alt+Z. Plan tests use 20px rows and 8px
//! chars; window tests use the test platform's 18px rows and 7.2px chars.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, point, px, size,
};
use nv_command::Args;
use nv_display::{DisplayPoint, WordBreak, WrapIndent, WrapSpec};
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor_with, marked},
};
use nv_editor_view::minimap::MinimapOptions;
use nv_editor_view::{
    EditorStyle, EditorView,
    plan::{
        Metrics, MonoMeasure, ROUNDED_PIECE_WIDTH, RectKind, RenderPlan, ViewState, build_plan,
        is_viewport_wrapping, visible_rows,
    },
};
use nv_keymap::{ContextKeys, Value};
use nv_settings::WordWrap;
use nv_text::{Affinity, SelRange, Selections};
use nv_theme::Theme;

const W_METRICS: Metrics = Metrics {
    line_height: 20.0,
    digit_width: 8.0,
    width: 800.0,
    height: 400.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};
const W: &str = "aaaa bbbb cccc\nxy";
const INDENTED: &str = "    abcdefghij kl";

fn spec(column: u32, indent: WrapIndent) -> WrapSpec {
    WrapSpec {
        column,
        indent,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }
}

fn wrapped(text: &str, column: u32, indent: WrapIndent) -> Editor {
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.set_wrap(Some(spec(column, indent)));
    ed
}

fn state() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        ..ViewState::default()
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &W_METRICS, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &W_METRICS, &MonoMeasure(8.0), state)
}

fn cursor_at(ed: &mut Editor, offset: usize, affinity: Affinity) {
    ed.set_selections(Selections::single(SelRange::cursor(offset)));
    ed.set_primary_affinity(affinity);
}

fn of_kind(plan: &RenderPlan, kind: RectKind) -> Vec<(f32, f32, f32, f32)> {
    plan.rects
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| (r.x, r.y, r.w, r.h))
        .collect()
}

/// A selection's pieces on the row at `y`, joining pieces left out.
fn selection_on(plan: &RenderPlan, y: f32) -> Vec<(f32, f32)> {
    plan.rects
        .iter()
        .filter(|r| r.kind == RectKind::Selection && r.y == y && r.w != ROUNDED_PIECE_WIDTH)
        .map(|r| (r.x, r.w))
        .collect()
}

#[test]
fn the_wrapping_column_is_what_fits_beside_the_scrollbar() {
    let m = W_METRICS;
    assert_eq!(m.wrapping_column(10, WordWrap::On, 80, false), Some(89));
    assert_eq!(m.wrapping_column(10, WordWrap::On, 80, true), Some(88));
    assert_eq!(m.wrapping_column(10, WordWrap::Off, 80, false), None);
    assert_eq!(
        m.wrapping_column(10, WordWrap::WordWrapColumn, 120, false),
        Some(120)
    );
    assert_eq!(
        m.wrapping_column(10, WordWrap::WordWrapColumn, 80, false),
        Some(80)
    );
    assert_eq!(
        m.wrapping_column(10, WordWrap::Bounded, 120, false),
        Some(89)
    );
    assert_eq!(
        m.wrapping_column(10, WordWrap::Bounded, 60, false),
        Some(60)
    );
    let minimap = Metrics {
        minimap_width: 60.0,
        ..m
    };
    assert_eq!(
        minimap.wrapping_column(10, WordWrap::On, 80, false),
        Some(81)
    );
    let narrow = Metrics { width: 10.0, ..m };
    assert_eq!(narrow.wrapping_column(10, WordWrap::On, 80, false), Some(1));
    assert!(is_viewport_wrapping(WordWrap::On));
    assert!(is_viewport_wrapping(WordWrap::Bounded));
    assert!(!is_viewport_wrapping(WordWrap::WordWrapColumn));
    assert!(!is_viewport_wrapping(WordWrap::Off));
}

#[test]
fn only_the_first_row_of_a_wrapped_line_has_a_number() {
    let mut ed = wrapped(W, 10, WrapIndent::None);
    let plan = plan(&mut ed, &state());
    let numbers: Vec<_> = plan.rows.iter().map(|r| r.number).collect();
    assert_eq!(numbers, [Some(1), None, Some(2)]);
}

#[test]
fn gutter_digits_follow_the_line_count_not_the_row_count() {
    // Three lines in 1200 rows.
    let long = "a".repeat(4000);
    let mut ed = wrapped(&format!("{long}\n{long}\n{long}"), 10, WrapIndent::None);
    assert_eq!(ed.display_row_count(), 1200);
    let p = plan(&mut ed, &state());
    assert_eq!(p.number_right, W_METRICS.number_right(3));
    assert_eq!(p.number_right, 44.0);
    // A thousand lines folded to a few rows.
    let body: String = (1..1000).map(|_| "\n  x").collect();
    let mut ed = editor_with(&format!("|a{body}"), None, EditorOptions::default());
    ed.refresh_folding();
    ed.run("editor.foldAll", &Args::none()).unwrap();
    assert!(ed.display_row_count() < 10);
    let p = plan(&mut ed, &state());
    assert_eq!(p.number_right, W_METRICS.number_right(1000));
    assert_eq!(p.number_right, 52.0);
}

#[test]
fn a_continuation_row_text_starts_with_the_wrap_indent() {
    let mut ed = wrapped(INDENTED, 10, WrapIndent::Same);
    cursor_at(&mut ed, 10, Affinity::After);
    let p = plan(&mut ed, &state());
    assert_eq!(&*p.rows[1].text, "    ghij ");
    let cursor = of_kind(&p, RectKind::Cursor);
    assert_eq!(cursor.len(), 1);
    assert_eq!((cursor[0].0, cursor[0].1), (70.0 + 4.0 * 8.0 - 1.0, 20.0));
}

#[test]
fn the_cursor_on_a_row_end_is_drawn_at_the_end_of_that_row() {
    let mut ed = wrapped(W, 10, WrapIndent::None);
    cursor_at(&mut ed, 10, Affinity::Before);
    let c = of_kind(&plan(&mut ed, &state()), RectKind::Cursor);
    assert_eq!((c[0].0, c[0].1), (70.0 + 80.0 - 1.0, 0.0));
    cursor_at(&mut ed, 10, Affinity::After);
    let c = of_kind(&plan(&mut ed, &state()), RectKind::Cursor);
    assert_eq!((c[0].0, c[0].1), (70.0, 20.0));
}

#[test]
fn the_current_line_highlight_covers_only_the_cursors_row_of_a_wrapped_line() {
    let mut ed = wrapped(W, 10, WrapIndent::None);
    cursor_at(&mut ed, 12, Affinity::After);
    let rows: Vec<f32> = of_kind(&plan(&mut ed, &state()), RectKind::CurrentLine)
        .iter()
        .map(|r| r.1)
        .collect();
    assert_eq!(rows, [20.0]);
    cursor_at(&mut ed, 10, Affinity::Before);
    let rows: Vec<f32> = of_kind(&plan(&mut ed, &state()), RectKind::CurrentLine)
        .iter()
        .map(|r| r.1)
        .collect();
    assert_eq!(rows, [0.0]);
}

#[test]
fn a_selection_across_a_wrap_draws_a_piece_on_each_row_and_nothing_at_the_break() {
    let select = |ed: &mut Editor, a: usize, b: usize| {
        ed.set_selections(Selections::single(SelRange::new(a, b)));
        plan(ed, &state())
    };
    let mut ed = wrapped(W, 10, WrapIndent::None);
    let p = select(&mut ed, 2, 12);
    assert_eq!(selection_on(&p, 0.0), [(86.0, 64.0)]);
    assert_eq!(selection_on(&p, 20.0), [(70.0, 16.0)]);
    let p = select(&mut ed, 10, 12);
    assert!(selection_on(&p, 0.0).is_empty());
    assert_eq!(selection_on(&p, 20.0), [(70.0, 16.0)]);
    let p = select(&mut ed, 2, 10);
    assert_eq!(selection_on(&p, 0.0), [(86.0, 64.0)]);
    assert!(selection_on(&p, 20.0).is_empty());
    // Through the line break: a half-char sliver on the last row only.
    let p = select(&mut ed, 2, 15);
    assert_eq!(selection_on(&p, 0.0), [(86.0, 64.0)]);
    assert_eq!(selection_on(&p, 20.0), [(70.0, 32.0 + 8.0)]);
}

#[test]
fn the_active_line_number_belongs_to_the_first_row_of_the_cursors_line() {
    let mut ed = wrapped(W, 10, WrapIndent::None);
    cursor_at(&mut ed, 12, Affinity::After);
    let p = plan(&mut ed, &state());
    let active: Vec<bool> = p.rows.iter().map(|r| r.active).collect();
    assert_eq!(active, [true, false, false]);
}

#[test]
fn the_wrap_indicator_is_drawn_at_the_wrapping_column_of_rows_that_continue() {
    let mut ed = wrapped(W, 10, WrapIndent::None);
    let mut s = state();
    s.wrap_indicator = true;
    let p = plan(&mut ed, &s);
    let x: Vec<Option<f32>> = p.rows.iter().map(|r| r.indicator_x).collect();
    assert_eq!(x, [Some(70.0 + 80.0), None, None]);
    let p = plan(&mut ed, &state());
    assert!(p.rows.iter().all(|r| r.indicator_x.is_none()));
}

/// The bundle feeds the wrapped `viewLineCount` into `_computeMinimapLayout`, but only the
/// `fill` and `fit` sizes read it (guarded by `stableFitRemainingWidth` when the viewport
/// wraps); the proportional size, the only one here, takes its width from the room left of
/// the gutter and `maxColumn`. So wrapping, which changes the row count after the minimap's
/// width has fed the wrapping column, cannot feed back.
#[test]
fn the_minimap_width_does_not_depend_on_the_row_count() {
    use nv_editor_view::plan::MinimapLayout;
    let widths: Vec<f32> = [1u32, 10, 1000, 100_000]
        .iter()
        .map(|&rows| {
            MinimapLayout::new(&W_METRICS, 70.0, rows, 0.0, &MinimapOptions::default()).width
        })
        .collect();
    assert!(
        widths.iter().all(|&w| w == widths[0] && w > 0.0),
        "{widths:?}"
    );
    // A wrapping column computed from it is therefore a fixed point.
    let m = Metrics {
        minimap_width: widths[0],
        ..W_METRICS
    };
    let column = m.wrapping_column(3, WordWrap::On, 80, false);
    let again = Metrics {
        minimap_width: MinimapLayout::new(&W_METRICS, 70.0, 77, 0.0, &MinimapOptions::default())
            .width,
        ..W_METRICS
    }
    .wrapping_column(3, WordWrap::On, 80, false);
    assert_eq!(column, again);
}

// ---- in a window ---------------------------------------------------------------------

const TEXT_X: f32 = 66.0;
const CHAR: f32 = 7.2;
const ROW: f32 = 18.0;

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    word_wrap: WordWrap,
    column: u32,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            minimap: None,
            word_wrap,
            word_wrap_column: column,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        EditorView::new(
            editor_with(&format!("|{text}"), None, EditorOptions::default()),
            style,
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

fn repaint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn rows(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> u32 {
    view.read_with(cx, |v, _| v.editor().display_row_count())
}

fn long_line() -> String {
    "word ".repeat(60)
}

fn toggle(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    view.update(cx, |v, cx| {
        assert!(v.run_command("editor.action.toggleWordWrap", &Args::none(), cx));
    });
    repaint(cx);
}

#[gpui::test]
fn alt_z_wraps_an_unwrapped_editor_and_back(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_line(), WordWrap::Off, 80);
    repaint(cx);
    assert_eq!(rows(&view, cx), 1);
    toggle(&view, cx);
    assert!(rows(&view, cx) > 1);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().word_wrap_override()),
        Some(true)
    );
    toggle(&view, cx);
    assert_eq!(rows(&view, cx), 1);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().word_wrap_override()),
        None
    );
}

#[gpui::test]
fn alt_z_unwraps_a_wrapping_editor(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_line(), WordWrap::On, 80);
    repaint(cx);
    assert!(rows(&view, cx) > 1);
    toggle(&view, cx);
    assert_eq!(rows(&view, cx), 1);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().word_wrap_override()),
        Some(false)
    );
}

#[gpui::test]
fn the_per_document_override_is_not_a_setting(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_line(), WordWrap::Off, 80);
    repaint(cx);
    toggle(&view, cx);
    let style = view.read_with(cx, |v, _| v.style().clone());
    assert_eq!(style.word_wrap, WordWrap::Off);
    // A new style (a settings change) does not lose it.
    view.update(cx, |v, cx| {
        let mut style = v.style().clone();
        style.word_wrap_column = 100;
        v.set_style(style, cx);
    });
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().word_wrap_override()),
        Some(true)
    );
    assert!(rows(&view, cx) > 1);
    // Nor does a replacement editor.
    view.update(cx, |v, cx| {
        let next = editor_with(&format!("|{}", long_line()), None, EditorOptions::default());
        v.replace_editor_keeping_view(next, |o| o, cx);
    });
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().word_wrap_override()),
        Some(true)
    );
    assert!(rows(&view, cx) > 1);
}

#[gpui::test]
fn a_resize_that_keeps_the_column_does_not_rewrap(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_line(), WordWrap::On, 80);
    cx.simulate_resize(size(px(1000.0), px(600.0)));
    repaint(cx);
    let wrapped = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.editor().display_map().lines_wrapped())
    };
    let n = wrapped(&view, cx);
    let column = view.read_with(cx, |v, _| v.editor().wrap_spec().unwrap().column);
    // A few pixels more stay inside the same character column.
    cx.simulate_resize(size(px(1003.0), px(600.0)));
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().wrap_spec().unwrap().column),
        column
    );
    assert_eq!(wrapped(&view, cx), n);
    cx.simulate_resize(size(px(800.0), px(600.0)));
    repaint(cx);
    assert!(view.read_with(cx, |v, _| v.editor().wrap_spec().unwrap().column) < column);
    assert_eq!(wrapped(&view, cx), n + 1, "one line, once");
}

/// A point in the text of display row `row`, `x` pixels from the text's left edge.
fn at(row: u32, x: f32) -> Point<Pixels> {
    point(px(TEXT_X + x), px(row as f32 * ROW + 5.0))
}

fn click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 1,
    });
}

#[gpui::test]
fn a_click_at_the_end_of_a_wrapped_row_puts_the_cursor_on_that_row(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, W, WordWrap::WordWrapColumn, 10);
    repaint(cx);
    assert_eq!(rows(&view, cx), 3);
    let state = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            (
                v.editor().selections().primary().head,
                v.editor().cursor_display_point(),
            )
        })
    };
    click(cx, at(0, 12.0 * CHAR));
    assert_eq!(state(&view, cx), (10, DisplayPoint::new(0, 10)));
    click(cx, at(1, 2.0));
    assert_eq!(state(&view, cx), (10, DisplayPoint::new(1, 0)));
}

#[gpui::test]
fn dragging_across_wrapped_rows_selects_through_the_wrap(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, W, WordWrap::WordWrapColumn, 10);
    repaint(cx);
    cx.simulate_mouse_down(at(0, 1.0), MouseButton::Left, Modifiers::default());
    let to = at(2, CHAR + 3.0);
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    assert_eq!(
        view.read_with(cx, |v, _| marked(v.editor())),
        "«aaaa bbbb cccc\nx|»y"
    );
    let r = view.read_with(cx, |v, _| v.editor().selections().primary().range());
    assert_eq!(r, 0..16);
}

#[gpui::test]
fn write_context_sets_the_word_wrap_keys(cx: &mut TestAppContext) {
    let keys = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        let mut ctx = ContextKeys::new();
        view.read_with(cx, |v, _| v.write_context(&mut ctx));
        let get = |k: &str| ctx.get(k).cloned();
        (
            get("editorWordWrap"),
            get("canToggleWordWrap"),
            get("isWordWrapMinified"),
            get("isDominatedByLongLines"),
        )
    };
    let (view, cx) = open(cx, &long_line(), WordWrap::On, 80);
    repaint(cx);
    let t = Some(Value::Bool(true));
    let f = Some(Value::Bool(false));
    assert_eq!(
        keys(&view, cx),
        (t.clone(), t.clone(), f.clone(), f.clone())
    );
    toggle(&view, cx);
    assert_eq!(keys(&view, cx), (f.clone(), t, f.clone(), f));
}

#[gpui::test]
fn wrapping_has_no_horizontal_scroll_but_a_wrap_column_can(cx: &mut TestAppContext) {
    let line = "x".repeat(400);
    for (mode, scrolls) in [
        (WordWrap::On, false),
        (WordWrap::Bounded, false),
        (WordWrap::WordWrapColumn, true),
        (WordWrap::Off, true),
    ] {
        let (view, cx) = open(cx, &line, mode, 300);
        repaint(cx);
        let max = view.read_with(cx, |v, _| v.max_scroll_x());
        assert_eq!(max > 0.0, scrolls, "{mode:?}: {max}");
    }
}

#[gpui::test]
fn the_style_carries_indent_size_and_scroll_beyond_last_line_to_the_editor(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, "a\nb", WordWrap::Off, 80);
    let read = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            (
                v.editor().options.indent_size,
                v.editor().options.scroll_beyond_last_line,
            )
        })
    };
    assert_eq!(read(&view, cx), (None, true));
    view.update(cx, |v, cx| {
        let mut style = v.style().clone();
        style.display.indent_size = nv_settings::IndentSize::Columns(2);
        style.display.scroll_beyond_last_line = false;
        v.set_style(style, cx);
    });
    assert_eq!(read(&view, cx), (Some(2), false));
    view.update(cx, |v, cx| {
        let mut style = v.style().clone();
        style.display.indent_size = nv_settings::IndentSize::TabSize;
        v.set_style(style, cx);
    });
    assert_eq!(read(&view, cx), (None, false));
}
