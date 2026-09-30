//! Editor colours from the theme: focused and unfocused selection and current line.
use gpui::{Hsla, Rgba};
use nv_editor_view::{EditorStyle, plan::RectKind};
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
