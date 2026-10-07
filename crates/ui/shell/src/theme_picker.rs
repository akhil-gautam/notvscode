//! Preferences: Color Theme (`workbench.action.selectTheme`, Cmd+K Cmd+T): the embedded
//! themes under "light themes" and "dark themes", sorted by label, the current one focused.
//! Moving through the list previews each theme after VS Code's 200ms delay; Enter keeps it
//! and writes `workbench.colorTheme` to the user settings; Escape puts the old one back.
use crate::{
    globals::ThemeExt,
    quick_input::{QuickKind, byte_ranges},
    settings,
    workbench::Workbench,
};
use gpui::{App, Context, Window};
use nv_palette::QuickPickItem;
use nv_theme::{BUILTIN_THEMES, ThemeKind};
use nv_widgets::busy;
use nv_workspace::fuzzy;
use std::time::Duration;

/// VS Code's placeholder while `window.autoDetectColorScheme` is off (its default).
pub const SELECT_THEME_PLACEHOLDER: &str = "Select Color Theme (detect system color mode disabled)";

/// How long a focused theme must stay focused before it is previewed.
pub const PREVIEW_DELAY: Duration = Duration::from_millis(200);

pub struct ThemePick {
    /// Theme id of each shown row.
    pub rows: Vec<&'static str>,
    /// The theme when the picker opened (restored on cancel).
    original: String,
    /// Bumped on every focus change; a scheduled preview only runs if it is unchanged.
    epoch: u64,
}

impl Workbench {
    /// `workbench.action.selectTheme`.
    pub fn select_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Opened over itself: the theme to go back to is the saved one, not the preview.
        self.restore_theme(cx);
        let pick = ThemePick {
            rows: Vec::new(),
            original: cx.theme().name.clone(),
            epoch: 0,
        };
        self.show_quick(SELECT_THEME_PLACEHOLDER, QuickKind::Theme(pick), window, cx);
    }

    pub(crate) fn preview_theme_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(QuickKind::Theme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) else {
            return;
        };
        let Some(&id) = pick.rows.get(row) else {
            return;
        };
        pick.epoch += 1;
        let (epoch, window) = (pick.epoch, self.window);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            busy::update_when_free(window, &this, cx, |wb, cx| {
                if let Some(QuickKind::Theme(pick)) = wb.quick.as_ref().map(|q| &q.kind)
                    && pick.epoch == epoch
                {
                    settings::set_theme_by_id(cx, id);
                }
            })
            .await;
        })
        .detach();
    }

    /// The picker was cancelled: back to the theme it opened with.
    pub(crate) fn restore_theme(&mut self, cx: &mut Context<Self>) {
        if let Some(QuickKind::Theme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) {
            pick.epoch += 1;
            let original = pick.original.clone();
            settings::set_theme_by_id(cx, &original);
        }
    }

    pub(crate) fn accept_theme_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(QuickKind::Theme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) else {
            return;
        };
        let Some(&id) = pick.rows.get(row) else {
            return;
        };
        pick.epoch += 1;
        let original = pick.original.clone();
        self.close_quick(window, cx);
        settings::set_theme_by_id(cx, id);
        if let Err(err) = self.save_color_theme(id, cx) {
            // Not saved, so not kept (VS Code's picker sets the previous theme again).
            settings::set_theme_by_id(cx, &original);
            tracing::warn!(%err, "workbench.colorTheme not saved");
            self.show_error(err);
            cx.notify();
        } else {
            // A settings.json open in a tab shows what was just written.
            self.check_documents_on_disk(None, window, cx);
        }
    }

    /// Write `workbench.colorTheme` to the user settings. A file open with unsaved changes
    /// is not written, and a broken one is refused (VS Code's messages). (VS Code's `auto`
    /// target would write to the workspace settings when they set the theme, but the theme
    /// here is the app's, from the user settings only.)
    fn save_color_theme(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(path) = self.user_settings_to_write(cx)? else {
            return Ok(());
        };
        let changed = write_color_theme(&path, id).map_err(write_error_text)?;
        if changed {
            settings::reload_user_settings(cx);
        }
        Ok(())
    }

    /// Write `key` (a JSON `value`) to the user settings, the same way: refused when the
    /// file has unsaved changes or is broken, comments and other settings kept.
    pub(crate) fn save_user_setting(
        &mut self,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(path) = self.user_settings_to_write(cx)? else {
            return Ok(());
        };
        let changed = write_setting(&path, key, value).map_err(write_error_text)?;
        if changed {
            settings::reload_user_settings(cx);
        }
        Ok(())
    }

    /// The user's `settings.json` when there is one loaded (the app loads it at startup;
    /// tests may not) and it can be written: not while it is open with unsaved changes.
    fn user_settings_to_write(
        &self,
        cx: &mut Context<Self>,
    ) -> Result<Option<std::path::PathBuf>, String> {
        let Some(path) = cx
            .try_global::<settings::UserSettings>()
            .and_then(|u| u.path.clone())
        else {
            return Ok(None);
        };
        let key = crate::documents::dedupe_key(&path);
        if self.documents.iter().any(|d| {
            (d.path.as_ref() == Some(&path) || d.key.as_ref() == Some(&key)) && d.is_dirty(cx)
        }) {
            return Err("Unable to write into user settings because the file has unsaved changes. Please save the user settings file first and then try again.".to_string());
        }
        Ok(Some(path))
    }
}

pub(crate) fn write_error_text(err: WriteError) -> String {
    match err {
        WriteError::Invalid => "Unable to write into user settings. Please open the user settings to correct errors/warnings in it and try again.".to_string(),
        WriteError::Io(err) => format!("Unable to write into user settings. {err}"),
    }
}

/// Theme rows for `query`: light themes, then dark themes, each sorted by label and
/// filtered on it; the current theme is focused.
pub(crate) fn theme_items(
    query: &str,
    cx: &App,
) -> (Vec<QuickPickItem>, Vec<&'static str>, Option<usize>) {
    let current = cx.theme().name.clone();
    let prepared = fuzzy::prepare_query(query);
    let mut items = Vec::new();
    let mut rows = Vec::new();
    for (kind, separator) in [
        (ThemeKind::Light, "light themes"),
        (ThemeKind::Dark, "dark themes"),
    ] {
        let mut themes: Vec<_> = BUILTIN_THEMES.iter().filter(|t| t.kind == kind).collect();
        themes.sort_by_key(|t| t.label.to_lowercase());
        let mut first = true;
        for t in themes {
            let Some((_, highlights)) = fuzzy::score_label(t.label, &prepared.piece) else {
                continue;
            };
            items.push(QuickPickItem {
                label: t.label.to_string(),
                label_highlights: byte_ranges(t.label, &highlights),
                separator: first.then(|| separator.to_string()),
                ..QuickPickItem::default()
            });
            rows.push(t.id);
            first = false;
        }
    }
    let active = rows.iter().position(|id| *id == current).or(Some(0));
    (items, rows, active)
}

const COLOR_THEME_KEY: &str = "workbench.colorTheme";

pub(crate) enum WriteError {
    /// Not a JSONC object.
    Invalid,
    Io(String),
}

/// Save `workbench.colorTheme` in the `settings.json` at `path`, as VS Code does: choosing
/// the default removes the setting instead. Comments and other settings are kept. Whether
/// the file changed.
fn write_color_theme(path: &std::path::Path, id: &str) -> Result<bool, WriteError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(WriteError::Io(err.to_string())),
    };
    let edited = if id == nv_theme::DEFAULT_THEME_ID {
        if text.trim().is_empty() {
            return Ok(false);
        }
        nv_jsonc::remove_top_level_property(&text, COLOR_THEME_KEY)
    } else {
        let value = format!("\"{}\"", id.replace('\\', "\\\\").replace('"', "\\\""));
        nv_jsonc::set_top_level_property(&text, COLOR_THEME_KEY, &value)
    };
    commit(path, &text, edited.ok_or(WriteError::Invalid)?)
}

/// Save `key` as the JSON `value` in the `settings.json` at `path`. Whether the file changed.
pub(crate) fn write_setting(
    path: &std::path::Path,
    key: &str,
    value: &str,
) -> Result<bool, WriteError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(WriteError::Io(err.to_string())),
    };
    let edited = nv_jsonc::set_top_level_property(&text, key, value).ok_or(WriteError::Invalid)?;
    commit(path, &text, edited)
}

/// Replace the settings file's `text` with `edited`, if they differ.
pub(crate) fn commit(
    path: &std::path::Path,
    text: &str,
    edited: String,
) -> Result<bool, WriteError> {
    if edited == text {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| WriteError::Io(e.to_string()))?;
    }
    // Atomic like a save: a full disk or a crash mid-write must not leave the user's
    // settings.json empty (and a symlinked settings file stays a link).
    nv_fs::write_atomic(path, edited.as_bytes()).map_err(|e| WriteError::Io(e.to_string()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The theme write goes through `nv_fs::write_atomic` (X1-M2): a settings file that is
    /// a link to a dotfiles repository stays a link, and no temp file is left behind.
    #[test]
    fn the_theme_is_written_atomically_through_a_symlinked_settings_file() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles-settings.json");
        std::fs::write(&real, "{\n  // mine\n  \"editor.fontSize\": 14\n}\n").unwrap();
        let link = dir.path().join("settings");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let inode = |p: &std::path::Path| {
            std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap())
        };
        let before = inode(&real);
        assert!(matches!(write_color_theme(&link, "Light Modern"), Ok(true)));
        // A temp file renamed over it, not the file truncated and written in place: a crash
        // between the two would leave an empty settings file.
        assert_ne!(inode(&real), before, "the file was replaced, not rewritten");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let text = std::fs::read_to_string(&real).unwrap();
        assert!(text.contains("// mine") && text.contains("\"workbench.colorTheme\""));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    /// X2-I7: an allowed link scheme is saved as the setting's whole list, as VS Code does
    /// (`[...allowedLinkSchemes, scheme]`), keeping the user's comments and settings.
    #[test]
    fn a_setting_is_written_keeping_comments_and_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{\n  // mine\n  \"editor.fontSize\": 14\n}\n").unwrap();
        let list = r#"["file","http","smb"]"#;
        assert!(matches!(
            write_setting(&path, "terminal.integrated.allowedLinkSchemes", list),
            Ok(true)
        ));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("// mine") && text.contains("\"editor.fontSize\": 14"));
        assert!(
            text.contains(&format!(
                "\"terminal.integrated.allowedLinkSchemes\": {list}"
            )),
            "{text}"
        );
        // The same value again writes nothing.
        assert!(matches!(
            write_setting(&path, "terminal.integrated.allowedLinkSchemes", list),
            Ok(false)
        ));
        // A file that is not an object is refused, not overwritten.
        std::fs::write(&path, "[1, 2]").unwrap();
        assert!(matches!(
            write_setting(&path, "a", "1"),
            Err(WriteError::Invalid)
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1, 2]");
    }
}
