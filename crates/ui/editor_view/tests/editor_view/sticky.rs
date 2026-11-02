//! The sticky scroll widget: its plan (heights, numbers, fold marks), and in a window its
//! clicks, focus commands and updates. Plan tests use 20px rows and 8px chars.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, TestAppContext,
    VisualTestContext, point, px, size,
};
use nv_command::Args;
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor_with, type_into},
};
use nv_editor_view::{
    EditorEvent, EditorStyle, EditorView,
    plan::{Metrics, MonoMeasure, RenderPlan, ViewState, build_plan, visible_rows},
    sticky::{StickyPlan, StickyViewState},
};
use nv_keymap::{ContextKeys, Value};
use nv_settings::{LineNumbers, ShowFoldingControls, StickyModel};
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
const STICKY: &str = "|fn main() {\n    let a = 1;\n    if a > 0 {\n        b();\n        c();\n    }\n    d();\n}\n\nfn other() {\n    e();\n    f();\n}";

fn style() -> EditorStyle {
    let mut style = EditorStyle::from_theme(&Theme::dark_2026());
    style.display.sticky_scroll.default_model = StickyModel::Indentation;
    style
}

fn ed() -> Editor {
    let mut ed = editor_with(STICKY, None, EditorOptions::default());
    ed.set_viewport_rows(20);
    ed.refresh_folding();
    ed
}

fn plan(ed: &mut Editor, style: &EditorStyle, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &W_METRICS, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let mut plan = build_plan(ed, &lines, &W_METRICS, &MonoMeasure(8.0), state);
    nv_editor_view::sticky::attach_sticky(&mut plan, ed, style, &W_METRICS, state);
    plan
}

fn sticky_at(ed: &mut Editor, scroll: f32, style: &EditorStyle, state: &ViewState) -> StickyPlan {
    ed.set_scroll_row(scroll);
    std::rc::Rc::unwrap_or_clone(plan(ed, style, state).sticky.expect("a widget"))
}

#[test]
fn the_widget_is_as_tall_as_its_lines_plus_the_last_offset() {
    let (mut ed, style) = (ed(), style());
    let s = sticky_at(&mut ed, 3.5, &style, &ViewState::default());
    assert_eq!(s.height, 30.0);
    let tops: Vec<f32> = s.lines.iter().map(|l| l.top).collect();
    assert_eq!(tops, [0.0, 10.0]);
    let under: Vec<bool> = s.lines.iter().map(|l| l.under).collect();
    assert_eq!(under, [false, true]);
}

#[test]
fn at_scroll_3_the_lines_fill_the_widget() {
    let (mut ed, style) = (ed(), style());
    let s = sticky_at(&mut ed, 3.0, &style, &ViewState::default());
    assert_eq!(s.height, 40.0);
    let tops: Vec<f32> = s.lines.iter().map(|l| l.top).collect();
    assert_eq!(tops, [0.0, 20.0]);
    assert_eq!(s.width, 800.0 - 14.0);
    assert_eq!(s.numbers_width, 70.0);
}

#[test]
fn numbers_follow_the_line_numbers_setting() {
    let (mut ed, mut style) = (ed(), style());
    let numbers = |ed: &mut Editor, style: &EditorStyle| -> Vec<Option<String>> {
        sticky_at(ed, 3.0, style, &ViewState::default())
            .lines
            .into_iter()
            .map(|l| l.number)
            .collect()
    };
    let some = |a: &str, b: &str| vec![Some(a.to_string()), Some(b.to_string())];
    style.display.line_numbers = LineNumbers::On;
    assert_eq!(numbers(&mut ed, &style), some("1", "3"));
    style.display.line_numbers = LineNumbers::Interval;
    assert_eq!(numbers(&mut ed, &style), [None, None]);
    style.display.line_numbers = LineNumbers::Relative;
    assert_eq!(numbers(&mut ed, &style), some("0", "2"));
    style.display.line_numbers = LineNumbers::Off;
    assert_eq!(numbers(&mut ed, &style), [None, None]);
    // Row 9 (line 10) is a multiple of ten.
    style.display.line_numbers = LineNumbers::Interval;
    let s = sticky_at(&mut ed, 9.5, &style, &ViewState::default());
    assert_eq!(s.lines[0].number.as_deref(), Some("10"));
}

#[test]
fn the_text_is_the_first_display_row_of_the_buffer_line() {
    let (mut ed, style) = (ed(), style());
    ed.set_wrap(Some(nv_display::WrapSpec {
        column: 6,
        indent: nv_display::WrapIndent::None,
        word_break: nv_display::WordBreak::Normal,
        tab_size: 4,
    }));
    ed.set_scroll_row(9.0);
    let s = plan(&mut ed, &style, &ViewState::default()).sticky;
    let s = s.expect("a widget");
    assert_eq!(s.lines[0].buffer_row, 0);
    assert!(
        s.lines[0].text.len() <= 6 && !s.lines[0].text.is_empty(),
        "{:?}",
        s.lines[0].text
    );
}

#[test]
fn scroll_with_editor_shifts_the_text_by_the_horizontal_scroll() {
    let (mut ed, mut style) = (ed(), style());
    let state = ViewState {
        scroll_x: 30.0,
        ..ViewState::default()
    };
    style.display.sticky_scroll.scroll_with_editor = true;
    assert_eq!(
        sticky_at(&mut ed, 3.0, &style, &state).text_left,
        70.0 - 30.0
    );
    style.display.sticky_scroll.scroll_with_editor = false;
    let s = sticky_at(&mut ed, 3.0, &style, &state);
    assert_eq!(s.text_left, 70.0);
    assert_eq!(s.numbers_width, 70.0, "the numbers panel never moves");
}

#[test]
fn fold_marks_follow_the_region_start_and_the_controls_setting() {
    let (mut ed, mut style) = (ed(), style());
    style.display.show_folding_controls = ShowFoldingControls::Mouseover;
    let s = sticky_at(&mut ed, 3.0, &style, &ViewState::default());
    assert!(s.lines.iter().all(|l| l.fold.is_some()));
    assert!(s.lines.iter().all(|l| l.fold.is_some_and(|f| !f.visible)));
    let hover = ViewState {
        sticky: StickyViewState {
            hover_numbers: true,
            ..StickyViewState::default()
        },
        ..ViewState::default()
    };
    let s = sticky_at(&mut ed, 3.0, &style, &hover);
    assert!(s.lines.iter().all(|l| l.fold.is_some_and(|f| f.visible)));
    style.display.show_folding_controls = ShowFoldingControls::Always;
    let s = sticky_at(&mut ed, 3.0, &style, &ViewState::default());
    assert!(s.lines.iter().all(|l| l.fold.is_some_and(|f| f.visible)));
    style.display.show_folding_controls = ShowFoldingControls::Never;
    let s = sticky_at(&mut ed, 3.0, &style, &ViewState::default());
    assert!(s.lines.iter().all(|l| l.fold.is_none()));
}

#[test]
fn no_plan_when_disabled_or_when_nothing_sticks() {
    let (mut ed, mut style) = (ed(), style());
    style.display.sticky_scroll.enabled = false;
    ed.set_scroll_row(3.0);
    assert!(
        plan(&mut ed, &style, &ViewState::default())
            .sticky
            .is_none()
    );
    style.display.sticky_scroll.enabled = true;
    ed.set_scroll_row(0.0);
    assert!(
        plan(&mut ed, &style, &ViewState::default())
            .sticky
            .is_none()
    );
}

#[test]
fn the_sticky_height_does_not_change_the_text_rows() {
    let (mut ed, style) = (ed(), style());
    ed.set_scroll_row(3.0);
    let with = plan(&mut ed, &style, &ViewState::default());
    assert!(with.sticky.is_some());
    let rows = visible_rows(ed.scroll_row(), &W_METRICS, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let without = build_plan(
        &ed,
        &lines,
        &W_METRICS,
        &MonoMeasure(8.0),
        &ViewState::default(),
    );
    assert_eq!(with.rows, without.rows);
}

#[test]
fn shift_shows_the_closing_row_of_the_hovered_line() {
    let (mut ed, style) = (ed(), style());
    let state = ViewState {
        sticky: StickyViewState {
            show_end_for: Some(1),
            ..StickyViewState::default()
        },
        ..ViewState::default()
    };
    let s = sticky_at(&mut ed, 3.0, &style, &state);
    assert_eq!(s.lines[1].text, "    }");
    assert_eq!(s.lines[1].number.as_deref(), Some("6"));
    assert_eq!(s.lines[0].text, "fn main() {");
}

#[test]
fn a_stale_model_keeps_the_scopes_of_the_text_before_the_edit() {
    let (mut ed, style) = (ed(), style());
    let _ = sticky_at(&mut ed, 3.0, &style, &ViewState::default());
    let builds = ed.sticky_model_builds();
    // A new first line pushes every scope down one row.
    type_into(&mut ed, "\n");
    let stale = ViewState {
        sticky: StickyViewState {
            stale: true,
            ..StickyViewState::default()
        },
        ..ViewState::default()
    };
    let old = sticky_at(&mut ed, 4.0, &style, &stale);
    assert_eq!(ed.sticky_model_builds(), builds, "no rebuild while stale");
    assert_eq!(old.lines[0].buffer_row, 0);
    let fresh = sticky_at(&mut ed, 4.0, &style, &ViewState::default());
    assert_eq!(ed.sticky_model_builds(), builds + 1);
    assert_eq!(fresh.lines[0].buffer_row, 1);
}

#[test]
fn the_shadow_and_border_are_painted_only_when_there_are_lines() {
    use nv_editor_view::plan::RectKind;
    let (mut ed, mut style) = (ed(), style());
    style.sticky.border = Some(gpui::hsla(0.0, 0.0, 1.0, 1.0));
    let has = |p: &RenderPlan, kind| p.rects.iter().any(|r| r.kind == kind);
    ed.set_scroll_row(3.0);
    let with = plan(&mut ed, &style, &ViewState::default());
    assert!(has(&with, RectKind::StickyShadow));
    assert!(has(&with, RectKind::StickyBorder));
    let shadow = with.rects.iter().find(|r| r.kind == RectKind::StickyShadow);
    assert_eq!(shadow.map(|r| r.h), Some(40.0));
    ed.set_scroll_row(0.0);
    let without = plan(&mut ed, &style, &ViewState::default());
    assert!(!has(&without, RectKind::StickyShadow));
    assert!(!has(&without, RectKind::StickyBorder));
}

// ---- in a window ---------------------------------------------------------------------
// The test platform advances every char by 7.2px and rows are 18px; the gutter is 66px wide.

const TEXT_X: f32 = 66.0;
const ROW: f32 = 18.0;

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut style = EditorStyle {
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
        style.display.sticky_scroll.default_model = StickyModel::Indentation;
        EditorView::new(
            editor_with(&text, None, EditorOptions::default()),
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

fn scroll_to(view: &Entity<EditorView>, cx: &mut VisualTestContext, row: f32) {
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.refresh_folding();
            ed.set_scroll_row(row)
        })
    });
    repaint(cx);
}

fn press(cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers,
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
}

fn at_line(index: usize, x: f32) -> Point<Pixels> {
    point(px(x), px(index as f32 * ROW + 5.0))
}

fn cursor(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |v, _| v.editor().selections().primary().head)
}

fn row_start(view: &Entity<EditorView>, cx: &mut VisualTestContext, row: usize) -> usize {
    view.read_with(cx, |v, _| v.editor().rope().line_to_byte(row))
}

fn key(view: &Entity<EditorView>, cx: &mut VisualTestContext, name: &str) -> Option<Value> {
    let mut ctx = ContextKeys::new();
    view.read_with(cx, |v, _| v.write_context(&mut ctx));
    ctx.get(name).cloned()
}

fn run(view: &Entity<EditorView>, cx: &mut VisualTestContext, id: &str) {
    view.update(cx, |v, cx| v.run_command(id, &Args::none(), cx));
}

fn focused(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    let handle = view.read_with(cx, |v, cx| v.focus_handle(cx));
    cx.update(|window, _| handle.is_focused(window))
}

#[gpui::test]
fn clicking_a_sticky_line_moves_the_cursor_there(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    assert_eq!(view.read_with(cx, |v, _| v.sticky_height()), 2.0 * ROW);
    // Off the editor first, so the click has to bring it back.
    press(cx, at_line(1, TEXT_X + 5.0), Modifiers::default());
    let at = row_start(&view, cx, 2);
    assert_eq!(cursor(&view, cx), at);
    assert!(focused(&view, cx));
    // Row 2 is back inside the viewport.
    view.read_with(cx, |v, _| {
        let ed = v.editor();
        assert!(ed.scroll_row() <= ed.layout_row(2), "{}", ed.scroll_row());
    });
}

#[gpui::test]
fn clicking_past_the_text_of_a_sticky_line_puts_the_cursor_at_its_column_1(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    press(cx, at_line(1, TEXT_X + 400.0), Modifiers::default());
    let at = row_start(&view, cx, 2);
    assert_eq!(cursor(&view, cx), at);
}

#[gpui::test]
fn shift_click_reveals_the_closing_row(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    press(cx, at_line(0, TEXT_X + 5.0), shift);
    let at = row_start(&view, cx, 7);
    assert_eq!(cursor(&view, cx), at);
    view.read_with(cx, |v, _| {
        let ed = v.editor();
        let (top, rows) = (ed.scroll_row(), ed.viewport_rows() as f32);
        assert!((top..top + rows).contains(&ed.layout_row(7)));
    });
}

#[gpui::test]
fn ctrl_alt_and_cmd_clicks_are_left_alone(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    let before = cursor(&view, cx);
    for m in [
        Modifiers {
            control: true,
            ..Modifiers::default()
        },
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
        Modifiers {
            platform: true,
            ..Modifiers::default()
        },
    ] {
        press(cx, at_line(1, TEXT_X + 5.0), m);
        assert_eq!(cursor(&view, cx), before);
    }
}

fn collapsed(view: &Entity<EditorView>, cx: &mut VisualTestContext, start: u32) -> bool {
    view.read_with(cx, |v, _| {
        v.editor()
            .folding()
            .regions()
            .iter()
            .any(|r| r.start == start && r.collapsed)
    })
}

#[gpui::test]
fn clicking_the_fold_icon_folds_the_scope_and_keeps_the_header_in_place(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    // The icon's lane is the 26px before the text.
    let icon = at_line(1, TEXT_X - 13.0);
    press(cx, icon, Modifiers::default());
    assert!(collapsed(&view, cx, 2));
    // `if` (row 2) is index 1: the scroll top is the header's top less one line, plus 1px.
    let (top, end) = view.read_with(cx, |v, _| {
        let ed = v.editor();
        (ed.scroll_row() * ROW, ed.layout_row(2) * ROW)
    });
    assert!((top - (end - ROW + 1.0)).abs() < 0.01, "{top} vs {end}");
    repaint(cx);
    // The widget is where it was, and the icon is still under the pointer: click again.
    let icon_again = at_line(1, TEXT_X - 13.0);
    press(cx, icon_again, Modifiers::default());
    assert!(!collapsed(&view, cx, 2));
    let top = view.read_with(cx, |v, _| v.editor().scroll_row() * ROW);
    assert!((top - (2.0 * ROW - ROW + 1.0)).abs() < 0.01, "{top}");
}

#[gpui::test]
fn focus_sticky_scroll_focuses_the_last_line_and_the_arrows_stay_inside(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    assert_eq!(
        key(&view, cx, "stickyScrollFocused"),
        Some(Value::Bool(false))
    );
    run(&view, cx, "editor.action.focusStickyScroll");
    assert_eq!(
        key(&view, cx, "stickyScrollFocused"),
        Some(Value::Bool(true))
    );
    let index = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.sticky_focused())
    };
    assert_eq!(index(&view, cx), Some(1));
    run(&view, cx, "editor.action.selectNextStickyScrollLine");
    assert_eq!(index(&view, cx), Some(1));
    run(&view, cx, "editor.action.selectPreviousStickyScrollLine");
    assert_eq!(index(&view, cx), Some(0));
    run(&view, cx, "editor.action.selectPreviousStickyScrollLine");
    assert_eq!(index(&view, cx), Some(0));
    run(&view, cx, "editor.action.goToFocusedStickyScrollLine");
    assert_eq!(index(&view, cx), None);
    let at = row_start(&view, cx, 0);
    assert_eq!(cursor(&view, cx), at);
    assert_eq!(
        key(&view, cx, "stickyScrollFocused"),
        Some(Value::Bool(false))
    );
    run(&view, cx, "editor.action.focusStickyScroll");
    run(&view, cx, "editor.action.selectEditor");
    assert_eq!(index(&view, cx), None);
    assert!(focused(&view, cx));
}

#[gpui::test]
fn focus_is_refused_when_nothing_is_visible(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    repaint(cx);
    run(&view, cx, "editor.action.focusStickyScroll");
    assert_eq!(
        key(&view, cx, "stickyScrollFocused"),
        Some(Value::Bool(false))
    );
    assert_eq!(
        key(&view, cx, "stickyScrollVisible"),
        Some(Value::Bool(false))
    );
}

#[gpui::test]
fn sticky_scroll_visible_follows_the_widget(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    assert_eq!(
        key(&view, cx, "stickyScrollVisible"),
        Some(Value::Bool(true))
    );
    scroll_to(&view, cx, 0.0);
    assert_eq!(
        key(&view, cx, "stickyScrollVisible"),
        Some(Value::Bool(false))
    );
}

#[gpui::test]
fn the_toggle_asks_the_host_to_write_the_setting(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = seen.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            if *ev == EditorEvent::StickyScrollToggleRequested {
                counter.set(counter.get() + 1);
            }
        })
    });
    run(&view, cx, "editor.action.toggleStickyScroll");
    assert_eq!(seen.get(), 1);
}

#[gpui::test]
fn a_resize_recomputes_the_limit(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    assert_eq!(view.read_with(cx, |v, _| v.sticky_height()), 2.0 * ROW);
    // 160px is 8.9 rows: the limit is round(8.9 x 0.25) = 2 lines... so shrink further: one.
    cx.simulate_resize(size(px(600.), px(60.)));
    repaint(cx);
    assert_eq!(view.read_with(cx, |v, _| v.sticky_height()), ROW);
    cx.simulate_resize(size(px(600.), px(600.)));
    repaint(cx);
    assert_eq!(view.read_with(cx, |v, _| v.sticky_height()), 2.0 * ROW);
}

#[gpui::test]
fn editing_updates_the_widget_after_50ms(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    let builds = view.read_with(cx, |v, _| v.editor().sticky_model_builds());
    // A new line above everything: scopes move down one row, the model is stale for 50ms.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(0)));
            type_into(ed, "\n");
        })
    });
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().sticky_model_builds()),
        builds,
        "no rebuild before the timer"
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(60));
    cx.run_until_parked();
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().sticky_model_builds()),
        builds + 1
    );
}

#[gpui::test]
fn a_sibling_view_rebuilds_its_widget_when_the_other_edits(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    let mut sibling = view.read_with(cx, |v, _| v.editor().sibling());
    type_into(&mut sibling, "\n");
    let builds = view.read_with(cx, |v, _| v.editor().sticky_model_builds());
    view.update(cx, |v, cx| v.catch_up(cx));
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().sticky_model_builds()),
        builds
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(60));
    cx.run_until_parked();
    repaint(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().sticky_model_builds()),
        builds + 1
    );
}

#[gpui::test]
fn a_sticky_fold_click_scrolls_by_the_zoomed_row_height(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    cx.update(|_, cx| {
        let mut zoom = *cx.default_global::<nv_editor_view::zoom::EditorZoom>();
        zoom.set(1.0);
        cx.set_global(zoom);
    });
    scroll_to(&view, cx, 3.0);
    // Rows are 19px at level 1; the icon of sticky line 1 is in its lane.
    let icon = point(px(TEXT_X - 13.0), px(19.0 + 5.0));
    press(cx, icon, Modifiers::default());
    assert!(collapsed(&view, cx, 2));
    let (top, end) = view.read_with(cx, |v, _| {
        let ed = v.editor();
        (ed.scroll_row() * 19.0, ed.layout_row(2) * 19.0)
    });
    assert!((top - (end - 19.0 + 1.0)).abs() < 0.01, "{top} vs {end}");
    cx.update(|_, cx| {
        let mut zoom = *cx.default_global::<nv_editor_view::zoom::EditorZoom>();
        zoom.set(0.0);
        cx.set_global(zoom);
    });
}

// ---- minimap, focus release and pointer events (final review I1-I3) -------------------

fn open_with_minimap<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut style = EditorStyle::from_theme(&Theme::dark_2026());
        style.display.sticky_scroll.default_model = StickyModel::Indentation;
        EditorView::new(
            editor_with(&text, None, EditorOptions::default()),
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

/// A window point on the first sticky line, over the minimap (`.minimap{z-index:5}` is above
/// `.sticky-widget{z-index:4}`).
fn over_minimap(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let mm = v.last_plan().and_then(|p| p.minimap).expect("a minimap");
        let b = v.last_bounds().expect("bounds");
        point(b.origin.x + px(mm.x + mm.width / 2.0), b.origin.y + px(5.0))
    })
}

#[gpui::test]
fn the_minimap_takes_the_points_it_covers_from_the_sticky_widget(cx: &mut TestAppContext) {
    let (view, cx) = open_with_minimap(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    assert_eq!(view.read_with(cx, |v, _| v.sticky_height()), 2.0 * ROW);
    // The widget is as wide as the text area plus the minimap, so the point is inside it.
    let over = over_minimap(&view, cx);
    let text = at_line(0, TEXT_X + 5.0);
    assert_eq!(view.read_with(cx, |v, _| v.sticky_line_at(text)), Some(0));
    assert_eq!(view.read_with(cx, |v, _| v.sticky_line_at(over)), None);
}

#[gpui::test]
fn the_widget_focus_is_not_text_focus(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    assert_eq!(key(&view, cx, "editorTextFocus"), Some(Value::Bool(true)));
    run(&view, cx, "editor.action.focusStickyScroll");
    assert_eq!(key(&view, cx, "editorTextFocus"), Some(Value::Bool(false)));
    assert_eq!(
        key(&view, cx, "stickyScrollFocused"),
        Some(Value::Bool(true))
    );
}

#[gpui::test]
fn a_press_in_the_text_releases_the_widget_focus(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    run(&view, cx, "editor.action.focusStickyScroll");
    press(cx, at_line(4, TEXT_X + 5.0), Modifiers::default());
    assert_eq!(view.read_with(cx, |v, _| v.sticky_focused()), None);
    assert_eq!(
        key(&view, cx, "stickyScrollFocused"),
        Some(Value::Bool(false))
    );
    assert_eq!(key(&view, cx, "editorTextFocus"), Some(Value::Bool(true)));
}

#[gpui::test]
fn blurring_the_editor_releases_the_widget_focus(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    run(&view, cx, "editor.action.focusStickyScroll");
    assert_eq!(view.read_with(cx, |v, _| v.sticky_focused()), Some(1));
    cx.update(|window, cx| window.blur(cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.sticky_focused()), None);
}

#[gpui::test]
fn the_pointer_over_the_widget_reports_no_hover_and_a_right_click_asks_for_its_menu(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = events.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &EditorEvent, _| {
            if matches!(
                ev,
                EditorEvent::ContextMenu(_)
                    | EditorEvent::StickyScrollContextMenu(_)
                    | EditorEvent::MouseHover(_)
            ) {
                sink.borrow_mut().push(ev.clone());
            }
        })
    });
    let before = cursor(&view, cx);
    // Row 3 is under the widget (its lines cover rows 0 and 1 of the window).
    let over = at_line(0, TEXT_X + 5.0);
    cx.simulate_mouse_move(over, None, Modifiers::default());
    cx.run_until_parked();
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, EditorEvent::MouseHover(Some(_)))),
        "{:?}",
        events.borrow()
    );
    events.borrow_mut().clear();
    cx.simulate_mouse_down(over, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(over, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        events.borrow().clone(),
        [EditorEvent::StickyScrollContextMenu(over)]
    );
    assert_eq!(cursor(&view, cx), before, "the caret stays put");
}

#[test]
fn a_sticky_line_keeps_its_bracket_pair_colours() {
    // `fn main() {`: the braces and parentheses carry their pair colour, as in the text.
    let style = style();
    assert!(style.brackets.enabled);
    let mut ed = editor_with(STICKY, Some("rust"), EditorOptions::default());
    ed.set_viewport_rows(20);
    ed.refresh_folding();
    let s = sticky_at(&mut ed, 3.0, &style, &ViewState::default());
    let line = &s.lines[0];
    assert_eq!(line.text, "fn main() {");
    let mut coloured = Vec::new();
    let mut at = 0;
    for r in &line.runs {
        if r.bracket.is_some() {
            coloured.extend(at..at + r.len);
        }
        at += r.len;
    }
    // `(`, `)` and `{` at 7, 8 and 10.
    assert_eq!(coloured, [7, 8, 10]);
}

#[gpui::test]
fn identical_frames_build_the_widget_once_and_a_scroll_builds_it_again(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, STICKY);
    scroll_to(&view, cx, 3.0);
    let builds = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.sticky_builds())
    };
    let first = builds(&view, cx);
    assert!(first >= 1);
    repaint(cx);
    repaint(cx);
    assert_eq!(builds(&view, cx), first, "a repaint reuses the widget");
    scroll_to(&view, cx, 4.0);
    assert_eq!(builds(&view, cx), first + 1);
    // An edit above the scopes does it again.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(0)));
            type_into(ed, "x");
        })
    });
    repaint(cx);
    assert!(builds(&view, cx) > first + 1);
}
