//! What extensions bring that no code of theirs runs for: colour themes, snippets, kinds of files
//! and defaults of settings.
use crate::{
    extension_points::{Points, theme_in},
    extensions::Extensions,
    settings,
    theming::{self, ThemeSource},
};
use gpui::App;
use nv_icon_theme::languages;
use nv_settings::SettingsStore;
use std::path::Path;

/// The VS Code language id of a file, as the bundled extensions or an installed one has it.
pub(crate) fn language_of<'a>(path: &Path, cx: &'a App) -> Option<&'a str> {
    match cx.try_global::<Extensions>() {
        Some(all) => languages().language_with(&all.points.languages, path),
        None => languages().language_for_path(path),
    }
}

/// Settings with the defaults extensions change.
pub(crate) fn new_settings(cx: &App) -> SettingsStore {
    let mut store = SettingsStore::new();
    if let Some(all) = cx.try_global::<Extensions>()
        && !all.points.defaults.is_empty()
    {
        store.set_extension_defaults(&all.points.defaults);
    }
    store
}

/// Where the theme that `value` names comes from: the app, the user's files or an extension.
pub(crate) fn theme_source(value: &str, cx: &App) -> ThemeSource {
    let dir = settings::user_themes_dir(cx);
    let source = theming::source_of(value, dir.as_deref());
    let Some(all) = cx.try_global::<Extensions>() else {
        return source;
    };
    if source != ThemeSource::Missing {
        return source;
    }
    let theme = match all.is_read() {
        true => all.points.themes.iter().find(|t| t.is(value)).cloned(),
        // The first frame is drawn before the extensions are read: these are few small files,
        // and the window does not change its colours a moment later.
        false => theme_in(&all.read_now(), value),
    };
    theme.map_or(ThemeSource::Missing, |t| ThemeSource::File(t.file()))
}

/// Whether the app has a use for anything in an extension: code to run, or something it takes
/// from the manifest. Icon themes, grammars, debuggers and notebooks are not among them.
pub(crate) fn does_something(m: &nv_extensions::Manifest) -> bool {
    let taken = |key: &str| match &m.json["contributes"][key] {
        serde_json::Value::Array(all) => !all.is_empty(),
        serde_json::Value::Object(all) => !all.is_empty(),
        _ => false,
    };
    let keys = ["themes", "snippets", "languages", "configurationDefaults"];
    // A pack brings the others.
    m.has_code || !m.pack.is_empty() || keys.into_iter().any(taken)
}

/// The extensions that are switched on are others now than in `was`.
pub(crate) fn changed(was: Points, cx: &mut App) {
    let now = &cx.global::<Extensions>().points;
    let (snippets, themes) = (now.snippets.clone(), now.themes != was.themes);
    let defaults = (now.defaults != was.defaults).then(|| now.defaults.clone());
    if snippets != was.snippets {
        crate::snippets::set_extension_snippets(&snippets, cx);
    }
    let settings = defaults.is_some();
    if let Some(defaults) = defaults {
        settings::defaults_changed(defaults, cx);
    }
    if themes && !settings {
        settings::for_each_workbench(cx, |wb, window, cx| wb.apply_color_theme(window, false, cx));
    }
}
