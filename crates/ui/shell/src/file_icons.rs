//! File icons from the bundled Seti icon theme (`workbench.iconTheme` `vs-seti`), drawn with
//! its font like VS Code: a 16pt-wide slot with 6pt after it, the glyph at 150% of the label
//! size, colored by the theme (or the label color).
use crate::{globals::ThemeExt, theme_ext::hsla_of};
use gpui::{App, Div, Global, Hsla, div, prelude::*, px};
use nv_icon_theme::{IconTheme, SETI_FONT_FAMILY};
use std::path::Path;

/// `.monaco-icon-label::before`: 16px wide, `padding-right: 6px`.
pub const FILE_ICON_WIDTH: f32 = 16.;
pub const FILE_ICON_GAP: f32 = 6.;

/// The file icon theme in use (`workbench.iconTheme`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconThemeChoice {
    /// No theme: files have no icons (`"workbench.iconTheme": null`).
    None,
    /// The bundled Seti theme, `vs-seti`.
    Seti,
    /// `vs-minimal`: one plain document icon for every file (drawn with the codicon font; the
    /// bundle's own images are SVG files).
    Minimal,
}

impl IconThemeChoice {
    /// The `workbench.iconTheme` value that picks this theme.
    pub fn setting(self) -> Option<&'static str> {
        match self {
            IconThemeChoice::None => None,
            IconThemeChoice::Seti => Some(SETI_ID),
            IconThemeChoice::Minimal => Some(MINIMAL_ID),
        }
    }
}

/// `vs-seti`, VS Code's default file icon theme.
pub const SETI_ID: &str = "vs-seti";
/// `vs-minimal`, from the `theme-defaults` extension.
pub const MINIMAL_ID: &str = "vs-minimal";

struct IconThemeGlobal(IconThemeChoice);
impl Global for IconThemeGlobal {}

pub fn active_icon_theme(cx: &App) -> IconThemeChoice {
    cx.try_global::<IconThemeGlobal>()
        .map_or(IconThemeChoice::Seti, |g| g.0)
}

/// The theme a `workbench.iconTheme` value names: `null` is none, and an id no theme here has
/// is the default.
pub fn icon_theme_of(setting: Option<&str>) -> IconThemeChoice {
    match setting {
        None => IconThemeChoice::None,
        Some(MINIMAL_ID) => IconThemeChoice::Minimal,
        Some(_) => IconThemeChoice::Seti,
    }
}

/// Show files with `choice`'s icons, in every window.
pub fn set_icon_theme(cx: &mut App, choice: IconThemeChoice) {
    if active_icon_theme(cx) == choice {
        return;
    }
    cx.set_global(IconThemeGlobal(choice));
    crate::settings::for_each_workbench(cx, |_, _, cx| cx.notify());
}

pub fn apply_icon_theme_setting(cx: &mut App, setting: Option<&str>) {
    set_icon_theme(cx, icon_theme_of(setting));
}

/// The glyph the active icon theme has for `path`, and its own color (`None`: the label's).
pub fn icon_for(path: &Path, cx: &App) -> Option<(char, Option<nv_theme::Rgba>)> {
    match active_icon_theme(cx) {
        IconThemeChoice::None => None,
        IconThemeChoice::Seti => {
            let icon = IconTheme::seti().icon_for_path(path, cx.theme().kind.is_light())?;
            Some((icon.character, icon.color))
        }
        IconThemeChoice::Minimal => Some((nv_icons::Icon::File.glyph(), None)),
    }
}

impl crate::workbench::Workbench {
    /// The icon theme this window's settings name.
    pub(crate) fn apply_icon_theme_setting(&self, cx: &mut App) {
        apply_icon_theme_setting(cx, self.settings.settings().workbench.icon_theme.as_deref());
    }
}

/// The icon slot for `path` in a row whose label is `label_size` points. Without an icon
/// theme there is no slot at all.
pub fn file_icon(path: &Path, label_size: f32, label_fg: Hsla, cx: &App) -> Div {
    if active_icon_theme(cx) == IconThemeChoice::None {
        return div();
    }
    let light = cx.theme().kind.is_light();
    let slot = div()
        .flex_none()
        .w(px(FILE_ICON_WIDTH))
        .mr(px(FILE_ICON_GAP))
        .h_full()
        .flex()
        .items_center()
        .justify_center();
    if active_icon_theme(cx) == IconThemeChoice::Minimal {
        return slot.child(nv_icons::icon(
            nv_icons::Icon::File,
            px(FILE_ICON_WIDTH),
            label_fg,
        ));
    }
    let Some(icon) = IconTheme::seti().icon_for_path(path, light) else {
        return slot;
    };
    let size = label_size * IconTheme::seti().font_size_percent / 100.;
    slot.font_family(SETI_FONT_FAMILY)
        .text_size(px(size))
        .text_color(icon.color.map(hsla_of).unwrap_or(label_fg))
        .child(icon.character.to_string())
}

/// [`pane_icon`] with a picture of an extension.
pub(crate) fn picture_slot(picture: &crate::extension_points::Picture, fg: Hsla, cx: &App) -> Div {
    div()
        .debug_selector(|| "tab-picture".into())
        .flex_none()
        .w(px(FILE_ICON_WIDTH))
        .mr(px(FILE_ICON_GAP))
        .h_full()
        .flex()
        .items_center()
        .child(crate::extension_trees::picture(picture, 16., fg, cx))
}

/// The icon slot of a pane tab: its codicon (the Workspace Trust editor's is the shield) in
/// the width a file icon has.
pub fn pane_icon(kind: &crate::documents::PaneKind, _label_size: f32, fg: Hsla) -> Div {
    let glyph = match kind {
        crate::documents::PaneKind::WorkspaceTrust => nv_icons::Icon::Shield,
        crate::documents::PaneKind::Settings => nv_icons::Icon::SettingsGear,
        crate::documents::PaneKind::Keybindings => nv_icons::Icon::RecordKeys,
        crate::documents::PaneKind::Welcome => nv_icons::Icon::Info,
        crate::documents::PaneKind::Git => nv_icons::Icon::GitBranch,
        crate::documents::PaneKind::Page(_) | crate::documents::PaneKind::Extension(_) => {
            nv_icons::Icon::Extensions
        }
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
