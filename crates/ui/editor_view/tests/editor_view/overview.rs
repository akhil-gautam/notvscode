//! The overview ruler: its lanes, the collector and canvas arithmetic of VS Code's renderer,
//! the sources it reads, and the cursor marks. Fixture `R`: 100 plain rows at 20px with a 400px
//! viewport, so the layout tests use the scroll height 2380 and the scale 400 / 2380.
#![allow(clippy::single_range_in_vec_init)]
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor::{Diagnostic, Editor, EditorOptions, Severity, testing::editor_with};
use nv_editor_view::EditorView;
use nv_editor_view::{
    EditorStyle,
    overview::{
        CursorMark, Lane, OverviewItem, OverviewMark, OverviewPlan, build_overview, lanes,
        layout_cursors, layout_marks,
    },
    plan::{Decorations, Metrics, QuickDiffKind, QuickDiffMark, ViewState, WordHighlight},
};
use nv_text::{SelRange, Selections};
use nv_theme::Theme;
use std::{ops::Range, rc::Rc, sync::Arc};

const M: Metrics = Metrics {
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

fn rows() -> Editor {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.set_viewport_rows(20);
    ed
}

/// Dark Modern: the bundle's dark defaults for these keys, but its own ruler border.
fn style() -> EditorStyle {
    EditorStyle::from_theme(&Theme::dark_modern())
}

fn row_range(ed: &Editor, from: usize, to: usize) -> Range<usize> {
    let rope = ed.rope();
    rope.line_to_byte(from)..rope.line_to_byte(to) + 1
}

fn overview(ed: &Editor, style: &EditorStyle, state: &ViewState) -> OverviewPlan {
    build_overview(ed, state, &M, style).expect("a ruler")
}

fn top(row: u32) -> f32 {
    row as f32 * 20.0
}

fn item(rgba: u32, z: i32, lane: Lane, start_row: u32, end_row: u32) -> OverviewItem {
    OverviewItem {
        rgba,
        z,
        lane,
        start_row,
        end_row,
    }
}

fn marks(items: &[OverviewItem]) -> Vec<OverviewMark> {
    layout_marks(items, &top, 2380.0, 400.0, 20.0)
}

fn ys(marks: &[OverviewMark]) -> Vec<(f32, f32)> {
    marks.iter().map(|m| (m.y, m.h)).collect()
}

#[test]
fn lanes_split_the_ruler_width() {
    let three = lanes(14.0, 3);
    assert_eq!(three.x, [0.0, 1.0, 5.0, 1.0, 10.0, 1.0, 5.0, 1.0]);
    assert_eq!(three.w, [0.0, 4.0, 5.0, 9.0, 4.0, 13.0, 9.0, 13.0]);
    let two = lanes(14.0, 2);
    assert_eq!(two.x, [0.0, 1.0, 1.0, 1.0, 7.0, 1.0, 1.0, 1.0]);
    assert_eq!(two.w, [0.0, 6.0, 6.0, 6.0, 7.0, 13.0, 13.0, 13.0]);
    let one = lanes(14.0, 1);
    assert_eq!(one.w, [0.0, 13.0, 13.0, 13.0, 13.0, 13.0, 13.0, 13.0]);
    assert_eq!(one.x, [0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn a_single_row_mark_grows_to_six_pixels_centred() {
    // U = floor(980 l) = 164, z = floor(1000 l) = 168, mid = 166.
    let m = marks(&[item(1, 0, Lane::Center, 49, 49)]);
    assert_eq!(ys(&m), [(163.0, 6.0)]);
    assert_eq!(m[0].lane, Lane::Center);
}

#[test]
fn lanes_merge_per_the_vs_code_canvas_algorithm_and_short_marks_grow_to_six_pixels() {
    // Rows 49 and 51 give [163, 169) and [169, 175): they touch within a pixel.
    let m = marks(&[
        item(1, 0, Lane::Center, 49, 49),
        item(1, 0, Lane::Center, 51, 51),
    ]);
    assert_eq!(ys(&m), [(163.0, 12.0)]);
    let m = marks(&[
        item(1, 0, Lane::Center, 49, 49),
        item(1, 0, Lane::Center, 60, 60),
    ]);
    assert_eq!(ys(&m), [(163.0, 6.0), (200.0, 6.0)]);
    // A different lane never merges.
    let m = marks(&[
        item(1, 0, Lane::Center, 49, 49),
        item(1, 0, Lane::Right, 49, 49),
    ]);
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].lane, m[1].lane), (Lane::Center, Lane::Right));
}

#[test]
fn consecutive_rows_of_one_colour_become_one_range_first() {
    // The collector joins rows 49 and 50: z = floor(1020 l) = 171, so 164..171 is not short.
    let m = marks(&[
        item(1, 0, Lane::Center, 49, 49),
        item(1, 0, Lane::Center, 50, 50),
    ]);
    assert_eq!(ys(&m), [(164.0, 7.0)]);
}

#[test]
fn the_collector_extends_only_adjacent_same_lane_ranges() {
    // Rows 10-12 and 13 are one range 10-13: floor(200 l) = 33, floor(280 l) = 47.
    let joined = marks(&[
        item(1, 0, Lane::Center, 10, 12),
        item(1, 0, Lane::Center, 13, 13),
    ]);
    let single = marks(&[item(1, 0, Lane::Center, 10, 13)]);
    assert_eq!(joined, single);
    // Rows 10 and 12 stay two ranges for the collector; only pixels merge them.
    let apart = marks(&[
        item(1, 0, Lane::Center, 10, 10),
        item(1, 0, Lane::Center, 40, 40),
    ]);
    assert_eq!(apart.len(), 2);
    // A different lane starts a new range even when the rows touch.
    let lanes_apart = marks(&[
        item(1, 0, Lane::Center, 10, 12),
        item(1, 0, Lane::Right, 13, 13),
    ]);
    assert_eq!(lanes_apart.len(), 2);
}

#[test]
fn groups_paint_by_z_then_colour_string() {
    let m = marks(&[
        item(0xff0000ff, 30, Lane::Right, 5, 5),
        item(0x00ff00ff, 20, Lane::Right, 5, 5),
    ]);
    assert_eq!(
        m.iter().map(|m| m.rgba).collect::<Vec<_>>(),
        [0x00ff00ff, 0xff0000ff]
    );
    let m = marks(&[
        item(0x222222ff, 10, Lane::Center, 5, 5),
        item(0x111111ff, 10, Lane::Center, 5, 5),
    ]);
    assert_eq!(
        m.iter().map(|m| m.rgba).collect::<Vec<_>>(),
        [0x111111ff, 0x222222ff]
    );
}

#[test]
fn the_first_item_of_a_colour_decides_its_group_z() {
    let m = marks(&[
        item(0x111111ff, 13, Lane::Center, 5, 5),
        item(0x111111ff, 10, Lane::Center, 50, 50),
        item(0x222222ff, 11, Lane::Center, 5, 5),
    ]);
    // 0x111111 is one group at z 13, so it paints after the z 11 group.
    assert_eq!(
        m.iter().map(|m| m.rgba).collect::<Vec<_>>(),
        [0x222222ff, 0x111111ff, 0x111111ff]
    );
}

fn state() -> ViewState {
    ViewState::default()
}

#[test]
fn find_matches_and_the_current_match_use_the_center_lane() {
    let ed = rows();
    let st = ViewState {
        find_matches: Arc::from(vec![row_range(&ed, 10, 10), row_range(&ed, 60, 60)]),
        current_match: Some(row_range(&ed, 60, 60)),
        ..state()
    };
    let plan = overview(&ed, &style(), &st);
    assert!(!plan.marks.is_empty());
    assert!(plan.marks.iter().all(|m| m.lane == Lane::Center));
    assert!(plan.marks.iter().all(|m| m.rgba == 0xd186167e));
}

#[test]
fn diagnostics_go_to_the_right_lane_and_hints_are_not_drawn() {
    let mut ed = rows();
    let range = row_range(&ed, 3, 5);
    ed.set_diagnostics(&[Diagnostic {
        range: range.clone(),
        severity: Severity::Error,
        unnecessary: false,
        deprecated: false,
    }]);
    let plan = overview(&ed, &style(), &state());
    assert_eq!(plan.marks.len(), 1);
    assert_eq!(plan.marks[0].lane, Lane::Right);
    assert_eq!(plan.marks[0].rgba, 0xff1212b3);
    ed.set_diagnostics(&[Diagnostic {
        range,
        severity: Severity::Hint,
        unnecessary: false,
        deprecated: false,
    }]);
    assert!(overview(&ed, &style(), &state()).marks.is_empty());
}

#[test]
fn word_highlights_follow_their_kind_and_text_equals_selection_highlight_by_default() {
    let ed = rows();
    let at = |row| (row_range(&ed, row, row), WordHighlight::Read);
    let st = ViewState {
        word_highlights: vec![
            at(5),
            (row_range(&ed, 30, 30), WordHighlight::Write),
            (row_range(&ed, 60, 60), WordHighlight::Text),
        ]
        .into(),
        ..state()
    };
    let plan = overview(&ed, &style(), &st);
    let colours: Vec<u32> = plan.marks.iter().map(|m| m.rgba).collect();
    assert_eq!(colours.len(), 3);
    assert!(colours.contains(&0xa0a0a0cc));
    assert!(colours.contains(&0xc0a0c0cc));
    // Text and read share a colour in the default theme: a text highlight beside a read one
    // is the same group, drawn as one colour.
    assert_eq!(
        style().overview.word_text,
        style().overview.selection_highlight
    );
}

#[test]
fn the_range_highlight_uses_the_full_lane() {
    let ed = rows();
    let st = ViewState {
        range_highlight: Some(row_range(&ed, 20, 25)),
        ..state()
    };
    let plan = overview(&ed, &style(), &st);
    assert_eq!(plan.marks.len(), 1);
    assert_eq!(plan.marks[0].rgba, 0x007acc99);
    assert_eq!(plan.marks[0].lane, Lane::Full);
    assert_eq!(plan.lane_span(Lane::Full), (plan.x + 1.0, 13.0));
}

#[test]
fn quick_diff_marks_use_the_left_lane_with_their_colours() {
    let ed = rows();
    let style = style();
    let mark = |kind, rows: Range<u32>| QuickDiffMark {
        kind,
        rows,
        secondary: false,
    };
    let st = ViewState {
        decorations: Rc::new(Decorations {
            marks: vec![
                mark(QuickDiffKind::Modified, 10..12),
                mark(QuickDiffKind::Added, 40..45),
                mark(QuickDiffKind::Deleted, 80..81),
            ],
            ..Decorations::default()
        }),
        ..state()
    };
    let plan = overview(&ed, &style, &st);
    assert_eq!(plan.marks.len(), 3);
    assert!(plan.marks.iter().all(|m| m.lane == Lane::Left));
    let o = &style.overview;
    let mut colours: Vec<u32> = plan.marks.iter().map(|m| m.rgba).collect();
    colours.sort();
    let mut expected = [o.modified, o.added, o.deleted].map(|c| c.expect("a colour"));
    expected.sort();
    assert_eq!(colours, expected);
}

#[test]
fn the_cursor_is_a_two_pixel_mark_clamped_to_the_ruler() {
    let top = |row: u32| row as f32 * 20.0;
    let one = |row| layout_cursors(&[(row, 7)], &top, 2380.0, 400.0);
    assert_eq!(
        one(0),
        [CursorMark {
            rgba: 7,
            y: 0.0,
            h: 2.0
        }]
    );
    assert_eq!(one(99)[0].y, 331.0);
    // Rows 10 and 11 touch: one mark; rows 10 and 50 do not.
    assert_eq!(
        layout_cursors(&[(10, 7), (11, 7)], &top, 2380.0, 400.0).len(),
        1
    );
    assert_eq!(
        layout_cursors(&[(10, 7), (50, 7)], &top, 2380.0, 400.0).len(),
        2
    );
    // A different colour never merges.
    assert_eq!(
        layout_cursors(&[(10, 7), (11, 8)], &top, 2380.0, 400.0).len(),
        2
    );
    // Through the plan: the single cursor colour, then primary and secondary.
    let mut ed = rows();
    let style = style();
    let plan = overview(&ed, &style, &state());
    assert_eq!(plan.cursors.len(), 1);
    assert_eq!(plan.cursors[0].rgba, 0xaeafadb3);
    let at = |row| ed.rope().line_to_byte(row);
    let sels = Selections::from_ranges(vec![SelRange::cursor(at(10)), SelRange::cursor(at(60))], 0);
    ed.set_selections(sels);
    let plan = overview(&ed, &style, &state());
    assert_eq!(plan.cursors.len(), 2);
    assert_eq!(Some(plan.cursors[0].rgba), style.overview.cursor_primary);
    assert_eq!(Some(plan.cursors[1].rgba), style.overview.cursor_secondary);
}

#[test]
fn the_primary_cursor_takes_the_primary_colour_wherever_it_sits() {
    // `onCursorStateChanged` colours `selections[0]`, the primary, not the first in the text.
    let mut ed = rows();
    let mut style = style();
    style.overview.cursor_primary = Some(0x11223344);
    style.overview.cursor_secondary = Some(0x55667788);
    let at = |row| ed.rope().line_to_byte(row);
    let sels = Selections::from_ranges(vec![SelRange::cursor(at(10)), SelRange::cursor(at(60))], 1);
    ed.set_selections(sels);
    let plan = overview(&ed, &style, &state());
    assert_eq!(plan.cursors.len(), 2);
    assert_eq!(Some(plan.cursors[0].rgba), style.overview.cursor_secondary);
    assert_eq!(Some(plan.cursors[1].rgba), style.overview.cursor_primary);
}

#[test]
fn hide_cursor_drops_the_cursor_marks_and_the_border_follows_the_setting() {
    let ed = rows();
    let mut style = style();
    assert_eq!(overview(&ed, &style, &state()).border, Some(0x010409ff));
    style.display.overview_ruler_border = false;
    assert_eq!(overview(&ed, &style, &state()).border, None);
    style.display.hide_cursor_in_overview_ruler = true;
    assert!(overview(&ed, &style, &state()).cursors.is_empty());
}

#[test]
fn marks_in_folded_rows_land_on_the_header_and_wrapped_rows_on_their_row() {
    let text: String = (0..60)
        .map(|i| {
            if i % 10 == 0 {
                format!("h{i}\n")
            } else {
                format!("    body {i}\n")
            }
        })
        .collect();
    let mut ed = editor_with(&format!("|{text}"), None, EditorOptions::default());
    ed.set_viewport_rows(20);
    ed.refresh_folding();
    let inside = ed.rope().line_to_byte(15)..ed.rope().line_to_byte(15) + 4;
    let st = ViewState {
        find_matches: Arc::from(vec![inside.clone()]),
        ..state()
    };
    let style = style();
    let open = build_overview(&ed, &st, &M, &style).unwrap();
    // The region of h10 (rows 10..19) folds: the match is on its header's display row.
    let i = ed
        .folding()
        .regions()
        .iter()
        .position(|r| r.start == 10)
        .expect("a region");
    ed.fold_toggle(&[i]);
    let folded = build_overview(&ed, &st, &M, &style).unwrap();
    assert_ne!(open.marks, folded.marks);
    let header = OverviewItem {
        rgba: 0xd186167e,
        z: 10,
        lane: Lane::Center,
        start_row: 10,
        end_row: 10,
    };
    let line_top = |r: u32| ed.layout_row(r) * 20.0;
    // 52 display rows (60 lines, the last empty, nine folded away): 51 x 20 + 400, written out.
    assert_eq!(ed.display_row_count(), 52);
    let expected = layout_marks(&[header], &line_top, 1420.0, 400.0, 20.0);
    assert_eq!(*folded.marks, expected);
}

#[test]
fn the_ruler_is_the_scrollbar_column() {
    let ed = rows();
    let plan = overview(&ed, &style(), &state());
    assert_eq!(
        (plan.x, plan.width, plan.height),
        (800.0 - 14.0, 14.0, 400.0)
    );
}

#[test]
fn a_large_set_of_items_builds_in_one_pass() {
    use std::cell::Cell;
    let items: Vec<OverviewItem> = (0..200_000u32)
        .map(|i| item(0xd186167e, 10, Lane::Center, i * 5, i * 5))
        .collect();
    let calls = Cell::new(0usize);
    let line_top = |row: u32| {
        calls.set(calls.get() + 1);
        row as f32 * 20.0
    };
    let m = layout_marks(&items, &line_top, 1_000_000.0 * 20.0 + 400.0, 400.0, 20.0);
    assert!(m.len() < 400, "{}", m.len());
    assert!(calls.get() <= 2 * items.len(), "{}", calls.get());
}

#[test]
fn a_match_on_a_wrapped_continuation_row_sits_at_that_rows_top() {
    let mut ed = editor_with(
        &format!("|{}\nnext\n", "word ".repeat(20)),
        None,
        EditorOptions::default(),
    );
    ed.set_viewport_rows(20);
    ed.set_wrap(Some(nv_display::WrapSpec {
        column: 20,
        indent: nv_display::WrapIndent::None,
        word_break: nv_display::WordBreak::Normal,
        tab_size: 4,
    }));
    // The match is the last word of the first line, which wraps onto a later display row.
    let at = ed.rope().line_to_byte(0) + 95;
    let st = ViewState {
        find_matches: Arc::from(vec![at..at + 4]),
        ..state()
    };
    let style = style();
    let plan = build_overview(&ed, &st, &M, &style).unwrap();
    let row = ed.display_point(at).row;
    assert!(row > 0, "{row}");
    let line_top = |r: u32| ed.layout_row(r) * 20.0;
    // Five rows for the wrapped line, `next` and the empty last line: 6 x 20 + 400.
    assert_eq!(ed.display_row_count(), 7);
    let item = item(0xd186167e, 10, Lane::Center, row, row);
    assert_eq!(
        &*plan.marks,
        &layout_marks(&[item], &line_top, 520.0, 400.0, 20.0)
    );
}

// ---- editor.scrollBeyondLastLine: false (`_getContentHeight`, option 119) -------------

fn no_overscroll(rows: usize, last_row_match: bool) -> (Editor, ViewState) {
    let text: String = (0..rows).map(|i| format!("line {i}\n")).collect();
    let mut ed = editor_with(
        &format!("|{text}"),
        None,
        EditorOptions {
            scroll_beyond_last_line: false,
            ..EditorOptions::default()
        },
    );
    ed.set_viewport_rows(20);
    let st = if last_row_match {
        let at = ed.rope().line_to_byte(rows - 1);
        ViewState {
            find_matches: Arc::from(vec![at..at + 4]),
            ..state()
        }
    } else {
        state()
    };
    (ed, st)
}

#[test]
fn the_scroll_height_adds_a_viewport_only_with_scroll_beyond_last_line() {
    use nv_editor_view::plan::scroll_height;
    // 100 lines and the empty one after the last newline: 101 rows of 20 px in a 400 px
    // viewport. On: 100 x 20 + 400.
    assert_eq!(rows().display_row_count(), 101);
    assert_eq!(scroll_height(&rows(), &M, 0.0), 2400.0);
    // Off: 101 x 20, or the horizontal scrollbar's 12 px more when the text is wider.
    let (ed, _) = no_overscroll(100, false);
    assert_eq!(scroll_height(&ed, &M, 0.0), 2020.0);
    assert_eq!(scroll_height(&ed, &M, 5000.0), 2032.0);
    // A short document is never shorter than the viewport.
    let (short, _) = no_overscroll(3, false);
    assert_eq!(scroll_height(&short, &M, 0.0), 400.0);
}

#[test]
fn without_scroll_beyond_last_line_the_last_row_reaches_the_bottom_of_the_ruler() {
    let (ed, st) = no_overscroll(100, true);
    let plan = overview(&ed, &style(), &st);
    // Row 99 of 101 (top 1980) on a 2020 px scroll height: 392..396 of 400 px, widened about
    // its middle to the 6 px minimum.
    assert_eq!(ys(&plan.marks), [(391.0, 6.0)]);
}

// ---- in a window ---------------------------------------------------------------------

fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        EditorView::new(
            editor_with(&text, None, EditorOptions::default()),
            style(),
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

fn marks_of(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<OverviewMark> {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        v.last_plan()
            .and_then(|p| p.overview.as_ref())
            .map(|o| o.marks.to_vec())
            .expect("a ruler")
    })
}

#[gpui::test]
fn the_marks_follow_diagnostics_and_scrolling_leaves_them_alone(cx: &mut TestAppContext) {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    assert!(marks_of(&view, cx).is_empty());
    let range = view.read_with(cx, |v, _| row_range(v.editor(), 30, 31));
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_diagnostics(&[Diagnostic {
                range,
                severity: Severity::Warning,
                unnecessary: false,
                deprecated: false,
            }])
        })
    });
    let with = marks_of(&view, cx);
    assert_eq!(with.len(), 1);
    assert_eq!(with[0].lane, Lane::Right);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_scroll_row(40.0))
    });
    assert_eq!(marks_of(&view, cx), with);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| ed.set_diagnostics(&[]))
    });
    assert!(marks_of(&view, cx).is_empty());
}

fn warning_at(view: &Entity<EditorView>, cx: &mut VisualTestContext, row: usize) {
    let range = view.read_with(cx, |v, _| row_range(v.editor(), row, row + 1));
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_diagnostics(&[Diagnostic {
                range,
                severity: Severity::Warning,
                unnecessary: false,
                deprecated: false,
            }])
        })
    });
}

#[gpui::test]
fn a_new_style_recolours_the_marks_without_an_edit(cx: &mut TestAppContext) {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    warning_at(&view, cx, 30);
    let before = marks_of(&view, cx);
    assert_eq!(before.len(), 1);
    let mut recoloured = style();
    recoloured.overview.warning = Some(0x11223344);
    view.update(cx, |v, cx| v.set_style(recoloured, cx));
    let after = marks_of(&view, cx);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].rgba, 0x11223344);
    assert_ne!(after[0].rgba, before[0].rgba);
}

#[gpui::test]
fn a_replaced_editor_does_not_reuse_the_marks_of_the_old_one(cx: &mut TestAppContext) {
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let (view, cx) = open(cx, &format!("|{text}"));
    warning_at(&view, cx, 30);
    let before = marks_of(&view, cx);
    // The same text with its warning on another row: the same version and generations.
    let mut other = editor_with(&format!("|{text}"), None, EditorOptions::default());
    let range = row_range(&other, 70, 71);
    other.set_diagnostics(&[Diagnostic {
        range,
        severity: Severity::Warning,
        unnecessary: false,
        deprecated: false,
    }]);
    view.update(cx, |v, cx| v.set_editor(other, cx));
    let after = marks_of(&view, cx);
    assert_eq!(after.len(), 1);
    assert_ne!(after[0].y, before[0].y);
}

#[test]
fn the_cache_key_has_the_pixel_ratio() {
    use nv_editor_view::overview::overview_key;
    let ed = rows();
    let base = state();
    let mut hidpi = base.clone();
    assert_eq!(overview_key(&ed, &base, &M), overview_key(&ed, &hidpi, &M));
    hidpi.guides.scale = 2.0;
    assert_ne!(overview_key(&ed, &base, &M), overview_key(&ed, &hidpi, &M));
}

#[test]
fn the_cache_key_follows_the_word_highlights_without_copying_them() {
    use nv_editor_view::overview::overview_key;
    let ed = rows();
    let base = state();
    let same = base.clone();
    assert_eq!(overview_key(&ed, &base, &M), overview_key(&ed, &same, &M));
    let mut moved = base.clone();
    moved.words_epoch += 1;
    assert_ne!(overview_key(&ed, &base, &M), overview_key(&ed, &moved, &M));
}

#[test]
fn the_ruler_has_the_editor_background_only_beside_a_right_hand_minimap() {
    // `l && u === "right" ? editorBackground : null`, unless the theme sets its own.
    let ed = rows();
    let mut style = style();
    style.overview.background = None;
    style.overview.editor_background = 0x1f1f1fff;
    style.minimap.as_mut().expect("a minimap").side = nv_settings::MinimapSide::Right;
    assert_eq!(overview(&ed, &style, &state()).background, Some(0x1f1f1fff));
    style.minimap.as_mut().unwrap().side = nv_settings::MinimapSide::Left;
    assert_eq!(overview(&ed, &style, &state()).background, None);
    style.overview.background = Some(0x01020304);
    assert_eq!(overview(&ed, &style, &state()).background, Some(0x01020304));
}
