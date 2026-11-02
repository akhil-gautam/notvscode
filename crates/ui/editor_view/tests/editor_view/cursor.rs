//! Cursor styles and width (`Flt._prepareRender`). Metrics match the test platform: 7.2px per
//! char, 18px rows, text at 66; the character `c` of `ab|c` starts at round(14.4) = 14.
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::{
    EditorStyle,
    plan::{
        CursorGlyph, Metrics, MonoMeasure, RectKind, RenderPlan, ViewState, build_plan,
        line_cursor_width, visible_rows,
    },
};
use nv_settings::CursorStyle;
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

fn state(style: CursorStyle) -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        cursor_style: style,
        char_width: 7.2,
        ..ViewState::default()
    }
}

fn plan_with(ed: &mut Editor, m: &Metrics, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), m, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, m, &MonoMeasure(7.2), state)
}

fn boxes(p: &RenderPlan, kind: RectKind) -> Vec<(f32, f32, f32, f32)> {
    p.rects
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| (r.x, r.y, r.w, r.h))
        .collect()
}

fn one(p: &RenderPlan, kind: RectKind) -> (f32, f32, f32, f32) {
    let all = boxes(p, kind);
    assert_eq!(all.len(), 1, "{kind:?} in {:?}", p.rects);
    all[0]
}

fn near(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) {
    let d = [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3];
    assert!(d.iter().all(|d| d.abs() < 1e-3), "{a:?} against {b:?}");
}

fn at(marked: &str, style: CursorStyle) -> RenderPlan {
    plan_with(&mut editor(marked), &M, &state(style))
}

#[test]
fn a_line_cursor_is_two_pixels_and_starts_a_pixel_left_of_the_character() {
    near(
        one(&at("ab|c", CursorStyle::Line), RectKind::Cursor),
        (79.0, 0.0, 2.0, 18.0),
    );
    // Nothing to shift into at the left edge.
    near(
        one(&at("|abc", CursorStyle::Line), RectKind::Cursor),
        (66.0, 0.0, 2.0, 18.0),
    );
}

#[test]
fn the_cursor_width_setting_is_capped_at_the_character_width() {
    assert_eq!(line_cursor_width(0, 7.2), 2.0);
    assert_eq!(line_cursor_width(3, 7.2), 3.0);
    assert_eq!(line_cursor_width(20, 7.2), 7.2);
}

#[test]
fn a_line_cursor_wider_than_two_pixels_shows_the_character_under_it() {
    let wide = Metrics {
        cursor_width: 3.0,
        ..M
    };
    let p = plan_with(&mut editor("ab|c"), &wide, &state(CursorStyle::Line));
    assert_eq!(
        p.cursor_glyphs,
        [CursorGlyph {
            row: 0,
            x: 80.0,
            y: 0.0,
            text: "c".into()
        }]
    );
    near(one(&p, RectKind::Cursor), (79.0, 0.0, 3.0, 18.0));
    assert!(at("ab|c", CursorStyle::Line).cursor_glyphs.is_empty());
}

#[test]
fn line_thin_is_one_pixel_wide_without_a_shift() {
    near(
        one(&at("ab|c", CursorStyle::LineThin), RectKind::Cursor),
        (80.0, 0.0, 1.0, 18.0),
    );
}

#[test]
fn block_covers_the_character_and_shows_it() {
    let p = at("ab|c", CursorStyle::Block);
    near(one(&p, RectKind::Cursor), (80.0, 0.0, 7.2, 18.0));
    assert_eq!(p.cursor_glyphs.len(), 1);
    assert_eq!(p.cursor_glyphs[0].text, "c");
}

#[test]
fn a_block_at_the_end_of_a_line_or_on_a_tab_is_one_typical_character_wide() {
    let p = at("abc|", CursorStyle::Block);
    near(one(&p, RectKind::Cursor), (66.0 + 22.0, 0.0, 7.2, 18.0));
    assert!(p.cursor_glyphs.is_empty());
    let mut ed = editor_with(
        "|\tb",
        None,
        EditorOptions {
            tab_size: 4,
            ..EditorOptions::default()
        },
    );
    let p = plan_with(&mut ed, &M, &state(CursorStyle::Block));
    near(one(&p, RectKind::Cursor), (66.0, 0.0, 7.2, 18.0));
}

#[test]
fn underline_is_a_two_pixel_bar_at_the_bottom_of_the_character() {
    let p = at("ab|c", CursorStyle::Underline);
    near(one(&p, RectKind::Cursor), (80.0, 16.0, 7.2, 2.0));
    assert!(p.cursor_glyphs.is_empty());
}

#[test]
fn underline_thin_is_a_one_pixel_bar_at_the_very_bottom() {
    near(
        one(&at("ab|c", CursorStyle::UnderlineThin), RectKind::Cursor),
        (80.0, 17.0, 7.2, 1.0),
    );
}

#[test]
fn block_outline_is_an_unfilled_box() {
    let p = at("ab|c", CursorStyle::BlockOutline);
    assert!(boxes(&p, RectKind::Cursor).is_empty());
    near(one(&p, RectKind::CursorOutline), (80.0, 0.0, 7.2, 18.0));
}

#[test]
fn the_glyph_colour_is_the_cursor_background_or_the_inverse_of_the_foreground() {
    let rgba = |c: gpui::Hsla| {
        let c: gpui::Rgba = c.into();
        let b = |v: f32| (v * 255.0).round() as u32;
        b(c.r) << 24 | b(c.g) << 16 | b(c.b) << 8 | b(c.a)
    };
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    assert_eq!(rgba(style.cursor_text), 0x515052ff);
    let theme = Theme::from_json(
        "cursor",
        r##"{ "type": "dark", "colors": { "editorCursor.background": "#101010" } }"##,
        &|_| None,
    )
    .expect("theme");
    assert_eq!(
        rgba(EditorStyle::from_theme(&theme).cursor_text),
        0x101010ff
    );
}

#[test]
fn a_blinking_off_phase_hides_every_style() {
    for style in [
        CursorStyle::Line,
        CursorStyle::LineThin,
        CursorStyle::Block,
        CursorStyle::Underline,
        CursorStyle::UnderlineThin,
        CursorStyle::BlockOutline,
    ] {
        let mut s = state(style);
        s.cursor_visible = false;
        let wide = Metrics {
            cursor_width: 3.0,
            ..M
        };
        let p = plan_with(&mut editor("ab|c"), &wide, &s);
        assert!(
            p.rects
                .iter()
                .all(|r| !matches!(r.kind, RectKind::Cursor | RectKind::CursorOutline)),
            "{style:?}"
        );
        assert!(p.cursor_glyphs.is_empty(), "{style:?}");
    }
}

#[test]
fn a_block_over_a_wrapped_row_end_is_measured_on_its_row() {
    let mut ed = editor_with("|aaaa bbbb", None, EditorOptions::default());
    ed.set_wrap(Some(WrapSpec {
        column: 5,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }));
    let p = plan_with(&mut ed, &M, &state(CursorStyle::Block));
    near(one(&p, RectKind::Cursor), (66.0, 0.0, 7.2, 18.0));
    assert_eq!(p.cursor_glyphs[0].text, "a");
}
