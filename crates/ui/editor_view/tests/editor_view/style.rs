//! Editor colours from the theme: focused and unfocused selection and current line.
use gpui::{Hsla, Rgba};
use nv_editor_view::{
    EditorStyle,
    plan::{LineKind, QuickDiffKind, RectKind, TextKind},
};
use nv_theme::Theme;

fn hex(rgba: u32) -> Hsla {
    Hsla::from(Rgba {
        r: (rgba >> 24) as f32 / 255.0,
        g: ((rgba >> 16) & 0xff) as f32 / 255.0,
        b: ((rgba >> 8) & 0xff) as f32 / 255.0,
        a: (rgba & 0xff) as f32 / 255.0,
    })
}

#[test]
fn unfocused_editors_use_the_inactive_selection_and_line_highlight() {
    // Dark 2026: `editor.selectionBackground` #276782dd, `editor.inactiveSelectionBackground`
    // #27678260, `editor.lineHighlightBackground` and `editor.inactiveLineHighlightBackground`
    // both #242526 (VS Code `.monaco-editor .selected-text` / `.focused .selected-text` and the
    // `.current-line` rules).
    let style = EditorStyle::from_theme(&Theme::dark_2026());
    assert_eq!(
        style.rect_color(RectKind::Selection, true),
        Some(hex(0x276782dd))
    );
    assert_eq!(
        style.rect_color(RectKind::Selection, false),
        Some(hex(0x27678260))
    );
    assert_eq!(
        style.rect_color(RectKind::CurrentLine, true),
        Some(hex(0x242526ff))
    );
    assert_eq!(
        style.rect_color(RectKind::CurrentLine, false),
        Some(hex(0x242526ff))
    );
    // The joining piece is editor background (`.monaco-editor-background`).
    assert_eq!(
        style.rect_color(RectKind::SelectionCutout, false),
        Some(style.background)
    );
    assert_eq!(style.background, hex(0x121314ff));
}

#[test]
fn quick_diff_and_diff_editor_colours_come_from_the_theme() {
    let style = EditorStyle::from_theme(&Theme::dark_2026());
    let mark = |kind, secondary| style.rect_color(RectKind::QuickDiff { kind, secondary }, true);
    assert_eq!(mark(QuickDiffKind::Added, false), Some(hex(0x72c892ff)));
    assert_eq!(mark(QuickDiffKind::Modified, true), Some(hex(0x003c6aff)));
    assert_eq!(mark(QuickDiffKind::Deleted, false), Some(hex(0xf28772ff)));
    assert_eq!(
        style.rect_color(RectKind::Line(LineKind::Inserted), false),
        Some(hex(0x347d3926))
    );
    assert_eq!(
        style.rect_color(RectKind::Line(LineKind::Padding), false),
        Some(hex(0xcccccc33))
    );
    assert_eq!(
        style.rect_color(RectKind::Text(TextKind::Removed), false),
        Some(hex(0xf470674d))
    );
}

#[test]
fn the_minimap_fill_is_its_theme_colour_else_the_editor_background() {
    // `_getMinimapBackground`: `minimap.background`, else the editor's background.
    let editor = EditorStyle::from_theme(&Theme::dark_2026());
    let mm = editor.minimap.clone().expect("a minimap");
    assert_eq!(mm.background, None);
    assert_eq!(mm.fill(editor.background), editor.background);
    let tinted = nv_editor_view::MinimapStyle {
        background: Some(gpui::hsla(0.5, 0.5, 0.5, 1.0)),
        ..mm
    };
    assert_eq!(
        tinted.fill(editor.background),
        gpui::hsla(0.5, 0.5, 0.5, 1.0)
    );
}

#[test]
fn the_current_find_match_border_comes_from_editor_find_match_border() {
    let hex_of = |c: Hsla| {
        let c = Rgba::from(c);
        nv_theme::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
        .to_hex()
    };
    let dark = EditorStyle::from_theme(&Theme::dark_2026());
    assert_eq!(
        dark.find.match_border.map(hex_of).as_deref(),
        Some("#3994bc")
    );
    let modern = EditorStyle::from_theme(&Theme::dark_modern());
    assert_eq!(modern.find.match_border, None);
    let hc = EditorStyle::from_theme(&Theme::builtin("Default High Contrast").unwrap());
    assert_eq!(hc.find.match_border.map(hex_of).as_deref(), Some("#f38518"));
}

#[test]
fn high_contrast_find_colours_follow_vs_code_1_151_1() {
    let hex_of = |c: Hsla| {
        let c = Rgba::from(c);
        nv_theme::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
        .to_hex()
    };
    let dark = EditorStyle::from_theme(&Theme::builtin("Default High Contrast").unwrap());
    assert_eq!(hex_of(dark.find.match_background), "#914f0e");
    assert_eq!(hex_of(dark.find.match_highlight), "#f3851859");
    assert_eq!(
        dark.find.match_foreground.map(hex_of).as_deref(),
        Some("#ffffff")
    );
    assert_eq!(
        dark.find.match_highlight_foreground.map(hex_of).as_deref(),
        Some("#ffffff")
    );

    let light = EditorStyle::from_theme(&Theme::builtin("Default High Contrast Light").unwrap());
    assert_eq!(hex_of(light.find.match_background), "#4f98d1");
    assert_eq!(hex_of(light.find.match_highlight), "#006bbd59");
    assert_eq!(
        light.find.match_foreground.map(hex_of).as_deref(),
        Some("#000000")
    );
    assert_eq!(
        light.find.match_highlight_foreground.map(hex_of).as_deref(),
        Some("#000000")
    );

    // Dark and light themes keep null foreground defaults and their own backgrounds.
    let d26 = EditorStyle::from_theme(&Theme::dark_2026());
    assert_eq!(d26.find.match_foreground, None);
    assert_eq!(d26.find.match_highlight_foreground, None);
    assert_eq!(hex_of(d26.find.match_background), "#27678290");
    assert_eq!(hex_of(d26.find.match_highlight), "#27678280");
}

#[test]
fn the_minimap_find_marker_uses_the_1_151_1_default() {
    let hex_of = |c: Hsla| {
        let c = Rgba::from(c);
        nv_theme::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
        .to_hex()
    };
    let mm_find = |t: Theme| {
        let mm = EditorStyle::from_theme(&t).minimap.expect("minimap");
        hex_of(mm.find)
    };
    assert_eq!(mm_find(Theme::dark_2026()), "#3a94bccc");
    assert_eq!(mm_find(Theme::light_2026()), "#0069cccc");
}
