//! Render whitespace: the choice of blanks per mode, the circle and arrow shapes, their places
//! in the plan, and control characters in a row's runs.
#![allow(clippy::single_range_in_vec_init)]
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::{
    CONTROL_BACKGROUND, CONTROL_FOREGROUND,
    plan::{Metrics, MonoMeasure, RenderPlan, ViewState, build_plan, visible_rows},
    whitespace::{Circle, WhitespaceOptions, WsMark, arrow, circle, whitespace_marks},
};
use nv_settings::RenderWhitespace;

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

fn indices(
    content: &str,
    mode: RenderWhitespace,
    selected: &[std::ops::Range<usize>],
    continues: bool,
) -> Vec<usize> {
    whitespace_marks(content, mode, selected, continues)
        .iter()
        .map(|m| m.index)
        .collect()
}

fn plan_of(ed: &mut Editor, mode: RenderWhitespace) -> RenderPlan {
    let state = ViewState {
        focused: true,
        cursor_visible: true,
        whitespace: WhitespaceOptions {
            mode,
            space_width: 7.2,
        },
        ..ViewState::default()
    };
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), &state)
}

#[test]
fn boundary_mode_marks_leading_trailing_and_double_spaces_but_not_single_ones() {
    assert_eq!(
        indices("  a b  c  ", RenderWhitespace::Boundary, &[], false),
        [0, 1, 5, 6, 8, 9]
    );
    assert_eq!(
        whitespace_marks("a \tb", RenderWhitespace::Boundary, &[], false),
        [WsMark {
            index: 2,
            tab: true
        }]
    );
    assert_eq!(
        indices("   ", RenderWhitespace::Boundary, &[], false),
        [0, 1, 2]
    );
    assert_eq!(
        whitespace_marks("a b\tc d", RenderWhitespace::Boundary, &[], false),
        [WsMark {
            index: 3,
            tab: true
        }]
    );
}

#[test]
fn boundary_skips_the_single_space_at_a_wrap_point() {
    assert_eq!(
        indices("ab ", RenderWhitespace::Boundary, &[], true),
        Vec::<usize>::new()
    );
    assert_eq!(
        indices("ab  ", RenderWhitespace::Boundary, &[], true),
        [2, 3]
    );
    assert_eq!(indices("ab ", RenderWhitespace::Boundary, &[], false), [2]);
}

#[test]
fn all_marks_every_space_and_tab() {
    assert_eq!(
        whitespace_marks("a b\t", RenderWhitespace::All, &[], false),
        [
            WsMark {
                index: 1,
                tab: false
            },
            WsMark {
                index: 3,
                tab: true
            }
        ]
    );
    assert!(whitespace_marks("a b\t", RenderWhitespace::None, &[], false).is_empty());
}

#[test]
fn trailing_marks_only_after_the_last_visible_char() {
    assert_eq!(
        indices("a b  ", RenderWhitespace::Trailing, &[], false),
        [3, 4]
    );
    assert!(indices("a b  ", RenderWhitespace::Trailing, &[], true).is_empty());
    assert_eq!(
        indices("  ", RenderWhitespace::Trailing, &[], false),
        [0, 1]
    );
    assert_eq!(
        whitespace_marks("a\t ", RenderWhitespace::Trailing, &[], false),
        [
            WsMark {
                index: 1,
                tab: true
            },
            WsMark {
                index: 2,
                tab: false
            }
        ]
    );
}

#[test]
fn selection_marks_only_selected_blanks_and_nothing_without_a_selection() {
    assert_eq!(
        indices("a b c d", RenderWhitespace::Selection, &[2..5], false),
        [3]
    );
    assert!(indices("a b c d", RenderWhitespace::Selection, &[], false).is_empty());
    assert_eq!(
        indices("a b c d", RenderWhitespace::Selection, &[4..6, 0..2], false),
        [1, 5]
    );
}

#[test]
fn the_circle_is_rounded_to_hundredths() {
    assert_eq!(
        circle(20.0, 8.0, 100.0),
        Circle {
            cx: 104.0,
            cy: 10.0,
            r: 1.14
        }
    );
    let c = circle(18.0, 7.2, 0.0);
    assert_eq!((c.r, c.cx), (1.03, 3.6));
}

#[test]
fn the_arrow_matches_the_vs_code_polygon() {
    let expected = [
        (100.00, 10.57),
        (106.40, 10.57),
        (105.12, 11.85),
        (105.76, 12.49),
        (108.00, 10.25),
        (108.00, 9.75),
        (105.76, 7.51),
        (105.12, 8.15),
        (106.40, 9.43),
        (100.00, 9.43),
    ];
    for ((x, y), (ex, ey)) in arrow(20.0, 8.0, 100.0).iter().zip(expected) {
        assert!(
            (x - ex).abs() < 0.01 && (y - ey).abs() < 0.01,
            "{x},{y} vs {ex},{ey}"
        );
    }
}

#[test]
fn the_plan_places_marks_at_the_blank_edges_of_each_row() {
    let mut ed = editor("a b|");
    let plan = plan_of(&mut ed, RenderWhitespace::All);
    assert_eq!(plan.whitespace.len(), 1);
    let row = &plan.whitespace[0];
    assert_eq!((row.row, row.y), (0, 0.0));
    assert_eq!(row.glyphs.len(), 1);
    assert!((row.glyphs[0].x - (66.0 + 7.2)).abs() < 0.01);
    assert_eq!(plan.space_width, 7.2);
}

#[test]
fn a_tab_is_marked_at_its_left_edge_not_per_column() {
    let mut ed = editor_with("\tb|", None, EditorOptions::default());
    let plan = plan_of(&mut ed, RenderWhitespace::All);
    let glyphs = &plan.whitespace[0].glyphs;
    assert_eq!(glyphs.len(), 1);
    assert!(glyphs[0].tab);
    assert_eq!(glyphs[0].x, 66.0);
}

#[test]
fn selection_mode_uses_the_editors_selections() {
    let mut selected = editor("a«  »b|");
    assert_eq!(
        plan_of(&mut selected, RenderWhitespace::Selection).whitespace[0]
            .glyphs
            .len(),
        2
    );
    let mut cursor = editor("a  |b");
    assert!(
        plan_of(&mut cursor, RenderWhitespace::Selection)
            .whitespace
            .is_empty()
    );
}

#[test]
fn a_selection_across_rows_marks_each_rows_part() {
    let mut ed = editor("«a b\nc d»");
    let plan = plan_of(&mut ed, RenderWhitespace::Selection);
    assert_eq!(plan.whitespace.len(), 2);
    assert_eq!(plan.whitespace[0].y, 0.0);
    assert_eq!(plan.whitespace[1].y, 18.0);
}

#[test]
fn a_continuation_row_is_marked_after_its_indent() {
    let mut ed = editor("    abcdefghij kl|");
    ed.set_wrap(Some(WrapSpec {
        column: 10,
        indent: WrapIndent::Same,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }));
    let plan = plan_of(&mut ed, RenderWhitespace::All);
    let second: Vec<_> = plan.whitespace.iter().filter(|r| r.row == 1).collect();
    assert_eq!(second.len(), 1, "{:?}", plan.whitespace);
    // The blank before `kl` ends the first row or starts the second after the indent; the
    // indent's own four columns are never marked.
    assert!(
        second[0]
            .glyphs
            .iter()
            .all(|g| g.x >= 66.0 + 4.0 * 7.2 - 0.01)
    );
}

#[test]
fn off_by_default() {
    let mut ed = editor("a b|");
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    let plan = build_plan(&ed, &lines, &M, &MonoMeasure(7.2), &ViewState::default());
    assert!(plan.whitespace.is_empty());
}

#[test]
fn control_characters_get_the_mtkcontrol_colours() {
    assert_eq!(CONTROL_FOREGROUND, 0xffffff);
    assert_eq!(CONTROL_BACKGROUND, 0x960000);
    let mut ed = editor("a\u{1}|b");
    let plan = plan_of(&mut ed, RenderWhitespace::None);
    let runs = &plan.rows[0].runs;
    let mut at = 0;
    let mut control = Vec::new();
    for r in runs.iter() {
        if r.control {
            control.push(at..at + r.len);
        }
        at += r.len;
    }
    assert_eq!(control, [1..4]);
    ed.set_render_control_characters(false);
    let plan = plan_of(&mut ed, RenderWhitespace::None);
    assert!(plan.rows[0].runs.iter().all(|r| !r.control));
}

// ---- in a window: the marks are built once per distinct frame ------------------------------

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use nv_editor_view::{EditorStyle, EditorView};
use nv_text::{SelRange, Selections};
use nv_theme::Theme;

fn open_with(
    cx: &mut TestAppContext,
    mode: RenderWhitespace,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    let text = format!("|{}", "a b \tc  \n".repeat(30));
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let style = EditorStyle {
            render_whitespace: mode,
            minimap: None,
            ..EditorStyle::from_theme(&Theme::dark_2026())
        };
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

fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn builds(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |v, _| v.whitespace_builds())
}

#[gpui::test]
fn two_identical_frames_build_the_marks_once(cx: &mut TestAppContext) {
    let (view, cx) = open_with(cx, RenderWhitespace::All);
    frame(cx);
    let first = builds(&view, cx);
    assert!(first >= 1);
    assert!(view.read_with(cx, |v, _| !v.last_plan().unwrap().whitespace.is_empty()));
    frame(cx);
    frame(cx);
    assert_eq!(builds(&view, cx), first, "a repaint reuses the marks");
    // A cursor move changes nothing the marks read in `all` mode.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(Selections::single(SelRange::cursor(5)))
        })
    });
    frame(cx);
    assert_eq!(builds(&view, cx), first);
    // An edit does.
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            nv_editor::testing::type_into(ed, " ");
        });
    });
    frame(cx);
    assert_eq!(builds(&view, cx), first + 1);
}

#[gpui::test]
fn in_selection_mode_a_new_selection_builds_them_again(cx: &mut TestAppContext) {
    let (view, cx) = open_with(cx, RenderWhitespace::Selection);
    frame(cx);
    let first = builds(&view, cx);
    frame(cx);
    assert_eq!(builds(&view, cx), first);
    view.update(cx, |v, cx| {
        v.update_editor(cx, |ed| {
            ed.set_selections(Selections::single(SelRange::new(0, 9)))
        })
    });
    frame(cx);
    assert_eq!(builds(&view, cx), first + 1);
    assert!(view.read_with(cx, |v, _| !v.last_plan().unwrap().whitespace.is_empty()));
}
