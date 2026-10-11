//! The key caps of a Command Palette row (`.monaco-keybinding-key`): VS Code's colours, and in
//! a hovered or focused row no fill and the row border.
use gpui::{Hsla, hsla};
use nv_palette::{KeybindingLabelStyle, keycap_paint};

fn style(hc: Option<Hsla>) -> KeybindingLabelStyle {
    KeybindingLabelStyle {
        background: hsla(0.1, 0.2, 0.3, 1.),
        foreground: hsla(0.2, 0.3, 0.4, 1.),
        border: hsla(0.3, 0.4, 0.5, 1.),
        bottom_border: hsla(0.4, 0.5, 0.6, 1.),
        row_border_hc: hc,
    }
}

const ROW_TEXT: Hsla = Hsla {
    h: 0.5,
    s: 0.6,
    l: 0.7,
    a: 1.,
};

#[test]
fn an_unhovered_row_keeps_the_keybinding_label_colours() {
    let st = style(None);
    let p = keycap_paint(&st, ROW_TEXT, false);
    assert_eq!(p.background, Some(st.background));
    assert_eq!(p.border, st.border);
    assert_eq!(p.bottom_border, st.bottom_border);
    assert_eq!(p.foreground, Some(st.foreground));
}

#[test]
fn a_hovered_row_draws_keycaps_like_the_focused_row() {
    // The same paint for both: hover and focus are one rule in VS Code's CSS. No fill, and a
    // border of the row's text colour at 30%.
    let st = style(None);
    let p = keycap_paint(&st, ROW_TEXT, true);
    assert_eq!(p.background, None);
    assert_eq!(p.foreground, None);
    assert_eq!(p.border, Hsla { a: 0.3, ..ROW_TEXT });
    assert_eq!(p.bottom_border, p.border);
    // A translucent text colour keeps its share: 30% of its alpha.
    let faded = Hsla { a: 0.5, ..ROW_TEXT };
    assert!((keycap_paint(&st, faded, true).border.a - 0.15).abs() < 1e-6);
}

#[test]
fn high_contrast_hovered_or_focused_rows_use_the_widget_shadow_border() {
    let shadow = hsla(0.9, 0.9, 0.9, 1.);
    let st = style(Some(shadow));
    let p = keycap_paint(&st, ROW_TEXT, true);
    assert_eq!(p.border, shadow);
    assert_eq!(p.bottom_border, shadow);
    assert_eq!(p.background, None);
    // Not in an unhovered row.
    assert_eq!(keycap_paint(&st, ROW_TEXT, false).border, st.border);
}

#[test]
fn the_aria_label_joins_label_and_keybinding() {
    let mut item = nv_palette::QuickPickItem::new("View: Toggle Panel Visibility");
    assert_eq!(item.aria_label(), "View: Toggle Panel Visibility");
    item.keybinding = Some("⌘J".into());
    assert_eq!(item.aria_label(), "View: Toggle Panel Visibility, ⌘J");
}
