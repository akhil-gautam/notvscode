//! Which color theme a window shows, and how it gets it.
//!
//! The theme is the application's (every window is drawn with one), but the setting that
//! names it is each window's: `workbench.colorTheme`, or, while `window.autoDetectColorScheme`
//! is on, the preferred theme of the system's color mode. The window that is active decides, so
//! activating a window whose workspace sets another theme switches to it.
//!
//! A value names an embedded theme (by id or label), a user theme (by the label in the themes
//! folder, or by an absolute or `~/` path to a theme file). A path in the workspace's
//! `settings.json` is ignored: a repository must not make the app read a file it names.
use crate::{
    globals::ThemeExt,
    settings,
    workbench::{MessageSource, Workbench},
};
use gpui::{App, Context, Global, WindowAppearance};
use nv_settings::SettingsStore;
use nv_theme::ThemeFile;
use std::path::{Path, PathBuf};

pub const COLOR_THEME: &str = "workbench.colorTheme";
pub const AUTO_DETECT: &str = "window.autoDetectColorScheme";
pub const AUTO_DETECT_HIGH_CONTRAST: &str = "window.autoDetectHighContrast";
pub const PREFERRED_DARK: &str = "workbench.preferredDarkColorTheme";
pub const PREFERRED_LIGHT: &str = "workbench.preferredLightColorTheme";
pub const PREFERRED_HIGH_CONTRAST: &str = "workbench.preferredHighContrastColorTheme";
pub const PREFERRED_HIGH_CONTRAST_LIGHT: &str = "workbench.preferredHighContrastLightColorTheme";

/// The bundle's nls strings, verbatim.
pub mod strings {
    pub const PLACEHOLDER_DISABLED: &str = "Select Color Theme (detect system color mode disabled)";
    pub const PLACEHOLDER_DARK: &str = "Select Color Theme for System Dark Mode";
    pub const PLACEHOLDER_LIGHT: &str = "Select Color Theme for System Light Mode";
    pub const PLACEHOLDER_HIGH_CONTRAST_DARK: &str =
        "Select Color Theme for High Contrast Dark Mode";
    pub const PLACEHOLDER_HIGH_CONTRAST_LIGHT: &str =
        "Select Color Theme for High Contrast Light Mode";
    pub const LIGHT_THEMES: &str = "light themes";
    pub const DARK_THEMES: &str = "dark themes";
    pub const HIGH_CONTRAST_THEMES: &str = "high contrast themes";
    pub const OUR_DAY_THEMES: &str = "notvscode day themes";
    pub const OUR_NIGHT_THEMES: &str = "notvscode night themes";
    pub const DETECT_DISABLED: &str = "Detect system color mode disabled. Click to configure.";
    pub const DETECT_ENABLED: &str = "Detect system color mode enabled. Click to configure.";
    pub const TOGGLE_TITLE: &str = "Toggle between Light/Dark Themes";

    /// `{0}` is the setting id.
    pub const OPEN_SETTINGS: &str = "Open Settings";

    pub fn cannot_toggle(setting: &str) -> String {
        format!(
            "Cannot toggle between light and dark themes when `{setting}` is enabled in settings."
        )
    }
}

/// The color mode the system is in, for tests to drive: the window's own appearance is read
/// from the platform, which a test cannot change.
#[derive(Clone, Copy, Default)]
struct AppearanceOverride(Option<WindowAppearance>);
impl Global for AppearanceOverride {}

/// The appearance a window reports, unless a test set one.
pub fn appearance_of(window: &gpui::Window, cx: &App) -> WindowAppearance {
    cx.try_global::<AppearanceOverride>()
        .and_then(|o| o.0)
        .unwrap_or_else(|| window.appearance())
}

/// Pretend the system changed to `appearance` (`None`: follow the platform again). For tests.
#[doc(hidden)]
pub fn simulate_appearance(cx: &mut App, appearance: Option<WindowAppearance>) {
    cx.set_global(AppearanceOverride(appearance));
    settings::for_each_workbench(cx, |wb, window, cx| wb.appearance_changed(window, cx));
}

pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// A setting's string value: the merged one, whose defaults layer has every key read here
/// (`defaults.json`). Never the settings schema: that is the Settings editor's, and parsing it
/// would keep about 1 MB resident from the first frame.
pub fn string_setting(store: &SettingsStore, key: &str) -> String {
    debug_assert!(store.default_value(key).is_some(), "{key} has no default");
    store
        .value(key)
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn bool_setting(store: &SettingsStore, key: &str) -> bool {
    debug_assert!(store.default_value(key).is_some(), "{key} has no default");
    store.value(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Which setting names the theme now, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    pub key: &'static str,
    pub value: String,
}

/// `workbench.colorTheme`, or the preferred theme of the system's color mode while
/// `window.autoDetectColorScheme` is on. (The OS high contrast setting is not read, so the
/// high contrast preferences are only reachable through the picker.)
pub fn effective(store: &SettingsStore, appearance: WindowAppearance) -> Effective {
    let key = if bool_setting(store, AUTO_DETECT) {
        if is_dark(appearance) {
            PREFERRED_DARK
        } else {
            PREFERRED_LIGHT
        }
    } else {
        COLOR_THEME
    };
    let mut value = string_setting(store, key);
    // A workspace file does not get to name a file.
    if looks_like_path(&value) && store.workspace_file_value(key).is_some_and(|v| v == value) {
        value = store
            .user_value(key)
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|v| !looks_like_path(v) || store.workspace_file_value(key).is_none())
            .or_else(|| {
                store
                    .default_value(key)
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_default();
    }
    Effective { key, value }
}

/// The Color Theme picker's placeholder for the color mode it picks for.
pub fn placeholder(
    auto_detect: bool,
    appearance: WindowAppearance,
    high_contrast: Option<bool>,
) -> &'static str {
    match (auto_detect, high_contrast) {
        (true, Some(true)) => strings::PLACEHOLDER_HIGH_CONTRAST_LIGHT,
        (true, Some(false)) => strings::PLACEHOLDER_HIGH_CONTRAST_DARK,
        (true, None) if is_dark(appearance) => strings::PLACEHOLDER_DARK,
        (true, None) => strings::PLACEHOLDER_LIGHT,
        (false, _) => strings::PLACEHOLDER_DISABLED,
    }
}

/// Whether `value` names a file (an absolute or `~/` path) rather than a theme.
pub fn looks_like_path(value: &str) -> bool {
    value.starts_with('/') || value.starts_with("~/")
}

/// `~/` expanded.
pub fn expand_path(value: &str) -> PathBuf {
    match value.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|home| Path::new(&home).join(rest))
            .unwrap_or_else(|| PathBuf::from(value)),
        None => PathBuf::from(value),
    }
}

/// Where the theme a value names comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeSource {
    Builtin(&'static str),
    File(ThemeFile),
    /// Names nothing: the default theme is used.
    Missing,
}

pub fn source_of(value: &str, user_dir: Option<&Path>) -> ThemeSource {
    if let Some(id) = nv_theme::builtin_theme_id(value) {
        return ThemeSource::Builtin(id);
    }
    if looks_like_path(value) {
        return ThemeSource::File(ThemeFile {
            path: expand_path(value),
            variant: None,
            known_as: None,
        });
    }
    user_dir
        .map(nv_theme::list_user_themes)
        .and_then(|list| list.into_iter().find(|e| e.label == value))
        .map_or(ThemeSource::Missing, |e| ThemeSource::File(e.file()))
}

impl Workbench {
    /// Show the theme this window's settings name, when this window is the one in front (or
    /// none is). `force` reloads a theme file that has not changed on disk.
    pub(crate) fn apply_color_theme(
        &mut self,
        window: &mut gpui::Window,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if !window.is_window_active() && cx.active_window().is_some() {
            return;
        }
        self.apply_icon_theme_setting(cx);
        let eff = effective(&self.settings, appearance_of(window, cx));
        let mut source = crate::extension_data::theme_source(&eff.value, cx);
        // A theme file that no longer parses drops out of the themes list; while it is the one
        // showing, it is still the one named, so the error is shown against it.
        if source == ThemeSource::Missing
            && cx.theme().name == eff.value
            && let Some(file) =
                settings::noted_theme_file(cx).filter(|f| f.known_as.is_none() && f.path.exists())
        {
            source = ThemeSource::File(file);
        }
        match source {
            ThemeSource::Builtin(id) => {
                self.clear_message(&MessageSource::ColorTheme);
                settings::watch_theme_file(cx, None);
                settings::forget_theme_file(cx);
                settings::set_theme_by_id(cx, id);
            }
            ThemeSource::Missing => {
                tracing::warn!(value = %eff.value, "unknown color theme; using the default");
                self.clear_message(&MessageSource::ColorTheme);
                settings::watch_theme_file(cx, None);
                settings::forget_theme_file(cx);
                settings::set_theme_by_id(cx, nv_theme::DEFAULT_THEME_ID);
            }
            ThemeSource::File(file) => {
                if !force && settings::theme_file_unchanged(cx, &file) {
                    return;
                }
                match nv_theme::load_theme_file(&file) {
                    Ok(theme) => {
                        self.clear_message(&MessageSource::ColorTheme);
                        settings::watch_theme_file(cx, Some(&file.path));
                        settings::note_theme_file(cx, &file);
                        settings::force_theme(cx, std::sync::Arc::new(theme));
                    }
                    // The theme that was showing stays.
                    Err(err) => {
                        settings::watch_theme_file(cx, Some(&file.path));
                        settings::note_theme_file(cx, &file);
                        self.show_keyed_error(
                            &MessageSource::ColorTheme,
                            format!(
                                "Unable to load the color theme '{}': {err}",
                                crate::folder::tildify(&file.path)
                            ),
                        );
                    }
                }
            }
        }
        cx.notify();
    }

    /// The system's color mode changed: with auto-detect on, the preferred theme of the new
    /// mode.
    pub(crate) fn appearance_changed(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if bool_setting(&self.settings, AUTO_DETECT) {
            self.apply_color_theme(window, false, cx);
        }
    }

    /// `workbench.action.toggleLightDarkThemes`: the preferred theme for the other mode (light
    /// to `preferredDarkColorTheme`, dark to `preferredLightColorTheme`, high contrast light
    /// to `preferredHighContrastColorTheme`, high contrast dark to
    /// `preferredHighContrastLightColorTheme`), written only when it names an existing theme.
    /// Refused with an "Open Settings" button while auto-detect is on.
    pub fn toggle_light_dark_themes(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if bool_setting(&self.settings, AUTO_DETECT) {
            self.notify(
                nv_workspace::notifications::NotificationSpec {
                    severity: Some(nv_workspace::notifications::Severity::Info),
                    message: strings::cannot_toggle(AUTO_DETECT),
                    actions: nv_workspace::notifications::Actions {
                        primary: vec![nv_workspace::notifications::Action {
                            id: "open-settings".into(),
                            label: strings::OPEN_SETTINGS.into(),
                            command: None,
                            run: Some(nv_workspace::notifications::ActionRun::OpenUserSettings {
                                query: AUTO_DETECT.into(),
                            }),
                        }],
                        secondary: Vec::new(),
                    },
                    ..Default::default()
                },
                cx,
            );
            cx.notify();
            return;
        }
        let key = match cx.theme().kind {
            nv_theme::ThemeKind::Light => PREFERRED_DARK,
            nv_theme::ThemeKind::Dark => PREFERRED_LIGHT,
            nv_theme::ThemeKind::HighContrastLight => PREFERRED_HIGH_CONTRAST,
            nv_theme::ThemeKind::HighContrastDark => PREFERRED_HIGH_CONTRAST_LIGHT,
        };
        let value = string_setting(&self.settings, key);
        if value.is_empty()
            || crate::extension_data::theme_source(&value, cx) == ThemeSource::Missing
        {
            return;
        }
        self.save_theme_setting(COLOR_THEME, &value, window, cx);
    }
}
