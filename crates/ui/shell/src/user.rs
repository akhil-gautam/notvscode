//! The user's own configuration files, VS Code style.
use crate::globals::{Commands, KeymapGlobal};
use gpui::{App, Global};
use nv_keymap::LoadReport;
use std::path::{Path, PathBuf};

/// `~/Library/Application Support/notvscode/keybindings.json` (VS Code keeps its own in
/// `~/Library/Application Support/Code/User/`). `None` without `$HOME`.
pub fn user_keybindings_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library/Application Support/notvscode")
            .join("keybindings.json"),
    )
}

/// The user's `keybindings.json` the keymap was last loaded from (the Keyboard Shortcuts
/// editor writes to it).
pub struct UserKeybindingsFile(pub PathBuf);
impl Global for UserKeybindingsFile {}

/// The user's `keybindings.json`: the file [`load_user_keybindings`] last read, else the default
/// location.
pub fn user_keybindings_file(cx: &App) -> Option<PathBuf> {
    cx.try_global::<UserKeybindingsFile>()
        .map(|f| f.0.clone())
        .or_else(user_keybindings_path)
}

/// The status bar message about the last `keybindings.json` load, shown by every window
/// (`None` when nothing was skipped).
pub struct UserKeybindingsMessage(pub Option<String>);
impl Global for UserKeybindingsMessage {}

/// The text of `keybindings.json` the keymap was last loaded from: a watch event for a file
/// that still holds it (the app's own write, already shown) loads nothing again.
struct LoadedKeybindingsText(Option<String>);
impl Global for LoadedKeybindingsText {}

/// "N keybindings in keybindings.json were skipped", for invalid entries and unknown
/// commands; `None` when there were none.
pub fn skipped_message(report: &LoadReport) -> Option<String> {
    match report.dropped_invalid + report.dropped_unregistered {
        0 => None,
        1 => Some("1 keybinding in keybindings.json was skipped".into()),
        n => Some(format!("{n} keybindings in keybindings.json were skipped")),
    }
}

/// Loads a VS Code `keybindings.json` (JSONC: comments and trailing commas allowed, a
/// UTF-8 BOM ignored) as the highest-precedence keymap layer, after the defaults.
/// `-command` entries remove default bindings. Returns `None` when the file does not exist
/// or cannot be read (logged); bad entries inside it are skipped, counted in the report and
/// reported in the status bar ([`skipped_message`]).
pub fn load_user_keybindings(cx: &mut App, path: &Path) -> Option<LoadReport> {
    cx.set_global(UserKeybindingsFile(path.to_path_buf()));
    watch_user_keybindings(cx, path);
    // Loading again replaces the user layer: a file that changed (or is gone) gives back the
    // default bindings it had removed.
    cx.global_mut::<KeymapGlobal>().keymap.clear_user_layer();
    crate::watermark::bump_keymap_revision(cx);
    let json = match std::fs::read_to_string(path) {
        Ok(json) => json,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            cx.set_global(LoadedKeybindingsText(None));
            publish_message(cx, None);
            return None;
        }
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "cannot read user keybindings");
            // Nothing is loaded now: the same text readable again is loaded again.
            cx.set_global(LoadedKeybindingsText(None));
            return None;
        }
    };
    cx.set_global(LoadedKeybindingsText(Some(json.clone())));
    let registered: Vec<&'static str> = cx
        .global::<Commands>()
        .0
        .iter()
        .map(|e| e.meta.id.0)
        .collect();
    // VS Code reads the file with its BOM stripped; serde would reject U+FEFF.
    let json = json.strip_prefix('\u{feff}').unwrap_or(&json);
    let report =
        cx.global_mut::<KeymapGlobal>()
            .keymap
            .load_layer(nv_keymap::Layer::User, json, &|id| registered.contains(&id));
    crate::watermark::bump_keymap_revision(cx);
    tracing::info!(path = %path.display(), ?report, "user keybindings loaded");
    // After the current update: the refresh reads the windows, and a reload can come from inside
    // one.
    cx.defer(crate::menus::refresh);
    let message = skipped_message(&report);
    if let Some(m) = &message {
        tracing::warn!(path = %path.display(), "{m}");
    }
    publish_message(cx, message);
    Some(report)
}

/// The watch on the user's `keybindings.json`: an edit made elsewhere (another window, a tab,
/// another program) reloads the keymap and refreshes every open Keyboard Shortcuts editor.
#[derive(Default)]
struct KeybindingsWatch(Option<crate::settings::SettingsWatch>);
impl Global for KeybindingsWatch {}

/// The user's `keybindings.json`, once it was looked for.
pub(crate) fn keybindings_file(cx: &App) -> Option<std::path::PathBuf> {
    cx.try_global::<UserKeybindingsFile>().map(|f| f.0.clone())
}

fn watch_user_keybindings(cx: &mut App, path: &Path) {
    let mut watch = cx.default_global::<KeybindingsWatch>().0.take();
    match &mut watch {
        Some(w) => w.follow(cx, path, reload_user_keybindings),
        None => {
            watch = Some(crate::settings::SettingsWatch::new(
                cx,
                path,
                reload_user_keybindings,
            ))
        }
    }
    cx.global_mut::<KeybindingsWatch>().0 = watch;
}

/// The file changed: load it again and hand every Keyboard Shortcuts editor the new keymap.
pub(crate) fn reload_user_keybindings(cx: &mut App) {
    let Some(path) = cx.try_global::<UserKeybindingsFile>().map(|f| f.0.clone()) else {
        return;
    };
    // Our own write (or a touch that changed nothing) is already loaded and shown.
    let now = std::fs::read_to_string(&path).ok();
    if cx
        .try_global::<LoadedKeybindingsText>()
        .is_some_and(|loaded| loaded.0 == now)
    {
        return;
    }
    load_user_keybindings(cx, &path);
    crate::settings::for_each_workbench(cx, |wb, _, cx| wb.sync_keybindings_editor(None, cx));
}

/// Pretend `keybindings.json` changed on disk. For tests (the watches do not run under the
/// test scheduler).
#[doc(hidden)]
pub fn simulate_keybindings_file_change(cx: &mut App) {
    reload_user_keybindings(cx);
}

/// Every window shows `message`; new ones read the global. After the current update: a reload
/// can come from inside a window's own (the Keyboard Shortcuts editor writes the file).
fn publish_message(cx: &mut App, message: Option<String>) {
    cx.set_global(UserKeybindingsMessage(message.clone()));
    crate::settings::for_each_workbench(cx, move |wb, _, cx| {
        wb.keybindings_message = message.clone();
        cx.notify();
    });
}
