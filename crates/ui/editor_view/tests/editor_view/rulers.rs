//! Rulers (`.view-ruler`): where they sit, how they scroll and which colour they take.
//! Metrics match the test platform: text at 66px, 400px wide, 18px rows.
use nv_editor::{Editor, testing::editor};
use nv_editor_view::{
    EditorStyle,
    plan::{
        Metrics, MonoMeasure, RectKind, RenderPlan, RulerMark, RulerOptions, ViewState, build_plan,
        ruler_marks, visible_rows,
    },
};
use nv_settings::Ruler;
use nv_theme::Theme;

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 54.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

fn focused() -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        ..ViewState::default()
    }
}

fn with_rulers(marks: &[(u32, Option<u32>)]) -> ViewState {
    ViewState {
        rulers: RulerOptions {
            marks: marks
                .iter()
                .map(|&(column, color)| RulerMark { column, color })
                .collect(),
            char_width: 7.2,
        },
        ..focused()
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), state)
}

fn rulers(plan: &RenderPlan) -> Vec<(f32, f32, f32, f32, Option<u32>)> {
    plan.rects
        .iter()
        .filter_map(|r| match r.kind {
            RectKind::Ruler { color } => Some((r.x, r.y, r.w, r.h, color)),
            _ => None,
        })
        .collect()
}

fn xs(plan: &RenderPlan) -> Vec<f32> {
    rulers(plan).iter().map(|r| r.0).collect()
}

fn near(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len(), "{a:?} against {b:?}");
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() < 1e-3, "{a:?} against {b:?}");
    }
}

#[test]
fn rulers_are_one_pixel_lines_at_column_times_the_char_width() {
    let mut ed = editor("a|");
    let p = plan(&mut ed, &with_rulers(&[(10, None), (20, None)]));
    near(&xs(&p), &[66.0 + 72.0, 66.0 + 144.0]);
    for (_, y, w, h, _) in rulers(&p) {
        assert_eq!((y, w, h), (0.0, 1.0, M.height));
    }
}

#[test]
fn a_ruler_scrolls_with_the_text() {
    let mut ed = editor("a|");
    let mut state = with_rulers(&[(10, None), (20, None)]);
    state.scroll_x = 20.0;
    near(&xs(&plan(&mut ed, &state)), &[118.0, 190.0]);
}

#[test]
fn a_ruler_outside_the_text_area_is_not_planned() {
    let mut ed = editor("a|");
    // Column 100 is at 786px, past the 400px width.
    assert!(xs(&plan(&mut ed, &with_rulers(&[(100, None)]))).is_empty());
    let mut state = with_rulers(&[(80, None), (5, None)]);
    state.scroll_x = 500.0;
    near(&xs(&plan(&mut ed, &state)), &[66.0 + 576.0 - 500.0]);
}

#[test]
fn a_ruler_keeps_its_own_colour() {
    let mut ed = editor("a|");
    let p = plan(&mut ed, &with_rulers(&[(10, Some(0xff0000ff)), (20, None)]));
    let colours: Vec<_> = rulers(&p).iter().map(|r| r.4).collect();
    assert_eq!(colours, [Some(0xff0000ff), None]);
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    let c: gpui::Rgba = style.ruler.into();
    assert_eq!(
        (c.r * 255.0).round() as u32,
        0x5a,
        "editorRuler.foreground is #5a5a5a"
    );
    let own = style
        .rect_color(
            RectKind::Ruler {
                color: Some(0xff0000ff),
            },
            true,
        )
        .map(|c| gpui::Rgba::from(c).r);
    assert_eq!(own, Some(1.0));
    assert_eq!(
        style.rect_color(RectKind::Ruler { color: None }, true),
        Some(style.ruler)
    );
}

#[test]
fn ruler_marks_parse_colours_and_drop_the_bad_ones() {
    let marks = ruler_marks(&[
        Ruler {
            column: 50,
            color: None,
        },
        Ruler {
            column: 72,
            color: Some("#00ff00".into()),
        },
        Ruler {
            column: 80,
            color: Some("not a colour".into()),
        },
    ]);
    let got: Vec<_> = marks.iter().map(|m| (m.column, m.color)).collect();
    assert_eq!(got, [(50, None), (72, Some(0x00ff00ff)), (80, None)]);
}

#[test]
fn there_are_no_rulers_by_default() {
    let mut ed = editor("a|");
    assert!(rulers(&plan(&mut ed, &ViewState::default())).is_empty());
    assert!(rulers(&plan(&mut ed, &focused())).is_empty());
}

#[test]
fn rulers_sit_over_the_line_highlight_and_under_the_cursor() {
    let mut ed = editor("a|");
    let p = plan(&mut ed, &with_rulers(&[(10, None)]));
    let at = |pred: &dyn Fn(RectKind) -> bool| p.rects.iter().position(|r| pred(r.kind));
    let ruler = at(&|k| matches!(k, RectKind::Ruler { .. })).expect("a ruler");
    let line = p
        .rects
        .iter()
        .rposition(|r| r.kind == RectKind::CurrentLine)
        .expect("the current line");
    let cursor = at(&|k| k == RectKind::Cursor).expect("the cursor");
    assert!(line < ruler && ruler < cursor);
}
