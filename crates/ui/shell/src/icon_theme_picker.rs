//! Preferences: File Icon Theme (`workbench.action.selectIconTheme`): "None", then the file
//! icon themes this build has (Minimal, Seti). Moving through the list previews each; Enter keeps the
//! theme and writes `workbench.iconTheme` (`null` for None); Escape puts the old one back.
use crate::{
    file_icons::{self, IconThemeChoice},
    quick_input::{QuickKind, byte_ranges},
    settings::{self},
    theme_picker::PREVIEW_DELAY,
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_palette::QuickPickItem;
use nv_settings::editor_model::Scope;
use nv_widgets::busy;
use nv_workspace::fuzzy;

/// The bundle's nls strings, verbatim.
pub mod strings {
    pub const PLACEHOLDER: &str = "Select File Icon Theme (Up/Down Keys to Preview)";
    pub const SEPARATOR: &str = "file icon themes";
    pub const NONE: &str = "None";
    pub const NONE_DESCRIPTION: &str = "Disable File Icons";
    pub const MINIMAL: &str = "Minimal (Visual Studio Code)";
    pub const SETI: &str = "Seti (Visual Studio Code)";
}

pub const ICON_THEME_KEY: &str = "workbench.iconTheme";

pub struct IconThemePick {
    /// What each shown row picks.
    pub rows: Vec<IconThemeChoice>,
    /// The theme when the picker opened (restored on cancel).
    original: IconThemeChoice,
    epoch: u64,
}

/// Rows for `query`: "None" with its description, then the themes, under the separator.
pub(crate) fn icon_theme_items(
    query: &str,
    current: IconThemeChoice,
) -> (Vec<QuickPickItem>, Vec<IconThemeChoice>, Option<usize>) {
    let prepared = fuzzy::prepare_query(query);
    let mut items = Vec::new();
    let mut rows = Vec::new();
    for (choice, label, description) in [
        (
            IconThemeChoice::None,
            strings::NONE,
            Some(strings::NONE_DESCRIPTION),
        ),
        (IconThemeChoice::Minimal, strings::MINIMAL, None),
        (IconThemeChoice::Seti, strings::SETI, None),
    ] {
        let Some((_, highlights)) = fuzzy::score_label(label, &prepared.piece) else {
            continue;
        };
        items.push(QuickPickItem {
            label: label.to_string(),
            label_highlights: byte_ranges(label, &highlights),
            description: description.map(str::to_string),
            separator: items.is_empty().then(|| strings::SEPARATOR.to_string()),
            ..QuickPickItem::default()
        });
        rows.push(choice);
    }
    let active = rows.iter().position(|c| *c == current).or(Some(0));
    (items, rows, active)
}

impl Workbench {
    /// `workbench.action.selectIconTheme`.
    pub fn select_icon_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_icon_theme(cx);
        let pick = IconThemePick {
            rows: Vec::new(),
            original: file_icons::active_icon_theme(cx),
            epoch: 0,
        };
        self.show_quick(strings::PLACEHOLDER, QuickKind::IconTheme(pick), window, cx);
    }

    pub(crate) fn preview_icon_theme_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(QuickKind::IconTheme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) else {
            return;
        };
        let Some(&choice) = pick.rows.get(row) else {
            return;
        };
        pick.epoch += 1;
        let (epoch, window) = (pick.epoch, self.window);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DELAY).await;
            busy::update_when_free(window, &this, cx, |wb, cx| {
                if let Some(QuickKind::IconTheme(pick)) = wb.quick.as_ref().map(|q| &q.kind)
                    && pick.epoch == epoch
                {
                    file_icons::set_icon_theme(cx, choice);
                }
            })
            .await;
        })
        .detach();
    }

    /// The picker was cancelled: back to the icon theme it opened with.
    pub(crate) fn restore_icon_theme(&mut self, cx: &mut Context<Self>) {
        if let Some(QuickKind::IconTheme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) {
            pick.epoch += 1;
            let original = pick.original;
            file_icons::set_icon_theme(cx, original);
        }
    }

    pub(crate) fn accept_icon_theme_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(QuickKind::IconTheme(pick)) = self.quick.as_mut().map(|q| &mut q.kind) else {
            return;
        };
        let Some(&choice) = pick.rows.get(row) else {
            return;
        };
        pick.epoch += 1;
        let original = pick.original;
        self.close_quick(window, cx);
        file_icons::set_icon_theme(cx, choice);
        let value = match choice.setting() {
            Some(id) => serde_json::json!(id),
            None => serde_json::Value::Null,
        };
        // To the workspace's file when that already sets it, else the user's.
        let scope = if self.settings.workspace_file_value(ICON_THEME_KEY).is_some() {
            Scope::Workspace
        } else {
            Scope::User
        };
        let change = settings::Change::Set(ICON_THEME_KEY.to_string(), value);
        if let Err(err) = self.edit_settings(scope, &change, window, cx) {
            file_icons::set_icon_theme(cx, original);
            self.show_error(err);
            cx.notify();
        } else {
            self.check_documents_on_disk(None, window, cx);
        }
    }
}
