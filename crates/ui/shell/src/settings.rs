//! `settings.json`, live: the user's file is read at startup, watched, and re-applied on every
//! change (and on save from inside the app); each window merges it with its folder's
//! `.vscode/settings.json`. Applying settings restyles every open editor and switches the
//! color theme, like VS Code's configuration change events.
use crate::{
    globals::ThemeGlobal,
    workbench::{MessageSource, Workbench},
};
use futures::StreamExt;
use gpui::{AnyWindowHandle, App, AsyncApp, Context, Global, Window, px};
use nv_editor_view::{EditorStyle, MinimapStyle};
use nv_fs::watch::Watcher;
use nv_settings::{CursorBlinking, Settings, SettingsStore};
use nv_theme::Theme;
use nv_widgets::busy::{self, Unavailable};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, OnceLock},
    time::Duration,
};

/// VS Code's content for a user `settings.json` it creates (`createIfNotExists`).
pub const NEW_SETTINGS_FILE: &str = "{\n}";

/// How long file events must be quiet before the settings are re-read.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(100);

/// The user's `settings.json`: where it is, its last text, and the watch on its folder.
pub struct UserSettings {
    pub path: Option<PathBuf>,
    pub text: Option<String>,
    /// Why the file could not be applied (the status bar says so), until it can.
    pub error: Option<String>,
    watch: Option<SettingsWatch>,
    /// [`app_settings`] for `text`, built when it changes (the Welcome page and the command
    /// palette read it while rendering).
    app: Option<Arc<Settings>>,
}
impl Global for UserSettings {}

/// Font names the platform has, read once (listing the system fonts is slow): in the
/// background from [`warm_font_names`], or by the first editor if that has not finished.
#[derive(Clone, Default)]
struct FontNames(Arc<OnceLock<Vec<String>>>);
impl Global for FontNames {}

/// Start listing the platform's fonts in the background (at startup), so the first editor
/// does not wait for it on the main thread.
pub(crate) fn warm_font_names(cx: &mut App) {
    let names = cx.default_global::<FontNames>().clone();
    let text_system = cx.text_system().clone();
    cx.background_executor()
        .spawn(async move {
            names.0.get_or_init(|| text_system.all_font_names());
        })
        .detach();
}

/// The font list has been read. For tests.
#[doc(hidden)]
pub fn font_names_ready(cx: &App) -> bool {
    cx.try_global::<FontNames>()
        .is_some_and(|n| n.0.get().is_some())
}

/// The user settings text, or `None` before [`load_user_settings`] ran or without a file.
pub fn user_settings_text(cx: &App) -> Option<String> {
    cx.try_global::<UserSettings>().and_then(|u| u.text.clone())
}

/// The settings the app reads before any window exists: defaults and the user's file (the
/// application-scope ones, such as `window.restoreWindows`). Built once per change of the
/// user's file.
pub fn app_settings(cx: &App) -> Arc<Settings> {
    if let Some(app) = cx.try_global::<UserSettings>().and_then(|u| u.app.clone()) {
        return app;
    }
    let mut store = crate::extension_data::new_settings(cx);
    if let Err(err) = store.set_user(user_settings_text(cx).as_deref()) {
        tracing::warn!(%err, "user settings not applied");
    }
    Arc::new(store.settings().clone())
}

/// Extensions change other defaults than before.
pub(crate) fn defaults_changed(defaults: Vec<serde_json::Value>, cx: &mut App) {
    if cx.has_global::<UserSettings>() {
        cx.global_mut::<UserSettings>().app = None;
    }
    for_each_workbench(cx, move |wb, window, cx| {
        wb.settings.set_extension_defaults(&defaults);
        wb.apply_settings(window, cx);
        wb.apply_color_theme(window, false, cx);
        wb.lsp_settings_changed();
    });
}

/// The user's `settings.json` path: the loaded one, else the default location.
pub fn user_settings_file(cx: &App) -> Option<PathBuf> {
    cx.try_global::<UserSettings>()
        .and_then(|u| u.path.clone())
        .or_else(nv_settings::user_settings_path)
}

/// File watching is on (the app turns it on at startup). gpui's test scheduler rejects
/// wakeups from other threads, so tests leave it off and re-read files explicitly.
pub struct FileWatching;
impl Global for FileWatching {}

/// Turn on watching of settings files and open folders.
pub fn enable_file_watching(cx: &mut App) {
    cx.set_global(FileWatching);
}

/// Read the user's `settings.json` at `path`, apply it, and (with [`FileWatching`]) watch it
/// for changes. A missing file is an empty layer; the watch covers the file, and the folders
/// on the way to it, being created later.
pub fn load_user_settings(cx: &mut App, path: PathBuf) {
    let watch = SettingsWatch::new(cx, &path, reload_user_settings);
    cx.set_global(UserSettings {
        path: Some(path),
        text: None,
        error: None,
        watch: Some(watch),
        app: None,
    });
    reload_user_settings(cx);
}

/// The folders the user settings watch covers. For tests.
#[doc(hidden)]
pub fn user_settings_watched(cx: &mut App) -> Vec<PathBuf> {
    cx.try_global::<UserSettings>()
        .and_then(|u| u.watch.as_ref())
        .map(|w| w.target.dirs.clone())
        .unwrap_or_default()
}

/// What a settings file's watch covers: folders watched (their direct children), and the
/// paths among their children whose change means the file may have changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchTarget {
    pub dirs: Vec<PathBuf>,
    pub paths: Vec<PathBuf>,
}

/// The watch for the settings file at `path`: its folder, or while that folder is missing
/// the nearest folder above it that exists (waiting for the next folder on the way to be
/// created). A file that is a symlink (into a dotfiles repository, say) is edited at its
/// target, so the target's folder is watched too.
pub fn watch_target(path: &Path) -> WatchTarget {
    let mut target = WatchTarget::default();
    target.add(path);
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
        && let Ok(real) = path.canonicalize()
    {
        target.add(&real);
    }
    target
}

impl WatchTarget {
    fn add(&mut self, path: &Path) {
        let mut child = path;
        while let Some(dir) = child.parent() {
            if dir.is_dir() {
                if !self.dirs.iter().any(|d| d == dir) {
                    self.dirs.push(dir.to_path_buf());
                }
                if !self.paths.iter().any(|p| p == child) {
                    self.paths.push(child.to_path_buf());
                }
                return;
            }
            child = dir;
        }
    }
}

/// A watch on one settings file that runs `on_change` on the main thread whenever the file
/// may have changed. [`SettingsWatch::follow`] re-arms it when the file's folder appears
/// or its symlink is re-pointed. Without [`FileWatching`] it only records its target.
pub(crate) struct SettingsWatch {
    target: WatchTarget,
    _watchers: Vec<Watcher>,
}

impl SettingsWatch {
    pub(crate) fn new(cx: &mut App, path: &Path, on_change: fn(&mut App)) -> Self {
        let target = watch_target(path);
        let mut watchers = Vec::new();
        if cx.has_global::<FileWatching>() {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
            for dir in &target.dirs {
                let (tx, paths) = (tx.clone(), target.paths.clone());
                let watcher = Watcher::new(dir, false, WATCH_DEBOUNCE, move |batch| {
                    if batch.rescan || batch.paths.iter().any(|p| paths.contains(p)) {
                        let _ = tx.unbounded_send(());
                    }
                });
                match watcher {
                    Ok(w) => watchers.push(w),
                    Err(err) => tracing::info!(%err, "settings file is not watched"),
                }
            }
            // The task ends once every watcher (and its sender) is dropped.
            drop(tx);
            let windows = cx.default_global::<WorkbenchWindows>().clone();
            cx.spawn(async move |cx| {
                while rx.next().await.is_some() {
                    update_through_a_window_when_free(&windows, cx, on_change).await;
                }
            })
            .detach();
        }
        Self {
            target,
            _watchers: watchers,
        }
    }

    /// Watch what `path` needs now, if that changed since the watch was made.
    pub(crate) fn follow(&mut self, cx: &mut App, path: &Path, on_change: fn(&mut App)) {
        if watch_target(path) != self.target {
            *self = Self::new(cx, path, on_change);
        }
    }

    /// Non-recursive watch on directory `dir` (or its nearest existing parent if `dir` does not
    /// exist yet), signalling on any direct child change in `dir` or creation of `dir` (T16-05).
    pub(crate) fn new_dir(cx: &mut App, dir: &Path, on_change: fn(&mut App)) -> Self {
        let target = dir_watch_target(dir);
        let mut watchers = Vec::new();
        if cx.has_global::<FileWatching>() {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
            let dir_owned = dir.to_path_buf();
            for watch_dir in &target.dirs {
                let (tx, paths, dir_owned) = (tx.clone(), target.paths.clone(), dir_owned.clone());
                let watcher = Watcher::new(watch_dir, false, WATCH_DEBOUNCE, move |batch| {
                    if batch.rescan
                        || batch.paths.iter().any(|p| {
                            p == &dir_owned
                                || p.parent() == Some(dir_owned.as_path())
                                || paths.contains(p)
                        })
                    {
                        let _ = tx.unbounded_send(());
                    }
                });
                match watcher {
                    Ok(w) => watchers.push(w),
                    Err(err) => tracing::info!(%err, "directory is not watched"),
                }
            }
            drop(tx);
            let windows = cx.default_global::<WorkbenchWindows>().clone();
            cx.spawn(async move |cx| {
                while rx.next().await.is_some() {
                    update_through_a_window_when_free(&windows, cx, on_change).await;
                }
            })
            .detach();
        }
        Self {
            target,
            _watchers: watchers,
        }
    }

    /// Re-arm a directory watch if `dir` appeared or disappeared since it was made.
    pub(crate) fn follow_dir(&mut self, cx: &mut App, dir: &Path, on_change: fn(&mut App)) {
        if dir_watch_target(dir) != self.target {
            *self = Self::new_dir(cx, dir, on_change);
        }
    }

    pub(crate) fn dirs(&self) -> &[PathBuf] {
        &self.target.dirs
    }
}

fn dir_watch_target(dir: &Path) -> WatchTarget {
    let mut target = WatchTarget::default();
    if dir.is_dir() {
        target.dirs.push(dir.to_path_buf());
        target.paths.push(dir.to_path_buf());
    } else {
        target.add(dir);
    }
    target
}

/// The workbench windows opened so far, shared with the settings watchers: a change applies
/// to the whole app, and goes through one of them because an update through a window waits
/// out a busy app where `AsyncApp::update` panics ([`nv_widgets::busy`]). A change that
/// finds no window open waits in `pending` for the next one.
#[derive(Clone, Default)]
struct WorkbenchWindows(Rc<RefCell<Windows>>);
impl Global for WorkbenchWindows {}

#[derive(Default)]
struct Windows {
    open: Vec<AnyWindowHandle>,
    pending: Vec<fn(&mut App)>,
}

/// A workbench window opened (called by [`Workbench::new`]). Changes that came while no
/// window was open run after this update.
pub(crate) fn register_window(window: AnyWindowHandle, cx: &mut App) {
    let pending = {
        let windows = cx.default_global::<WorkbenchWindows>();
        let mut windows = windows.0.borrow_mut();
        windows.open.push(window);
        std::mem::take(&mut windows.pending)
    };
    for update in pending {
        cx.defer(update);
    }
}

/// Runs `update` through the first open window of `windows`, trying again every
/// [`busy::BUSY_RETRY`] while the app is busy; closed windows are forgotten. With no window
/// open (before the first one, after the last) it waits for the next window to open and runs
/// there. Unlike [`busy::update_app_when_free`], which runs as soon as the app is free with or
/// without a window, a settings change applies only where a workbench can show it.
async fn update_through_a_window_when_free(
    windows: &WorkbenchWindows,
    cx: &mut AsyncApp,
    update: fn(&mut App),
) {
    loop {
        // Not borrowed across `update`, which may open a window.
        let first = windows.0.borrow().open.first().copied();
        let Some(window) = first else {
            windows.0.borrow_mut().pending.push(update);
            return;
        };
        match busy::try_update_window(window, cx, |_, cx| update(cx)) {
            Ok(()) => return,
            Err(Unavailable::Gone) => windows.0.borrow_mut().open.retain(|w| *w != window),
            Err(Unavailable::Busy) => cx.background_executor().timer(busy::BUSY_RETRY).await,
        }
    }
}

/// Run `on_change` as a settings watch does when its file changes. For tests (the watches
/// do not run under the test scheduler).
#[doc(hidden)]
pub fn simulate_settings_change(cx: &mut App, on_change: fn(&mut App)) {
    let windows = cx.default_global::<WorkbenchWindows>().clone();
    cx.spawn(async move |cx| update_through_a_window_when_free(&windows, cx, on_change).await)
        .detach();
}

/// Re-read the user's `settings.json` and apply it everywhere. A file that fails to parse
/// keeps the previous settings (logged), as VS Code keeps working with a broken file.
pub fn reload_user_settings(cx: &mut App) {
    let Some(path) = cx.try_global::<UserSettings>().and_then(|u| u.path.clone()) else {
        return;
    };
    // Re-arm first, so a change made while the file is read is still seen.
    if let Some(mut watch) = cx.global_mut::<UserSettings>().watch.take() {
        watch.follow(cx, &path, reload_user_settings);
        cx.global_mut::<UserSettings>().watch = Some(watch);
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "cannot read user settings");
            report_user_settings_error(cx, &path, &err.to_string());
            return;
        }
    };
    let mut store = crate::extension_data::new_settings(cx);
    if let Err(err) = store.set_user(text.as_deref()) {
        tracing::warn!(path = %path.display(), %err, "user settings not applied");
        let err = err.to_string();
        report_user_settings_error(
            cx,
            &path,
            err.strip_prefix("settings.json: ").unwrap_or(&err),
        );
        return;
    }
    if cx.global_mut::<UserSettings>().error.take().is_some() {
        for_each_workbench(cx, |wb, _, cx| {
            wb.clear_message(&MessageSource::UserSettings);
            cx.notify();
        });
    }
    let user = cx.global_mut::<UserSettings>();
    if user.app.is_none() || user.text != text {
        user.app = Some(Arc::new(store.settings().clone()));
    }
    if cx
        .try_global::<UserSettings>()
        .and_then(|u| u.text.as_ref())
        == text.as_ref()
    {
        return;
    }
    cx.global_mut::<UserSettings>().text = text.clone();
    apply_theme_from_store(cx, &store);
    crate::file_icons::apply_icon_theme_setting(
        cx,
        store.settings().workbench.icon_theme.as_deref(),
    );
    for_each_workbench(cx, move |wb, window, cx| {
        if let Err(err) = wb.settings.set_user(text.as_deref()) {
            tracing::warn!(%err, "user settings not applied");
        }
        wb.apply_settings(window, cx);
        wb.apply_color_theme(window, false, cx);
        wb.lsp_settings_changed();
        // `security.workspace.trust.enabled` and `emptyWindow` decide the window's trust: it
        // follows them live, in both directions (a no-op when nothing changed).
        wb.refresh_trust(window, cx);
    });
}

/// The user's settings file cannot be read or parsed: the last good settings stay and every
/// window's status bar says why, until the file is fixed.
fn report_user_settings_error(cx: &mut App, path: &Path, detail: &str) {
    let text = format!(
        "Unable to apply the user settings in '{}': {detail}",
        crate::folder::tildify(path)
    );
    cx.global_mut::<UserSettings>().error = Some(text.clone());
    for_each_workbench(cx, move |wb, _, cx| {
        wb.show_user_settings_error(&text);
        cx.notify();
    });
}

/// Switch to the embedded theme `id` (`workbench.colorTheme`); an unknown id falls back to
/// VS Code's default. Does nothing when that theme is already current.
pub fn set_theme_by_id(cx: &mut App, id: &str) {
    // A label names the same theme as its id (`Dark (Visual Studio)`).
    let id = nv_theme::builtin_theme_id(id).unwrap_or(id);
    if cx.global::<ThemeGlobal>().0.name == id {
        return;
    }
    let theme = Theme::builtin(id).unwrap_or_else(|| {
        tracing::warn!(id, "unknown color theme; using the default");
        Theme::builtin(nv_theme::DEFAULT_THEME_ID).unwrap_or_else(Theme::dark_2026)
    });
    set_theme(cx, Arc::new(theme));
}

/// Make `theme` current and restyle every window (the Color Theme picker previews this way).
pub fn set_theme(cx: &mut App, theme: Arc<Theme>) {
    if cx.global::<ThemeGlobal>().0.name == theme.name {
        return;
    }
    force_theme(cx, theme);
}

/// Make `theme` current even when a theme of that name is (a theme file that was edited).
pub fn force_theme(cx: &mut App, theme: Arc<Theme>) {
    cx.set_global(ThemeGlobal(theme));
    for_each_workbench(cx, |wb, window, cx| wb.apply_settings(window, cx));
}

/// The theme `store` names, shown at once, before any window can say: what the first frame
/// is drawn with, and what a settings change shows until each window has applied its own.
fn apply_theme_from_store(cx: &mut App, store: &SettingsStore) {
    let eff = crate::theming::effective(store, cx.window_appearance());
    match crate::extension_data::theme_source(&eff.value, cx) {
        crate::theming::ThemeSource::Builtin(id) => {
            forget_theme_file(cx);
            set_theme_by_id(cx, id);
        }
        crate::theming::ThemeSource::Missing => {
            forget_theme_file(cx);
            set_theme_by_id(cx, nv_theme::DEFAULT_THEME_ID);
        }
        // The file in use, unchanged: not read again.
        crate::theming::ThemeSource::File(file) if theme_file_unchanged(cx, &file) => {}
        crate::theming::ThemeSource::File(file) => match nv_theme::load_theme_file(&file) {
            Ok(theme) => {
                note_theme_file(cx, &file);
                force_theme(cx, Arc::new(theme));
            }
            // The window that is in front says why.
            Err(err) => tracing::warn!(path = %file.path.display(), %err, "color theme not loaded"),
        },
    }
}

/// The folder of user theme files, beside the user's `settings.json`.
pub fn user_themes_dir(cx: &App) -> Option<PathBuf> {
    user_settings_file(cx)?.parent().map(|p| p.join("themes"))
}

/// The theme file in use, and the watch that reloads it when it is edited.
#[derive(Default)]
struct ThemeFile {
    file: Option<nv_theme::ThemeFile>,
    modified: Option<std::time::SystemTime>,
    watch: Option<SettingsWatch>,
}
impl Global for ThemeFile {}

fn modified_of(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Remember the state of the theme file just read.
pub(crate) fn note_theme_file(cx: &mut App, file: &nv_theme::ThemeFile) {
    let state = cx.default_global::<ThemeFile>();
    state.file = Some(file.clone());
    state.modified = modified_of(&file.path);
}

/// A built-in theme replaced the file's: it is no longer the one showing.
pub(crate) fn forget_theme_file(cx: &mut App) {
    if let Some(state) = cx.try_global::<ThemeFile>()
        && state.file.is_some()
    {
        cx.global_mut::<ThemeFile>().file = None;
    }
}

/// The theme file last read.
pub(crate) fn noted_theme_file(cx: &mut App) -> Option<nv_theme::ThemeFile> {
    cx.default_global::<ThemeFile>().file.clone()
}

/// The file is the one last read and has not changed since.
pub(crate) fn theme_file_unchanged(cx: &mut App, file: &nv_theme::ThemeFile) -> bool {
    let state = cx.default_global::<ThemeFile>();
    state.file.as_ref() == Some(file)
        && state.modified.is_some()
        && state.modified == modified_of(&file.path)
}

/// Watch `path` (the theme file in use) so that editing it reloads the theme; `None` stops.
pub(crate) fn watch_theme_file(cx: &mut App, path: Option<&Path>) {
    let Some(path) = path else {
        if let Some(state) = cx.try_global::<ThemeFile>()
            && state.watch.is_some()
        {
            cx.global_mut::<ThemeFile>().watch = None;
        }
        return;
    };
    let mut watch = cx.default_global::<ThemeFile>().watch.take();
    match &mut watch {
        Some(w) => w.follow(cx, path, reload_color_theme),
        None => watch = Some(SettingsWatch::new(cx, path, reload_color_theme)),
    }
    cx.default_global::<ThemeFile>().watch = watch;
}

/// The theme file was edited: show it again, in the window that is in front.
pub(crate) fn reload_color_theme(cx: &mut App) {
    let handles: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|h| h.downcast::<Workbench>())
        .collect();
    let active = cx.active_window();
    let front = handles
        .iter()
        .find(|h| Some(AnyWindowHandle::from(**h)) == active)
        .or(handles.first())
        .copied();
    if let Some(handle) = front {
        handle
            .update(cx, |wb, window, cx| wb.apply_color_theme(window, true, cx))
            .ok();
    }
}

/// Run the reload a watch on the theme file does. For tests.
#[doc(hidden)]
pub fn simulate_theme_file_change(cx: &mut App) {
    reload_color_theme(cx);
}

/// Run `f` on every workbench window after the current update (a window being updated
/// cannot be updated again, and settings changes arrive from inside one).
pub fn for_each_workbench(
    cx: &mut App,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) {
    cx.defer(move |cx| {
        for handle in cx.windows() {
            if let Some(handle) = handle.downcast::<Workbench>() {
                handle.update(cx, |wb, window, cx| f(wb, window, cx)).ok();
            }
        }
        cx.refresh_windows();
    });
}

/// The first family of VS Code's comma-separated `editor.fontFamily` that the platform has
/// (quotes stripped; the generic `monospace` is Menlo on macOS), matched ignoring case and
/// spelled as the platform names it. Falls back to Menlo.
pub fn resolve_font_family(families: &str, available: &[String]) -> String {
    families
        .split(',')
        .map(|f| f.trim().trim_matches(|c| c == '\'' || c == '"').trim())
        .filter(|f| !f.is_empty())
        .map(|f| if f == "monospace" { "Menlo" } else { f })
        .find_map(|f| available.iter().find(|a| a.eq_ignore_ascii_case(f)))
        .map_or("Menlo", String::as_str)
        .to_string()
}

/// `f` with the platform's font names (listed once, in the background at startup).
pub(crate) fn with_font_names<R>(cx: &mut App, f: impl FnOnce(&[String]) -> R) -> R {
    let names = cx.default_global::<FontNames>().clone();
    let text_system = cx.text_system().clone();
    let names = names.0.get_or_init(|| text_system.all_font_names());
    f(names)
}

/// [`editor_style`] with Zen Mode's `lineNumbers: "off"` override when `zen_numbers_off`.
pub fn editor_style_zen(settings: &Settings, zen_numbers_off: bool, cx: &mut App) -> EditorStyle {
    let mut style = editor_style(settings, cx);
    if zen_numbers_off {
        style.display.line_numbers = nv_settings::LineNumbers::Off;
    }
    style
}

/// The editor style for `settings` under the current theme.
pub fn editor_style(settings: &Settings, cx: &mut App) -> EditorStyle {
    let names = cx.default_global::<FontNames>().clone();
    let text_system = cx.text_system().clone();
    // Waits for the background listing if it is running.
    let names = names.0.get_or_init(|| text_system.all_font_names());
    let mut style = EditorStyle::from_theme(&cx.global::<ThemeGlobal>().0);
    style.font_family = resolve_font_family(&settings.editor.font_family, names).into();
    style.font_size = px(settings.editor.font_size);
    style.display = settings.editor.display.clone();
    // VS Code `TextModel.resolveOptions`: a model whose indentation is detected has
    // `indentSize: "tabSize"`, the detected size, whatever `editor.indentSize` says.
    if settings.editor.detect_indentation {
        style.display.indent_size = nv_settings::IndentSize::TabSize;
    }
    style.word_wrap = settings.editor.word_wrap;
    style.render_whitespace = settings.editor.render_whitespace;
    style.word_wrap_column = settings.editor.word_wrap_column;
    style.line_height = px(settings.editor.line_height);
    let hints = &settings.editor.inlay_hints;
    style.inlay.font_size = Some(hints.font_size as f32);
    style.inlay.font_family =
        (!hints.font_family.is_empty()).then(|| hints.font_family.clone().into());
    let brackets = &settings.editor.bracket_pair_colorization;
    style.brackets.enabled = brackets.enabled;
    style.brackets.independent_color_pool = brackets.independent_color_pool_per_bracket_type;
    let guides = &settings.editor.guides;
    style.guides.indentation = guides.indentation;
    style.guides.highlight_active = guides.highlight_active_indentation;
    let minimap = &settings.editor.minimap;
    style.minimap = style
        .minimap
        .filter(|_| minimap.enabled)
        .map(|m| MinimapStyle {
            max_column: minimap.max_column,
            side: settings.editor.display.minimap_side,
            size: settings.editor.display.minimap_size,
            autohide: settings.editor.display.minimap_autohide,
            render_characters: minimap.render_characters,
            scale: minimap.scale,
            show_slider_always: minimap.show_slider_always,
            ..m
        });
    style
}

/// The terminal style for `settings` under the current theme: `terminal.integrated.
/// fontFamily`, else the editor's font.
pub fn terminal_style(settings: &Settings, cx: &mut App) -> nv_terminal_view::TerminalStyle {
    let names = cx.default_global::<FontNames>().clone();
    let text_system = cx.text_system().clone();
    // Waits for the background listing if it is running.
    let names = names.0.get_or_init(|| text_system.all_font_names());
    let t = &settings.terminal;
    let families = if t.font_family.trim().is_empty() {
        &settings.editor.font_family
    } else {
        &t.font_family
    };
    let family = resolve_font_family(families, names);
    nv_terminal_view::TerminalStyle::new(
        &cx.global::<ThemeGlobal>().0,
        t,
        family.into(),
        nv_terminal::colors::TerminalLocation::Panel,
    )
}

/// `editor.cursorBlinking` other than `solid` blinks.
pub fn cursor_blinks(settings: &Settings) -> bool {
    settings.editor.cursor_blinking != CursorBlinking::Solid
}

/// Copy the settings the editor core reads into `ed.options`.
pub(crate) fn apply_editor_options(ed: &mut nv_editor::Editor, settings: &Settings) {
    ed.options.comments_insert_space = settings.editor.comments.insert_space;
    ed.options.comments_ignore_empty_lines = settings.editor.comments.ignore_empty_lines;
    ed.options.column_selection = settings.editor.column_selection;
    ed.options.drag_and_drop = settings.editor.drag_and_drop;
    ed.options.multi_cursor_limit = settings.editor.multi_cursor_limit;
    ed.options.trim_in_regex_and_strings =
        settings.files.trim_trailing_whitespace_in_regex_and_strings;
    ed.options.auto_indent = match settings.editor.auto_indent {
        nv_settings::AutoIndentMode::None => nv_editor::AutoIndent::None,
        nv_settings::AutoIndentMode::Keep => nv_editor::AutoIndent::Keep,
        nv_settings::AutoIndentMode::Brackets => nv_editor::AutoIndent::Brackets,
        nv_settings::AutoIndentMode::Advanced => nv_editor::AutoIndent::Advanced,
        nv_settings::AutoIndentMode::Full => nv_editor::AutoIndent::Full,
    };
    ed.options.auto_indent_on_paste = settings.editor.auto_indent_on_paste;
    ed.options.auto_indent_on_paste_within_string =
        settings.editor.auto_indent_on_paste_within_string;
    ed.options.trim_auto_whitespace = settings.editor.trim_auto_whitespace;
}

/// One edit of a `settings.json`: a top-level key set to a JSON value, or removed.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Set(String, serde_json::Value),
    Remove(String),
}

impl Change {
    pub fn key(&self) -> &str {
        match self {
            Change::Set(key, _) | Change::Remove(key) => key,
        }
    }
}

/// Why a settings file was not edited (VS Code's `ConfigurationEditingErrorCode`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The file is not a JSONC object (nls 26082 for user settings, 26084 for workspace).
    NotAnObject,
    /// The file is open with unsaved changes (nls 26076 / 26078). Found by the workbench, which
    /// knows its open documents; [`edit_settings_file`] reads only the disk.
    Dirty,
    /// A workspace file is never written an application-scope key (nls 26093); the key.
    ApplicationScopeInWorkspace(String),
    Io(String),
}

/// Whether `path` is a workspace's `.vscode/settings.json` (see
/// [`nv_settings::workspace_settings_path`]).
pub fn is_workspace_settings_file(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "settings.json")
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == ".vscode")
}

/// The text VS Code shows for `error` on the user's (`workspace` false) or the workspace's
/// settings file.
pub fn edit_error_text(error: &EditError, workspace: bool) -> String {
    match (error, workspace) {
        (EditError::NotAnObject, false) => "Unable to write into user settings. Please open the user settings to correct errors/warnings in it and try again.".into(),
        (EditError::NotAnObject, true) => "Unable to write into workspace settings. Please open the workspace settings to correct errors/warnings in the file and try again.".into(),
        (EditError::Dirty, false) => "Unable to write into user settings because the file has unsaved changes. Please save the user settings file first and then try again.".into(),
        (EditError::Dirty, true) => "Unable to write into workspace settings because the file has unsaved changes. Please save the workspace settings file first and then try again.".into(),
        (EditError::ApplicationScopeInWorkspace(key), _) => format!(
            "Unable to write {key} to Workspace Settings. This setting can be written only into User settings."
        ),
        (EditError::Io(err), false) => format!("Unable to write into user settings. {err}"),
        (EditError::Io(err), true) => format!("Unable to write into workspace settings. {err}"),
    }
}

/// What a JSONC file that is edited must hold at its top level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JsoncShape {
    /// `settings.json`.
    Object,
    /// `keybindings.json`.
    Array,
}

/// Why [`edit_jsonc_file`] refused or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum JsoncRefusal {
    /// The file has a syntax error (VS Code's `hasParseErrors`).
    Syntax,
    /// The file parses, but its top level is not the expected shape.
    Shape,
    Io(String),
}

/// Whether `text` is empty for VS Code's `allowEmptyContent`: it holds no tokens (blank, a BOM,
/// or only comments). An unterminated `/*` is a scanner error, not a comment that swallows
/// the file.
fn is_empty_jsonc(text: &str) -> bool {
    !nv_jsonc::has_unterminated_block_comment(text)
        && nv_jsonc::strip_comments(text.trim_start_matches('\u{feff}'))
            .trim()
            .is_empty()
}

/// The one writer of the user's JSONC files (`settings.json`, `keybindings.json`): read the file
/// (`missing` stands in for a file that does not exist), refuse it when it has any syntax error
/// or is not `shape` (VS Code's `resolveAndValidate` / `hasParseErrors`; trailing commas and
/// empty content are allowed), let `transform` make the new text, and write it atomically, keeping
/// comments and formatting. Whether the file changed.
pub(crate) fn edit_jsonc_file(
    path: &Path,
    shape: JsoncShape,
    missing: &str,
    transform: impl FnOnce(&str) -> Result<String, JsoncRefusal>,
) -> Result<bool, JsoncRefusal> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => missing.to_string(),
        Err(err) => return Err(JsoncRefusal::Io(err.to_string())),
    };
    // Any syntax error refuses the write, as VS Code does: the store would keep the last good
    // contents and the edit would silently do nothing.
    if nv_jsonc::has_unterminated_block_comment(&text) {
        return Err(JsoncRefusal::Syntax);
    }
    if !is_empty_jsonc(&text) {
        let cleaned = nv_jsonc::strip_comments(text.trim_start_matches('\u{feff}'));
        match serde_json::from_str::<serde_json::Value>(&cleaned) {
            Err(_) => return Err(JsoncRefusal::Syntax),
            Ok(serde_json::Value::Object(_)) if shape == JsoncShape::Object => {}
            Ok(serde_json::Value::Array(_)) if shape == JsoncShape::Array => {}
            Ok(_) => return Err(JsoncRefusal::Shape),
        }
    }
    let edited = transform(&text)?;
    if edited == text {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| JsoncRefusal::Io(e.to_string()))?;
    }
    // Atomic like a save: a full disk or a crash mid-write must not leave the user's file
    // empty (and a symlinked file stays a link).
    nv_fs::write_atomic(path, edited.as_bytes()).map_err(|e| JsoncRefusal::Io(e.to_string()))?;
    Ok(true)
}

/// Apply `change` to the `settings.json` at `path`, keeping its comments, formatting and other
/// settings (a missing file is an empty one; a removal from it changes nothing). Whether the
/// file changed. A file with a syntax error, or that is not an object, is not touched.
pub fn edit_settings_file(path: &Path, change: &Change) -> Result<bool, EditError> {
    if is_workspace_settings_file(path) && nv_settings::is_application_scoped(change.key()) {
        return Err(EditError::ApplicationScopeInWorkspace(
            change.key().to_string(),
        ));
    }
    edit_jsonc_file(path, JsoncShape::Object, "", |text| {
        let edited = match change {
            Change::Set(key, value) => {
                let value =
                    serde_json::to_string(value).map_err(|e| JsoncRefusal::Io(e.to_string()))?;
                nv_jsonc::set_top_level_property(text, key, &value)
            }
            Change::Remove(_) if text.trim().is_empty() => Some(text.to_string()),
            Change::Remove(key) => nv_jsonc::remove_top_level_property(text, key),
        };
        edited.ok_or(JsoncRefusal::Shape)
    })
    .map_err(|refusal| match refusal {
        JsoncRefusal::Syntax | JsoncRefusal::Shape => EditError::NotAnObject,
        JsoncRefusal::Io(err) => EditError::Io(err),
    })
}

/// Create the settings file with VS Code's initial content when it does not exist.
pub fn create_if_not_exists(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, NEW_SETTINGS_FILE)
}
