//! Preferences: Color Theme (`workbench.action.selectTheme`, Cmd+K Cmd+T): the light, dark and
//! high contrast themes under their separators, sorted by label, user themes among them, the
//! current one focused. Moving through the list previews each theme after VS Code's 200ms
//! delay, one at a time; Enter keeps it and writes the setting; Escape puts the old one back.
//! The title button opens the Settings editor on `window.autoDetectColorScheme`.
//!
//! The picker writes `workbench.colorTheme`, or the preferred theme of the system's color mode
//! while auto-detect is on, to the workspace's `settings.json` when that already sets the key
//! and to the user's otherwise.
use crate::{
    globals::ThemeExt,
    quick_input::{QuickKind, byte_ranges},
    settings::{self, Change, EditError, edit_error_text, edit_settings_file},
    theming::{self, strings},
    workbench::Workbench,
};
use gpui::{App, Context, Window};
use nv_palette::{Glyph, ItemButton, QuickPickItem};
use nv_settings::editor_model::Scope;
use nv_theme::{BUILTIN_THEMES, Theme, ThemeCategory, UserThemeEntry};
use nv_widgets::busy;
use nv_workspace::fuzzy;
use std::{path::PathBuf, sync::Arc, time::Duration};

/// VS Code's placeholder while `window.autoDetectColorScheme` is off (its default).
pub const SELECT_THEME_PLACEHOLDER: &str = strings::PLACEHOLDER_DISABLED;

/// How long a focused theme must stay focused before it is previewed.
pub const PREVIEW_DELAY: Duration = Duration::from_millis(200);

/// A row of the picker: an embedded theme or a user theme file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Builtin(&'static str),
    User { path: PathBuf, label: String },
}

impl ThemeChoice {
    /// The `workbench.colorTheme` value that picks it.
    pub fn setting_value(&self) -> String {
        match self {
            ThemeChoice::Builtin(id) => (*id).to_string(),
            ThemeChoice::User { label, .. } => label.clone(),
        }
    }

    fn load(&self) -> Option<Arc<Theme>> {
        match self {
            ThemeChoice::Builtin(id) => Theme::builtin(id).map(Arc::new),
            ThemeChoice::User { path, .. } => match nv_theme::load_user_theme(path) {
                Ok(theme) => Some(Arc::new(theme)),
                Err(err) => {
                    tracing::warn!(path = %path.display(), %err, "theme not previewed");
                    None
                }
            },
        }
    }
}

pub struct ThemePick {
    /// What each shown row picks.
    pub rows: Vec<ThemeChoice>,
    /// The user theme files, listed when the picker opened.
    user: Vec<UserThemeEntry>,
    /// The theme when the picker opened (restored on cancel).
    original: Arc<Theme>,
    /// Bumped on every focus change; a scheduled preview only runs if it is unchanged.
    epoch: u64,
}

impl ThemePick {
    pub(crate) fn user(&self) -> &[UserThemeEntry] {
        &self.user
    }
}

impl Workbench {
    /// `workbench.action.selectTheme`.
    pub fn select_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Opened over itself: the theme to go back to is the saved one, not the preview.
        self.restore_theme(cx);
        let pick = ThemePick {
            rows: Vec::new(),
            user: settings::user_themes_dir(cx)
                .map(|d| nv_theme::list_user_themes(&d))
                .unwrap_or_default(),
            original: cx.global::<crate::globals::ThemeGlobal>().0.clone(),
            epoch: 0,
        };
        let auto = theming::bool_setting(&self.settings, theming::AUTO_DETECT);
        let placeholder = theming::placeholder(auto, theming::appearance_of(window, cx), None);
        self.show_quick(placeholder, QuickKind::Theme(pick), window, cx);
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| {
                p.set_title_button(
                    Some(ItemButton {
                        glyph: Glyph {
                            font_family: nv_icons::FONT_FAMILY.into(),
                            character: char::from_u32(nv_icons::Icon::ColorMode.codepoint())
                                .unwrap_or(' '),
                            size: 16.,
                            color: None,
                        },
                        tooltip: if auto {
                            strings::DETECT_ENABLED
                        } else {
                            strings::DETECT_DISABLED
                        }
                        .into(),
                    }),
                    cx,
                )
            });
        }
    }

    /// The title button: the Settings editor on `window.autoDetectColorScheme`.
    pub(crate) fn configure_auto_detect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_theme(cx);
        self.close_quick(window, cx);
        self.open_settings_editor(
            Scope::User,
            Some(&format!("@id:{}", theming::AUTO_DETECT)),
            window,
            cx,
        );
    }

    pub(crate) fn preview_theme_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(QuickKind::Theme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) else {
            return;
        };
        let Some(choice) = pick.rows.get(row).cloned() else {
            return;
        };
        pick.epoch += 1;
        let (epoch, window) = (pick.epoch, self.window);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            busy::update_when_free(window, &this, cx, |wb, cx| {
                if let Some(QuickKind::Theme(pick)) = wb.quick.as_ref().map(|q| &q.kind)
                    && pick.epoch == epoch
                    && let Some(theme) = choice.load()
                {
                    settings::set_theme(cx, theme);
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
            settings::set_theme(cx, original);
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
        let Some(choice) = pick.rows.get(row).cloned() else {
            return;
        };
        pick.epoch += 1;
        let original = pick.original.clone();
        self.close_quick(window, cx);
        if let Some(theme) = choice.load() {
            settings::set_theme(cx, theme);
        }
        let eff = theming::effective(&self.settings, theming::appearance_of(window, cx));
        if let Err(err) = self.write_theme_setting(eff.key, &choice.setting_value(), window, cx) {
            // Not saved, so not kept (VS Code's picker sets the previous theme again).
            settings::set_theme(cx, original);
            tracing::warn!(%err, "color theme not saved");
            self.show_error(err);
            cx.notify();
        } else {
            // A settings.json open in a tab shows what was just written.
            self.check_documents_on_disk(None, window, cx);
        }
    }

    /// Write the theme `value` for `key` and show it, reporting a refusal.
    pub(crate) fn save_theme_setting(
        &mut self,
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = self.write_theme_setting(key, value, window, cx) {
            self.show_error(err);
            cx.notify();
        }
    }

    /// Write `key` to the workspace's `settings.json` when that already sets it, else to the
    /// user's (VS Code's `ConfigurationTarget` rule for theme settings); the default theme
    /// removes the user's setting instead, as VS Code does.
    fn write_theme_setting(
        &mut self,
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let workspace = self.settings.workspace_file_value(key).is_some();
        let (scope, change) = if workspace {
            (
                Scope::Workspace,
                Change::Set(key.to_string(), serde_json::json!(value)),
            )
        } else if nv_settings::schema::get(key).is_some_and(|s| s.default.as_str() == Some(value))
            && key == theming::COLOR_THEME
        {
            (Scope::User, Change::Remove(key.to_string()))
        } else {
            (
                Scope::User,
                Change::Set(key.to_string(), serde_json::json!(value)),
            )
        };
        self.edit_settings(scope, &change, window, cx).map(|_| ())
    }

    /// Write `key` (a JSON `value`) to the user settings, the same way.
    pub(crate) fn save_user_setting(
        &mut self,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let value = serde_json::from_str(value).map_err(|e| e.to_string())?;
        self.write_user_change(&Change::Set(key.to_string(), value), cx)
    }

    /// Apply `change` to the user's `settings.json` through the one settings writer
    /// ([`edit_settings_file`]): refused when the file has unsaved changes or is broken,
    /// comments and other settings kept. Nothing happens when no file was loaded (the app
    /// loads it at startup; tests may not).
    fn write_user_change(&mut self, change: &Change, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(path) = cx
            .try_global::<settings::UserSettings>()
            .and_then(|u| u.path.clone())
        else {
            return Ok(());
        };
        if self.settings_file_is_dirty(&path, cx) {
            return Err(edit_error_text(&EditError::Dirty, false));
        }
        let changed = edit_settings_file(&path, change).map_err(|e| edit_error_text(&e, false))?;
        if changed {
            settings::reload_user_settings(cx);
        }
        Ok(())
    }

    /// Whether the document of the settings file at `path` is open with unsaved changes.
    pub(crate) fn settings_file_is_dirty(&self, path: &std::path::Path, cx: &App) -> bool {
        let key = crate::documents::dedupe_key(path);
        self.documents.iter().any(|d| {
            (d.path.as_deref() == Some(path) || d.key.as_ref() == Some(&key)) && d.is_dirty(cx)
        })
    }
}

/// Theme rows for `query`: light themes, dark themes, then high contrast themes, each sorted
/// by label and filtered on it, user themes among them; the current theme is focused.
pub(crate) fn theme_items(
    query: &str,
    user: &[UserThemeEntry],
    cx: &App,
) -> (Vec<QuickPickItem>, Vec<ThemeChoice>, Option<usize>) {
    let current = cx.theme().name.clone();
    let prepared = fuzzy::prepare_query(query);
    let mut items = Vec::new();
    let mut rows = Vec::new();
    for (category, separator) in [
        (ThemeCategory::Light, strings::LIGHT_THEMES),
        (ThemeCategory::Dark, strings::DARK_THEMES),
        (ThemeCategory::HighContrast, strings::HIGH_CONTRAST_THEMES),
    ] {
        let mut themes: Vec<(&str, ThemeChoice)> = BUILTIN_THEMES
            .iter()
            .filter(|t| t.kind.category() == category)
            .map(|t| (t.label, ThemeChoice::Builtin(t.id)))
            .chain(
                user.iter()
                    .filter(|u| u.kind.category() == category)
                    .map(|u| {
                        (
                            u.label.as_str(),
                            ThemeChoice::User {
                                path: u.path.clone(),
                                label: u.label.clone(),
                            },
                        )
                    }),
            )
            .collect();
        themes.sort_by_key(|(label, _)| label.to_lowercase());
        let mut first = true;
        for (label, choice) in themes {
            let Some((_, highlights)) = fuzzy::score_label(label, &prepared.piece) else {
                continue;
            };
            items.push(QuickPickItem {
                label: label.to_string(),
                label_highlights: byte_ranges(label, &highlights),
                separator: first.then(|| separator.to_string()),
                ..QuickPickItem::default()
            });
            rows.push(choice);
            first = false;
        }
    }
    let active = rows
        .iter()
        .position(|c| match c {
            ThemeChoice::Builtin(id) => *id == current,
            ThemeChoice::User { label, .. } => *label == current,
        })
        .or(Some(0));
    (items, rows, active)
}

pub(crate) fn register_theme_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use crate::commands::register_on_workbench as register;
    register(
        reg,
        "workbench.action.toggleLightDarkThemes",
        strings::TOGGLE_TITLE,
        Some("Preferences"),
        |wb, window, cx| wb.toggle_light_dark_themes(window, cx),
    );
    register(
        reg,
        theming::OPEN_AUTO_DETECT_SETTING,
        "Preferences: Open Color Scheme Auto Detect Setting",
        None,
        |wb, window, cx| wb.open_auto_detect_setting(window, cx),
    );
    register(
        reg,
        "workbench.action.selectIconTheme",
        "File Icon Theme",
        Some("Preferences"),
        |wb, window, cx| wb.select_icon_theme(window, cx),
    );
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
        let theme = Change::Set(
            crate::theming::COLOR_THEME.into(),
            serde_json::json!("Light Modern"),
        );
        assert!(matches!(edit_settings_file(&link, &theme), Ok(true)));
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
        let change = Change::Set(
            "terminal.integrated.allowedLinkSchemes".into(),
            serde_json::from_str(list).unwrap(),
        );
        assert!(matches!(edit_settings_file(&path, &change), Ok(true)));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("// mine") && text.contains("\"editor.fontSize\": 14"));
        assert!(
            text.contains(&format!(
                "\"terminal.integrated.allowedLinkSchemes\": {list}"
            )),
            "{text}"
        );
        // The same value again writes nothing.
        assert!(matches!(edit_settings_file(&path, &change), Ok(false)));
        // A file that is not an object is refused, not overwritten.
        std::fs::write(&path, "[1, 2]").unwrap();
        assert_eq!(
            edit_settings_file(&path, &Change::Set("a".into(), serde_json::json!(1))),
            Err(EditError::NotAnObject)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1, 2]");
    }
}
