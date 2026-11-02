//! Folding in the view: the gutter's controls, clicks, the folded background, the delayed
//! reveal and refresh. The test platform's text system advances every char by 0.6 x 12px =
//! 7.2px, so the gutter is 18 + round(3 x 7.2) + 26 = 66px wide (the lane is 40..66) and rows
//! are 18px.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{
    Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, point, px,
};
use nv_display::InjectStyle;
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor_with, type_into},
};
use nv_editor_view::{
    EditorStyle, EditorView,
    plan::{
        FoldViewState, Metrics, MinimapMark, MinimapMarkKind, MonoMeasure, RectKind, RenderPlan,
        ViewState, build_plan, visible_rows,
    },
};
use nv_keymap::{ContextKeys, Value};
use nv_settings::ShowFoldingControls;
use nv_text::{SelRange, Selections};
use nv_theme::Theme;
use std::time::Duration;

/// `r0 (0,6)`, `r1 (1,3)`, `r2 (4,6)`, `r3 (7,10)`, `r4 (8,10)`.
const TREE: &str =
    "a\n    b\n        c\n        d\n    e\n        f\n        g\nh\n    i\n        j\n        k";

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 400.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};
const LANE: f32 = 40.0;
const TEXT_X: f32 = 66.0;
const CHAR: f32 = 7.2;
const ROW: f32 = 18.0;

fn tree() -> Editor {
    let mut ed = editor_with(&format!("|{TREE}"), None, EditorOptions::default());
    ed.refresh_folding();
    ed
}

fn state() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        inlay_font_size: 12.0,
        font_size: 12.0,
        fold_highlight: true,
        ..ViewState::default()
    }
}

fn plan_with(ed: &mut Editor, m: &Metrics, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), m, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, m, &MonoMeasure(7.2), state)
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    plan_with(ed, &M, state)
}

fn rows_of(plan: &RenderPlan) -> Vec<u32> {
    plan.fold_marks.iter().map(|m| m.row).collect()
}

#[test]
fn the_gutter_has_a_mark_on_the_first_row_of_every_visible_region() {
    let mut ed = tree();
    let plan = plan(&mut ed, &state());
    assert_eq!(rows_of(&plan), [0, 1, 4, 7, 8]);
    assert!(plan.fold_marks.iter().all(|m| !m.collapsed && !m.manual));
}

#[test]
fn mouseover_shows_expanded_chevrons_only_while_the_pointer_is_over_the_gutter() {
    let mut ed = tree();
    ed.fold_toggle(&[1]);
    let visible = |plan: &RenderPlan| -> Vec<(u32, bool)> {
        plan.fold_marks.iter().map(|m| (m.row, m.visible)).collect()
    };
    let mut s = state();
    s.fold_controls = ShowFoldingControls::Mouseover;
    let away = plan(&mut ed, &s);
    // Rows 0 and 1 (r0, r1), then r2, r3, r4 below the folded body.
    assert_eq!(
        visible(&away),
        [(0, false), (1, true), (2, false), (5, false), (6, false)]
    );
    s.fold = FoldViewState {
        controls_hover: true,
    };
    assert!(plan(&mut ed, &s).fold_marks.iter().all(|m| m.visible));
    s.fold = FoldViewState::default();
    s.fold_controls = ShowFoldingControls::Always;
    assert!(plan(&mut ed, &s).fold_marks.iter().all(|m| m.visible));
    s.fold_controls = ShowFoldingControls::Never;
    assert!(plan(&mut ed, &s).fold_marks.is_empty());
}

#[test]
fn collapsed_regions_hide_the_marks_of_the_regions_inside_them() {
    let mut ed = tree();
    ed.fold_toggle(&[0]);
    let plan = plan(&mut ed, &state());
    assert_eq!(rows_of(&plan), [0, 1, 2]);
    assert!(plan.fold_marks[0].collapsed);
    assert!(!plan.fold_marks[1].collapsed);
    // Display rows 1 and 2 are buffer rows 7 and 8.
    assert_eq!(plan.rows[1].number, Some(8));
    assert_eq!(plan.rows[2].number, Some(9));
}

#[test]
fn a_mark_is_centred_in_the_lane_two_pixels_right_of_its_left_edge() {
    let mut ed = tree();
    let g = M.gutter(11);
    let plan = plan(&mut ed, &state());
    let mark = plan.fold_marks[0];
    assert_eq!(
        mark.x_center,
        g.decorations_left + 2.0 + g.decorations_width / 2.0
    );
    assert!((mark.size - 16.8).abs() < 1e-3, "{}", mark.size);
    assert_eq!(mark.y, 0.0);
    // Without the font size the line height says it: 18 = 1.5 x 12.
    let mut s = state();
    s.font_size = 0.0;
    let plan = self::plan(&mut ed, &s);
    assert!((plan.fold_marks[0].size - 16.8).abs() < 1e-3);
}

#[test]
fn never_narrows_the_decorations_lane_by_16() {
    let narrow = Metrics {
        folding: false,
        ..M
    };
    assert_eq!(M.gutter(11).decorations_width, 26.0);
    assert_eq!(narrow.gutter(11).decorations_width, 10.0);
    let mut ed = tree();
    assert!(plan_with(&mut ed, &narrow, &state()).fold_marks.is_empty());
}

#[test]
fn a_collapsed_header_row_gets_the_folded_background_across_the_text_area() {
    let mut ed = tree();
    ed.fold_toggle(&[1]);
    let plan = plan(&mut ed, &state());
    let rects: Vec<_> = plan
        .rects
        .iter()
        .filter(|r| r.kind == RectKind::FoldedBackground)
        .collect();
    assert_eq!(rects.len(), 1);
    assert_eq!((rects[0].x, rects[0].y, rects[0].h), (TEXT_X, ROW, ROW));
    assert_eq!(rects[0].w, M.width - TEXT_X);
    let mut off = state();
    off.fold_highlight = false;
    assert!(
        self::plan(&mut ed, &off)
            .rects
            .iter()
            .all(|r| r.kind != RectKind::FoldedBackground)
    );
}

#[test]
fn a_collapsed_header_row_text_ends_with_the_placeholder() {
    let mut ed = tree();
    ed.fold_toggle(&[1]);
    let plan = plan(&mut ed, &state());
    let row = &plan.rows[1];
    assert!(row.text.ends_with('\u{22ef}'), "{:?}", row.text);
    assert_eq!(
        row.runs.last().and_then(|r| r.inject),
        Some(InjectStyle::FoldPlaceholder)
    );
}

#[test]
fn the_minimap_gets_a_fold_tint_on_the_header_row() {
    let mut ed = tree();
    ed.fold_toggle(&[1]);
    let mut s = state();
    s.minimap = Some(nv_editor_view::minimap::MinimapOptions::default());
    let with = plan(&mut ed, &s);
    assert_eq!(
        &*with.minimap_marks,
        [MinimapMark {
            row: 1,
            kind: MinimapMarkKind::Fold,
            start_col: 0,
            end_col: "    b".len() as u32,
        }]
    );
    s.fold_highlight = false;
    assert!(plan(&mut ed, &s).minimap_marks.is_empty());
}

#[test]
fn a_folded_header_keeps_indent_guides_through_its_hidden_body() {
    let guides = |ed: &mut Editor| -> Vec<(f32, f32, f32)> {
        let mut s = state();
        s.guides = nv_editor_view::plan::GuideOptions {
            indentation: true,
            highlight_active: false,
            space_width: 7.2,
            scale: 1.0,
        };
        plan(ed, &s)
            .rects
            .iter()
            .filter(|r| matches!(r.kind, RectKind::IndentGuide { .. }))
            .filter(|r| r.y < 2.0 * ROW)
            .map(|r| (r.x, r.y, r.h))
            .collect()
    };
    let mut ed = tree();
    let open = guides(&mut ed);
    ed.fold_toggle(&[1]);
    // Row 1 is the header either way; rows 0 and 1 draw the same guides.
    assert_eq!(guides(&mut ed), open);
    assert!(!open.is_empty());
}

#[test]
fn gutter_digits_follow_the_line_count_not_the_row_count() {
    let text: String = "a\n  b\n".repeat(500);
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.refresh_folding();
    let unfolded = plan(&mut ed, &state()).text_x;
    ed.run("editor.foldAll", &nv_command::Args::none()).unwrap();
    assert!(ed.display_row_count() < 1000);
    let folded = plan(&mut ed, &state()).text_x;
    assert_eq!(folded, unfolded);
    assert_eq!(folded, M.text_x(1001));
}

// ---- in a window ---------------------------------------------------------------------

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            minimap: None,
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

fn collapsed(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<usize> {
    view.read_with(cx, |v, _| {
        v.editor()
            .folding()
            .regions()
            .iter()
            .enumerate()
            .filter(|(_, r)| r.collapsed)
            .map(|(i, _)| i)
            .collect()
    })
}

fn display_row(view: &Entity<EditorView>, cx: &mut VisualTestContext, buffer_row: usize) -> u32 {
    view.read_with(cx, |v, _| {
        let ed = v.editor();
        ed.display_point(ed.rope().line_to_byte(buffer_row)).row
    })
}

fn repaint(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn lane(row: u32, dx: f32) -> Point<Pixels> {
    point(px(LANE + dx), px(row as f32 * ROW + 5.0))
}

fn text_at(row: u32, x: f32) -> Point<Pixels> {
    point(px(TEXT_X + x), px(row as f32 * ROW + 5.0))
}

fn press(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    modifiers: Modifiers,
    button: MouseButton,
) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers,
        button,
        click_count: 1,
        first_mouse: false,
    });
}

fn release(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    modifiers: Modifiers,
    button: MouseButton,
) {
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers,
        button,
        click_count: 1,
    });
}

fn click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    press(cx, position, Modifiers::default(), MouseButton::Left);
    release(cx, position, Modifiers::default(), MouseButton::Left);
}

fn click_with(cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers) {
    press(cx, position, modifiers, MouseButton::Left);
    release(cx, position, modifiers, MouseButton::Left);
}

#[gpui::test]
fn clicking_the_chevron_folds_and_unfolds(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    // A press in the first 4px of the lane does nothing.
    click(cx, lane(1, 3.0));
    assert!(collapsed(&view, cx).is_empty());
    click(cx, lane(1, 6.0));
    assert_eq!(collapsed(&view, cx), [1]);
    repaint(cx);
    click(cx, lane(1, 6.0));
    assert!(collapsed(&view, cx).is_empty());
}

#[gpui::test]
fn a_press_on_one_row_and_release_on_another_does_nothing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    press(cx, lane(1, 6.0), Modifiers::default(), MouseButton::Left);
    release(cx, lane(4, 6.0), Modifiers::default(), MouseButton::Left);
    assert!(collapsed(&view, cx).is_empty());
}

#[gpui::test]
fn the_middle_button_toggles_like_shift(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    press(cx, lane(0, 6.0), Modifiers::default(), MouseButton::Middle);
    release(cx, lane(0, 6.0), Modifiers::default(), MouseButton::Middle);
    assert_eq!(collapsed(&view, cx), [1, 2]);
}

#[gpui::test]
fn alt_click_toggles_every_unrelated_region(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    // `r0` contains `r2`, so it stays; `r1`, `r3` and `r4` are unrelated.
    click_with(cx, lane(4, 6.0), alt);
    assert_eq!(collapsed(&view, cx), [1, 3, 4]);
    repaint(cx);
    let row = display_row(&view, cx, 4);
    click_with(cx, lane(row, 6.0), alt);
    assert!(collapsed(&view, cx).is_empty());
}

#[gpui::test]
fn shift_click_toggles_the_same_state_children_and_the_region(cx: &mut TestAppContext) {
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    // VS Code adds the clicked region itself only when it is collapsed or no child changed
    // (`(c || !p || u.length === 0) && u.push(a)`): here the two children fold, `r0` does not.
    click_with(cx, lane(0, 6.0), shift);
    assert_eq!(collapsed(&view, cx), [1, 2]);
}

#[gpui::test]
fn shift_click_on_a_collapsed_region_opens_it_and_leaves_its_children(cx: &mut TestAppContext) {
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[0])));
    repaint(cx);
    // Children in `r0`'s state (collapsed): none, so only `r0` flips.
    click_with(cx, lane(0, 6.0), shift);
    assert!(collapsed(&view, cx).is_empty());
}

#[gpui::test]
fn clicking_the_placeholder_unfolds_but_clicking_the_text_does_not(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[1])));
    repaint(cx);
    // "    b" is five chars; the placeholder is the sixth.
    click(cx, text_at(1, 2.0 * CHAR + 1.0));
    assert_eq!(collapsed(&view, cx), [1]);
    click(cx, text_at(1, 5.5 * CHAR));
    assert!(collapsed(&view, cx).is_empty());
}

#[gpui::test]
fn clicking_after_the_end_of_a_folded_line_unfolds_only_with_the_setting(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[1])));
    repaint(cx);
    click(cx, text_at(1, 20.0 * CHAR));
    assert_eq!(collapsed(&view, cx), [1]);
    view.update(cx, |v, cx| {
        let mut style = v.style().clone();
        style.display.unfold_on_click_after_end_of_line = true;
        v.set_style(style, cx);
    });
    repaint(cx);
    click(cx, text_at(1, 20.0 * CHAR));
    assert!(collapsed(&view, cx).is_empty());
}

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

#[gpui::test]
fn a_cursor_that_arrives_in_a_fold_unfolds_it_after_the_delay(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[0])));
    repaint(cx);
    assert_eq!(collapsed(&view, cx), [0]);
    // A Find result: the anchor lands on hidden row 3.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            let at = ed.rope().line_to_byte(3);
            ed.set_selections(Selections::single(SelRange::new(at, at + 3)));
        })
    });
    advance(cx, 199);
    assert_eq!(collapsed(&view, cx), [0]);
    advance(cx, 1);
    assert!(collapsed(&view, cx).is_empty());
    repaint(cx);
    let (top, rows) = view.read_with(cx, |v, _| {
        (v.editor().scroll_row(), v.editor().display_row_count())
    });
    assert_eq!((top, rows), (0.0, 11));
}

#[gpui::test]
fn the_provider_refreshes_200ms_after_the_last_edit(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    let refreshes = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.editor().folding_refreshes())
    };
    let before = refreshes(&view, cx);
    for _ in 0..5 {
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| type_into(ed, "x"));
        });
        advance(cx, 20);
    }
    assert_eq!(refreshes(&view, cx), before);
    // The loop left 20ms since the last edit.
    advance(cx, 179);
    assert_eq!(refreshes(&view, cx), before);
    advance(cx, 1);
    assert_eq!(refreshes(&view, cx), before + 1);
}

#[gpui::test]
fn a_selection_inside_a_fold_does_not_wait_for_the_timer_when_the_user_types(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.fold_toggle(&[1]);
            let end = ed.rope().line_to_byte(1) + "    b".len();
            ed.set_selections(Selections::single(SelRange::cursor(end)));
            type_into(ed, "x");
        })
    });
    advance(cx, 300);
    assert_eq!(collapsed(&view, cx), [1]);
    assert!(view.read_with(cx, |v, _| v.editor().text().contains("    bx\n")));
}

#[gpui::test]
fn enter_at_the_end_of_a_folded_header_unfolds_it_after_the_delay(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.fold_toggle(&[1]);
            let end = ed.rope().line_to_byte(1) + "    b".len();
            ed.set_selections(Selections::single(SelRange::cursor(end)));
            type_into(ed, "\n");
        })
    });
    advance(cx, 300);
    assert_eq!(collapsed(&view, cx), Vec::<usize>::new());
}

#[gpui::test]
fn folding_enabled_follows_the_setting_and_the_context_key(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    let key = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        let mut ctx = ContextKeys::new();
        view.read_with(cx, |v, _| v.write_context(&mut ctx));
        ctx.get("foldingEnabled").cloned()
    };
    assert_eq!(key(&view, cx), Some(Value::Bool(true)));
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[0])));
    view.update(cx, |v, cx| {
        let mut style = v.style().clone();
        style.display.folding = false;
        v.set_style(style, cx);
    });
    assert_eq!(key(&view, cx), Some(Value::Bool(false)));
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().display_row_count()),
        11
    );
}

#[gpui::test]
fn turning_folding_off_and_on_again_recomputes_fresh_regions(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[1])));
    assert_eq!(collapsed(&view, cx), [1]);
    let set = |view: &Entity<EditorView>, cx: &mut VisualTestContext, on: bool| {
        view.update(cx, |v, cx| {
            let mut style = v.style().clone();
            style.display.folding = on;
            v.set_style(style, cx);
        })
    };
    set(&view, cx, false);
    set(&view, cx, true);
    assert!(collapsed(&view, cx).is_empty());
    assert_eq!(
        view.read_with(cx, |v, _| v.editor().folding().regions().len()),
        5
    );
}

#[gpui::test]
fn folding_rebuilds_the_rows_without_a_text_change(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    let builds = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.row_builds())
    };
    let version = view.read_with(cx, |v, _| v.editor().version());
    let base = builds(&view, cx);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[1])));
    repaint(cx);
    assert_eq!(view.read_with(cx, |v, _| v.editor().version()), version);
    assert_eq!(builds(&view, cx), base + 1);
    let text = view.read_with(cx, |v, _| {
        v.last_plan().expect("painted").rows[2].text.clone()
    });
    assert_eq!(&*text, "    e");
    // A blink frame builds none.
    repaint(cx);
    assert_eq!(builds(&view, cx), base + 1);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[1])));
    repaint(cx);
    assert_eq!(builds(&view, cx), base + 2);
}

#[gpui::test]
fn the_tooltip_says_expand_for_collapsed_and_collapse_for_expanded(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    let tip = |view: &Entity<EditorView>, cx: &mut VisualTestContext, row| {
        view.read_with(cx, |v, _| {
            v.fold_tooltip_at(lane(row, 6.0)).map(|s| s.to_string())
        })
    };
    assert_eq!(
        tip(&view, cx, 1).as_deref(),
        Some("Click to collapse the range.")
    );
    // Row 2 starts no region.
    assert_eq!(tip(&view, cx, 2), None);
    view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.fold_toggle(&[1])));
    repaint(cx);
    assert_eq!(
        tip(&view, cx, 1).as_deref(),
        Some("Click to expand the range.")
    );
}

fn tip_bounds(cx: &mut VisualTestContext) -> Option<gpui::Bounds<Pixels>> {
    repaint(cx);
    cx.debug_bounds("fold-tooltip")
}

#[gpui::test]
fn the_pointer_over_a_fold_control_puts_the_tooltip_on_that_row_of_the_lane(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, TREE);
    repaint(cx);
    assert_eq!(tip_bounds(cx), None);
    // Row 1 starts a region.
    cx.simulate_mouse_move(lane(1, 6.0), None, Modifiers::default());
    let b = tip_bounds(cx).expect("a tooltip target over row 1");
    assert_eq!(b.origin.y, px(ROW));
    assert_eq!(b.size.height, px(ROW));
    assert!(b.contains(&lane(1, 6.0)));
    // Row 2 starts none; text is no lane.
    cx.simulate_mouse_move(lane(2, 6.0), None, Modifiers::default());
    assert_eq!(tip_bounds(cx), None);
    cx.simulate_mouse_move(lane(1, 6.0), None, Modifiers::default());
    assert!(tip_bounds(cx).is_some());
    cx.simulate_mouse_move(text_at(1, 20.0), None, Modifiers::default());
    assert_eq!(tip_bounds(cx), None);
    // The target takes no press: a click on the control still folds.
    cx.simulate_mouse_move(lane(1, 6.0), None, Modifiers::default());
    repaint(cx);
    press(cx, lane(1, 6.0), Modifiers::default(), MouseButton::Left);
    cx.simulate_mouse_up(lane(1, 6.0), MouseButton::Left, Modifiers::default());
    assert!(
        view.read_with(cx, |v, _| v.editor().folding().regions()[1].collapsed),
        "the press went through"
    );
}
