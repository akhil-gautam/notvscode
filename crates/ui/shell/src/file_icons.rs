//! File icons from the bundled Seti icon theme (`workbench.iconTheme` `vs-seti`), drawn with
//! its font like VS Code: a 16pt-wide slot with 6pt after it, the glyph at 150% of the label
//! size, colored by the theme (or the label color).
use crate::{globals::ThemeExt, theme_ext::hsla_of};
use gpui::{App, Div, Hsla, div, prelude::*, px};
use nv_icon_theme::{IconTheme, SETI_FONT_FAMILY};
use nv_theme::ThemeKind;
use std::path::Path;

/// `.monaco-icon-label::before`: 16px wide, `padding-right: 6px`.
pub const FILE_ICON_WIDTH: f32 = 16.;
pub const FILE_ICON_GAP: f32 = 6.;

/// The icon slot for `path` in a row whose label is `label_size` points.
pub fn file_icon(path: &Path, label_size: f32, label_fg: Hsla, cx: &App) -> Div {
    let light = cx.theme().kind == ThemeKind::Light;
    let slot = div()
        .flex_none()
        .w(px(FILE_ICON_WIDTH))
        .mr(px(FILE_ICON_GAP))
        .h_full()
        .flex()
        .items_center()
        .justify_center();
    let Some(icon) = IconTheme::seti().icon_for_path(path, light) else {
        return slot;
    };
    let size = label_size * IconTheme::seti().font_size_percent / 100.;
    slot.font_family(SETI_FONT_FAMILY)
        .text_size(px(size))
        .text_color(icon.color.map(hsla_of).unwrap_or(label_fg))
        .child(icon.character.to_string())
}

/// The icon slot of a pane tab: its codicon (the Workspace Trust editor's is the shield) in
/// the width a file icon has.
pub fn pane_icon(kind: &crate::documents::PaneKind, _label_size: f32, fg: Hsla) -> Div {
    let glyph = match kind {
        crate::documents::PaneKind::WorkspaceTrust => nv_icons::Icon::Shield,
        crate::documents::PaneKind::Settings => nv_icons::Icon::SettingsGear,
        crate::documents::PaneKind::Keybindings => nv_icons::Icon::RecordKeys,
    };
    div()
        .flex_none()
        .w(px(FILE_ICON_WIDTH))
        .mr(px(FILE_ICON_GAP))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .child(nv_icons::icon(glyph, px(FILE_ICON_WIDTH), fg))
}
