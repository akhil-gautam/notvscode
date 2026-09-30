//! The user's own configuration files, VS Code style.
use crate::globals::{Commands, KeymapGlobal};
use gpui::App;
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

/// Loads a VS Code `keybindings.json` (JSONC: comments and trailing commas allowed) as the
/// highest-precedence keymap layer, after the defaults. `-command` entries remove default
/// bindings. Returns `None` when the file does not exist or cannot be read (logged); bad
/// entries inside it are skipped and counted in the report.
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
    let report =
        cx.global_mut::<KeymapGlobal>()
            .keymap
            .load_layer(nv_keymap::Layer::User, &json, &|id| {
                registered.contains(&id)
            });
    tracing::info!(path = %path.display(), ?report, "user keybindings loaded");
    crate::menus::refresh(cx);
    Some(report)
}
