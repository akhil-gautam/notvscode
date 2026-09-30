//! The user's own configuration files, VS Code style.
use crate::{
    globals::{Commands, KeymapGlobal},
    workbench::Workbench,
};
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

/// The status bar message about the last `keybindings.json` load, shown by every window
/// (`None` when nothing was skipped).
pub struct UserKeybindingsMessage(pub Option<String>);
impl Global for UserKeybindingsMessage {}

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
    let json = match std::fs::read_to_string(path) {
        Ok(json) => json,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "cannot read user keybindings");
            return None;
        }
    };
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
    tracing::info!(path = %path.display(), ?report, "user keybindings loaded");
    crate::menus::refresh(cx);
    let message = skipped_message(&report);
    if let Some(m) = &message {
        tracing::warn!(path = %path.display(), "{m}");
    }
    cx.set_global(UserKeybindingsMessage(message.clone()));
    // Windows already open show it too; new ones read the global.
    for window in cx.windows() {
        if let Some(wb) = window.downcast::<Workbench>() {
            let message = message.clone();
            let _ = wb.update(cx, |wb, _, cx| {
                wb.keybindings_message = message;
                cx.notify();
            });
        }
    }
    Some(report)
}
