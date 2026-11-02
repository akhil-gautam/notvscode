//! `editor.renderLineHighlight` and `renderLineHighlightOnlyWhenFocus` (`$zt`, `jzt`, `Qzt`).
//! Metrics match the test platform: 18px rows, text at 66.
#![allow(clippy::single_range_in_vec_init)]
use nv_display::{WordBreak, WrapIndent, WrapSpec};
use nv_editor::{
    Editor, EditorOptions,
    testing::{editor, editor_with},
};
use nv_editor_view::{
    EditorStyle,
    plan::{Metrics, MonoMeasure, RectKind, RenderPlan, ViewState, build_plan, visible_rows},
    style::line_highlight_border_width,
};
use nv_settings::RenderLineHighlight as Mode;
use nv_theme::{RegistryType, Theme};

const M: Metrics = Metrics {
    line_height: 18.0,
    digit_width: 7.2,
    width: 400.0,
    height: 180.0,
    cursor_width: 2.0,
    minimap_width: 0.0,
    minimap_left: false,
    folding: true,
    glyph_margin: true,
    line_numbers: true,
    line_decorations: 10.0,
};

fn state(mode: Mode) -> ViewState {
    ViewState {
        focused: true,
        cursor_visible: true,
        line_highlight: mode,
        ..ViewState::default()
    }
}

fn plan(ed: &mut Editor, state: &ViewState) -> RenderPlan {
    let rows = visible_rows(ed.scroll_row(), &M, ed.display_row_count());
    let lines = ed.display_lines(rows);
    build_plan(ed, &lines, &M, &MonoMeasure(7.2), state)
}

fn of(p: &RenderPlan, kind: RectKind) -> Vec<(f32, f32, f32, f32)> {
    p.rects
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| (r.x, r.y, r.w, r.h))
        .collect()
}

#[test]
fn line_mode_paints_the_content_only() {
    let p = plan(&mut editor("a\nb|"), &state(Mode::Line));
    let line = of(&p, RectKind::CurrentLine);
    assert_eq!(line.len(), 1);
    assert_eq!((line[0].0, line[0].1), (66.0, 18.0));
    assert!(of(&p, RectKind::CurrentLineMargin).is_empty());
}

#[test]
fn gutter_mode_paints_the_margin_only_and_keeps_it_with_a_selection() {
    let p = plan(&mut editor("a\nb|"), &state(Mode::Gutter));
    assert_eq!(
        of(&p, RectKind::CurrentLineMargin),
        [(0.0, 18.0, 66.0, 18.0)]
    );
    assert!(of(&p, RectKind::CurrentLine).is_empty());
    let p = plan(&mut editor("«ab»c"), &state(Mode::Gutter));
    assert_eq!(of(&p, RectKind::CurrentLineMargin).len(), 1);
}

#[test]
fn all_paints_both_and_none_paints_neither() {
    let p = plan(&mut editor("a\nb|"), &state(Mode::All));
    assert_eq!(of(&p, RectKind::CurrentLine).len(), 1);
    assert_eq!(of(&p, RectKind::CurrentLineMargin).len(), 1);
    let p = plan(&mut editor("a\nb|"), &state(Mode::None));
    assert!(of(&p, RectKind::CurrentLine).is_empty());
    assert!(of(&p, RectKind::CurrentLineMargin).is_empty());
}

#[test]
fn only_when_focus_hides_both_while_unfocused() {
    let mut s = state(Mode::All);
    s.line_highlight_only_when_focus = true;
    s.focused = false;
    let p = plan(&mut editor("a\nb|"), &s);
    assert!(of(&p, RectKind::CurrentLine).is_empty());
    assert!(of(&p, RectKind::CurrentLineMargin).is_empty());
    s.focused = true;
    let p = plan(&mut editor("a\nb|"), &s);
    assert_eq!(of(&p, RectKind::CurrentLine).len(), 1);
    assert_eq!(of(&p, RectKind::CurrentLineMargin).len(), 1);
    // Without the option an unfocused editor keeps its highlight.
    s.line_highlight_only_when_focus = false;
    s.focused = false;
    assert_eq!(
        of(&plan(&mut editor("a\nb|"), &s), RectKind::CurrentLine).len(),
        1
    );
}

#[test]
fn a_selection_hides_the_content_highlight_but_not_the_margin_in_all_mode() {
    let p = plan(&mut editor("«ab»c"), &state(Mode::All));
    assert!(of(&p, RectKind::CurrentLine).is_empty());
    assert_eq!(of(&p, RectKind::CurrentLineMargin).len(), 1);
}

fn wrapped() -> Editor {
    // `aaaa bbbb cccc` wraps at 5 into three rows; the cursor is on the middle one.
    let mut ed = editor_with("aaaa bb|bb cccc\nxy", None, EditorOptions::default());
    ed.set_wrap(Some(WrapSpec {
        column: 5,
        indent: WrapIndent::None,
        word_break: WordBreak::Normal,
        tab_size: 4,
    }));
    ed
}

#[test]
fn wrapped_lines_highlight_every_row_of_the_line_and_only_the_cursor_row_gets_the_border() {
    let mut s = state(Mode::Line);
    s.viewport_wrapping = true;
    s.line_highlight_border = true;
    let p = plan(&mut wrapped(), &s);
    let ys: Vec<f32> = of(&p, RectKind::CurrentLine).iter().map(|r| r.1).collect();
    assert_eq!(ys, [0.0, 18.0, 36.0]);
    let border = of(
        &p,
        RectKind::CurrentLineBorder {
            margin: false,
            no_right: false,
        },
    );
    assert_eq!(border.len(), 1);
    assert_eq!(border[0].1, 18.0);
    // `isViewportWrapping` false (a fixed wrapping column): only the cursor's row.
    s.viewport_wrapping = false;
    let p = plan(&mut wrapped(), &s);
    assert_eq!(of(&p, RectKind::CurrentLine).len(), 1);
}

#[test]
fn several_cursors_highlight_each_row_once() {
    let mut s = state(Mode::Line);
    s.line_highlight_border = true;
    let p = plan(&mut editor("a|\nb|\nc||"), &s);
    let ys: Vec<f32> = of(&p, RectKind::CurrentLine).iter().map(|r| r.1).collect();
    assert_eq!(ys, [0.0, 18.0, 36.0]);
    // Two cursors on one row: one highlight.
    let p = plan(&mut editor("a|b|\nc"), &s);
    assert_eq!(of(&p, RectKind::CurrentLine).len(), 1);
    assert_eq!(
        of(
            &p,
            RectKind::CurrentLineBorder {
                margin: false,
                no_right: false
            }
        )
        .len(),
        1
    );
}

#[test]
fn the_border_follows_the_theme_rules() {
    let rgba = |c: gpui::Hsla| {
        let c: gpui::Rgba = c.into();
        let b = |v: f32| (v * 255.0).round() as u32;
        b(c.r) << 24 | b(c.g) << 16 | b(c.b) << 8 | b(c.a)
    };
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    assert_eq!(style.line_highlight_border.map(rgba), Some(0x282828ff));
    let theme = |colors: &str| {
        let json = format!(r##"{{ "type": "dark", "colors": {{ {colors} }} }}"##);
        EditorStyle::from_theme(&Theme::from_json("t", &json, &|_| None).expect("theme"))
    };
    assert_eq!(
        theme(r##""editor.lineHighlightBackground": "#2a2d2e""##).line_highlight_border,
        None
    );
    assert!(
        theme(r##""editor.lineHighlightBackground": "#2a2d2e", "editor.lineHighlightBorder": "#445566""##)
            .line_highlight_border
            .is_some()
    );
    assert!(
        theme(r##""editor.lineHighlightBackground": "#00000000""##)
            .line_highlight_border
            .is_some()
    );
    // The frame is a rect at the row.
    let mut s = state(Mode::Line);
    s.line_highlight_border = true;
    let p = plan(&mut editor("a\nb|"), &s);
    assert_eq!(
        of(
            &p,
            RectKind::CurrentLineBorder {
                margin: false,
                no_right: false
            }
        )[0]
        .0,
        66.0
    );
    let b = of(
        &p,
        RectKind::CurrentLineBorder {
            margin: false,
            no_right: false,
        },
    )[0];
    assert_eq!((b.1, b.3), (18.0, 18.0));
    // Without a theme border nothing is planned.
    s.line_highlight_border = false;
    let p = plan(&mut editor("a\nb|"), &s);
    assert!(
        of(
            &p,
            RectKind::CurrentLineBorder {
                margin: false,
                no_right: false
            }
        )
        .is_empty()
    );
}

#[test]
fn high_contrast_themes_use_a_one_pixel_border() {
    assert_eq!(line_highlight_border_width(RegistryType::HcDark), 1.0);
    assert_eq!(line_highlight_border_width(RegistryType::HcLight), 1.0);
    assert_eq!(line_highlight_border_width(RegistryType::Dark), 2.0);
    assert_eq!(line_highlight_border_width(RegistryType::Light), 2.0);
    let style = EditorStyle::from_theme(&Theme::dark_modern());
    assert_eq!(style.line_highlight_border_width, 2.0);
}

#[test]
fn the_margin_border_is_drawn_when_the_margin_is_highlighted_and_has_no_right_edge_beside_the_content()
 {
    let margin = |no_right| RectKind::CurrentLineBorder {
        margin: true,
        no_right,
    };
    let mut s = state(Mode::Gutter);
    s.line_highlight_border = true;
    let p = plan(&mut editor("a|"), &s);
    assert_eq!(of(&p, margin(false)), [(0.0, 0.0, 66.0, 18.0)]);
    s.line_highlight = Mode::All;
    let p = plan(&mut editor("a|"), &s);
    assert_eq!(of(&p, margin(true)).len(), 1);
    assert!(of(&p, margin(false)).is_empty());
    s.line_highlight = Mode::Line;
    let p = plan(&mut editor("a|"), &s);
    assert!(of(&p, margin(true)).is_empty() && of(&p, margin(false)).is_empty());
}

#[test]
fn the_border_scrolls_with_the_text() {
    let mut s = state(Mode::Line);
    s.line_highlight_border = true;
    s.scroll_x = 20.0;
    let p = plan(&mut editor("a|"), &s);
    let b = of(
        &p,
        RectKind::CurrentLineBorder {
            margin: false,
            no_right: false,
        },
    )[0];
    assert_eq!(b.0, 46.0);
    assert!(b.2 >= M.width - 66.0);
}

#[test]
fn colours_use_the_focused_or_the_inactive_background() {
    let theme = Theme::from_json(
        "t",
        r##"{ "type": "dark", "colors": { "editor.lineHighlightBackground": "#2a2d2e", "editor.inactiveLineHighlightBackground": "#101112" } }"##,
        &|_| None,
    )
    .expect("theme");
    let style = EditorStyle::from_theme(&theme);
    assert_eq!(
        style.rect_color(RectKind::CurrentLine, true),
        style.line_highlight
    );
    assert_eq!(
        style.rect_color(RectKind::CurrentLineMargin, true),
        style.line_highlight
    );
    assert_eq!(
        style.rect_color(RectKind::CurrentLine, false),
        style.inactive_line_highlight
    );
    assert_eq!(
        style.rect_color(RectKind::CurrentLineMargin, false),
        style.inactive_line_highlight
    );
    assert_ne!(style.line_highlight, style.inactive_line_highlight);
}
