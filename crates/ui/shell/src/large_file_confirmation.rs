//! `workbench.editorLargeFileConfirmation` (7E T23-06, R5): a file larger than the limit
//! opens VS Code's `ErrorEditor` placeholder (`workbench.editors.errorEditor`, `l9` /
//! `ame` in the 1.143.0 bundle) instead of a text model.
//!
//! Bundle citations (1.143.0 `workbench.desktop.main.js`, `nls.messages.json`):
//! - setting node at offset 6630158: `default: FBe(remoteAuthority)/dc.MB` (1024 MB for a
//!   local `file:` resource, `FBe` at ~1066544), `minimum: 1`, `scope: 5` (resource).
//! - `FileEditorInput.ensureLimits` at 3960199: `limits` from open options, else the
//!   configured setting in MB (when explicitly configured), else the fallback (1024 MB).
//! - `validateReadFileLimits` at 19808100: refuses when `fileSize > limits.size` (strict).
//! - `TextFileEditor.handleSetInputError` at 16688637: `fileOperationResult === 7` builds
//!   nls 20334 `"The file is not displayed in the text editor because it is very large ({0})."`
//!   with `dc.formatSize(size)` (nls 3997 `{0}B`, 3999 `{0}KB`, 4000 `{0}MB`, 3998 `{0}GB`,
//!   4001 `{0}TB`; values under KB `toFixed(0)`, else `toFixed(2)`).
//! - `vKe` at 3936544: actions `"Open Anyway"` (nls 9833, id
//!   `workbench.action.openLargeFile`, reopens with `limits.size = Number.MAX_VALUE`) and
//!   `"Configure Limit"` (nls 9832, id
//!   `workbench.action.configureEditorLargeFileConfirmation`, `openUserSettings` at query).
//! - `ErrorEditor` (`ame`, offset 6557323) on `l9` placeholder (offset ~6555600) with
//!   `forceSeverity: Warning`: icon `$(warning)` (48px, `editorWarning.foreground`), label
//!   truncated to 1024 UTF-16 units (`SP` with `PLACEHOLDER_LABEL_MAX_LENGTH`), buttons
//!   primary then secondary, centered with 10px gaps and 450px max label width.

use crate::{documents::DocId, globals::ThemeExt, theme_ext::color, workbench::Workbench};
use gpui::{ClickEvent, Context, Div, FocusHandle, MouseButton, Window, div, prelude::*, px};
use nv_icons::{Icon, icon};
use std::path::Path;

pub const SETTING_KEY: &str = "workbench.editorLargeFileConfirmation";
/// Local `file:` default of `workbench.editorLargeFileConfirmation` (in MB).
pub const DEFAULT_CONFIRMATION_MB: f64 = 1024.0;
pub const DEFAULT_CONFIRMATION_BYTES: u64 = 1024 * 1024 * 1024;
/// Schema `minimum` of the setting (MB).
pub const MINIMUM_CONFIRMATION_MB: f64 = 1.0;

pub const MESSAGE_WITH_SIZE: &str =
    "The file is not displayed in the text editor because it is very large ({0}).";
pub const MESSAGE_WITHOUT_SIZE: &str =
    "The file is not displayed in the text editor because it is very large.";
pub const OPEN_ANYWAY_LABEL: &str = "Open Anyway";
pub const CONFIGURE_LIMIT_LABEL: &str = "Configure Limit";
pub const OPEN_LARGE_FILE_ACTION: &str = "workbench.action.openLargeFile";
pub const CONFIGURE_LIMIT_ACTION: &str = "workbench.action.configureEditorLargeFileConfirmation";
pub const ERROR_EDITOR_PANE_ID: &str = "workbench.editors.errorEditor";

/// `PLACEHOLDER_LABEL_MAX_LENGTH` of `l9`.
pub const PLACEHOLDER_LABEL_MAX_LENGTH: usize = 1024;

pub const PROMPT_SELECTOR: &str = "large-file-prompt";
pub const ICON_SELECTOR: &str = "large-file-warning-icon";
pub const LABEL_SELECTOR: &str = "large-file-prompt-label";
pub const OPEN_ANYWAY_SELECTOR: &str = "large-file-open-anyway";
pub const CONFIGURE_LIMIT_SELECTOR: &str = "large-file-configure-limit";

/// Shown on `Document` while the confirmation placeholder stands in for the file's editor.
/// The document keeps `loading = true` so every `loading` reader treats it as an unloaded
/// placeholder (never saved, backed up, synced or used as an edit source).
#[derive(Clone, Debug)]
pub struct LargeFilePrompt {
    /// File byte size on disk that exceeded the limit.
    pub size: u64,
    pub focus: FocusHandle,
}

/// `dc.formatSize`: `B` below 1 KiB (`toFixed(0)`), else KiB / MiB / GiB / TiB with `toFixed(2)`
/// (`toFixed` on an exact binary fraction rounds a half to the larger integer, which integer
/// arithmetic computes exactly).
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;
    fn two(bytes: u64, unit: u64, suffix: &str) -> String {
        let scaled = (bytes as u128) * 100;
        let u = unit as u128;
        let hundredths = (scaled + u / 2) / u;
        format!("{}.{:02}{suffix}", hundredths / 100, hundredths % 100)
    }
    if bytes < KB {
        format!("{bytes}B")
    } else if bytes < MB {
        two(bytes, KB, "KB")
    } else if bytes < GB {
        two(bytes, MB, "MB")
    } else if bytes < TB {
        two(bytes, GB, "GB")
    } else {
        two(bytes, TB, "TB")
    }
}

/// nls 20334 with `dc.formatSize(size)` substituted.
pub fn confirmation_message(bytes: u64) -> String {
    MESSAGE_WITH_SIZE.replacen("{0}", &format_size(bytes), 1)
}

/// `SP(label, PLACEHOLDER_LABEL_MAX_LENGTH)` (ellipsis appended when truncated).
pub fn placeholder_label(message: &str) -> String {
    let units: Vec<u16> = message.encode_utf16().collect();
    if units.len() <= PLACEHOLDER_LABEL_MAX_LENGTH {
        return message.to_string();
    }
    let mut s = String::from_utf16_lossy(&units[..PLACEHOLDER_LABEL_MAX_LENGTH]);
    s.push('\u{2026}');
    s
}

/// The `ErrorEditor` placeholder icon (`$(warning)` with `forceSeverity: Warning`).
pub fn placeholder_icon() -> Icon {
    Icon::Warning
}

/// The limit in bytes for a local file: the merged `workbench.editorLargeFileConfirmation`
/// setting in MB times `1024 * 1024` (`dc.MB`). Read from layers only (never loads
/// `schema.json` outside the Settings editor).
pub fn limit_bytes(store: &nv_settings::SettingsStore) -> f64 {
    store
        .value(SETTING_KEY)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_CONFIRMATION_MB)
        * (1024.0 * 1024.0)
}

/// `Some(file_size)` when a regular file at `path` is strictly above the limit
/// (`validateReadFileLimits`: `size > limits.size`).
pub fn confirmation_for_file(store: &nv_settings::SettingsStore, path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    ((size as f64) > limit_bytes(store)).then_some(size)
}

impl Workbench {
    /// The `"Open Anyway"` action (`workbench.action.openLargeFile` in `vKe`): reopen the
    /// document with `limits.size = MAX_VALUE` (no confirmation gate), keeping its tab.
    pub fn open_large_file_anyway(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc_mut(id) else { return };
        if doc.large_file_prompt.take().is_none() {
            return;
        }
        let Some(path) = doc.path.clone() else { return };
        doc.loading = true;
        self.spawn_open_load(id, path, false, window, cx);
        self.focus_active_editor(window, cx);
    }

    /// The `"Configure Limit"` action (`workbench.action.configureEditorLargeFileConfirmation`):
    /// `preferencesService.openUserSettings({ query: "workbench.editorLargeFileConfirmation" })`.
    pub fn configure_large_file_confirmation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_query(Some(SETTING_KEY), window, cx);
    }

    pub(crate) fn render_large_file_placeholder(
        &self,
        id: DocId,
        size: u64,
        focus: &FocusHandle,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let t = cx.theme();
        let label = placeholder_label(&confirmation_message(size));
        let primary_bg = color(t, "button.background");
        let primary_fg = color(t, "button.foreground");
        let primary_hover = color(t, "button.hoverBackground");
        let secondary_bg = color(t, "button.secondaryBackground");
        let secondary_fg = color(t, "button.secondaryForeground");
        let secondary_hover = color(t, "button.secondaryHoverBackground");

        let button = |selector: &'static str| {
            div()
                .id(selector)
                .debug_selector(move || selector.to_string())
                .my(px(4.))
                .mx(px(5.))
                .px(px(12.))
                .py(px(4.))
                .rounded(px(4.))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };

        div()
            .id(("large-file-prompt", id as usize))
            .debug_selector(|| PROMPT_SELECTOR.to_string())
            .track_focus(focus)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px(px(16.))
            .child(
                icon(
                    placeholder_icon(),
                    px(48.),
                    color(t, "editorWarning.foreground"),
                )
                .debug_selector(|| ICON_SELECTOR.to_string()),
            )
            .child(
                div()
                    .max_w(px(450.))
                    .text_size(px(14.))
                    .text_center()
                    .debug_selector(|| LABEL_SELECTOR.to_string())
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        button(OPEN_ANYWAY_SELECTOR)
                            .bg(primary_bg)
                            .text_color(primary_fg)
                            .hover(move |s| s.bg(primary_hover))
                            .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                                wb.open_large_file_anyway(id, window, cx);
                            }))
                            .child(OPEN_ANYWAY_LABEL),
                    )
                    .child(
                        button(CONFIGURE_LIMIT_SELECTOR)
                            .bg(secondary_bg)
                            .text_color(secondary_fg)
                            .hover(move |s| s.bg(secondary_hover))
                            .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                                wb.configure_large_file_confirmation(window, cx);
                            }))
                            .child(CONFIGURE_LIMIT_LABEL),
                    ),
            )
    }
}
