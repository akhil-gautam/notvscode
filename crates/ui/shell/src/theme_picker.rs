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
        self.close_quick(window, cx);
        settings::set_theme_by_id(cx, id);
        if let Err(err) = write_color_theme(cx, id) {
            tracing::warn!(%err, "workbench.colorTheme not saved");
            self.show_error(format!("Unable to write into user settings. {err}"));
            cx.notify();
        }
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

/// Save `workbench.colorTheme` in the user `settings.json`, as VS Code does: choosing the
/// default removes the setting instead. Comments and other settings are kept.
fn write_color_theme(cx: &mut App, id: &str) -> Result<(), String> {
    const KEY: &str = "workbench.colorTheme";
    // Only the loaded file (the app loads it at startup; tests may not).
    let Some(path) = cx
        .try_global::<settings::UserSettings>()
        .and_then(|u| u.path.clone())
    else {
        return Ok(());
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.to_string()),
    };
    let edited = if id == nv_theme::DEFAULT_THEME_ID {
        if text.trim().is_empty() {
            return Ok(());
        }
        nv_jsonc::remove_top_level_property(&text, KEY)
    } else {
        let value = format!("\"{}\"", id.replace('\\', "\\\\").replace('"', "\\\""));
        nv_jsonc::set_top_level_property(&text, KEY, &value)
    };
    let Some(edited) = edited else {
        return Err(
            "Please open the user settings file to correct errors/warnings in it and try again."
                .to_string(),
        );
    };
    if edited == text {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, edited).map_err(|e| e.to_string())?;
    settings::reload_user_settings(cx);
    Ok(())
}
