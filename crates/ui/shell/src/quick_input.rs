//! The workbench's quick input: one [`QuickPick`] at a time under the title bar, driven by
//! what it is picking ([`QuickKind`]). Focus returns to the active editor when it closes,
//! like VS Code; `inQuickOpen` is set while it is open.
use crate::{folder, globals::ThemeExt, theme_ext::color, workbench::Workbench};
use gpui::{App, Context, Entity, Focusable, Subscription, Window, prelude::*};
use nv_icon_theme::{IconTheme, SETI_FONT_FAMILY};
use nv_palette::{Glyph, QuickPick, QuickPickEvent, QuickPickItem, QuickPickStyle};
use nv_theme::ThemeKind;
use nv_widgets::TextInputStyle;
use nv_workspace::fuzzy::{self, ScoredItem};
use std::{ops::Range, path::PathBuf};

/// VS Code's Open Recent placeholder on macOS.
pub const OPEN_RECENT_PLACEHOLDER: &str =
    "Select to open (hold Cmd-key to force new window or Option-key for same window)";

/// What the open quick input picks.
pub enum QuickKind {
    /// Recently opened folders, then files (the current folder is left out).
    OpenRecent { entries: Vec<RecentEntry> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub is_folder: bool,
}

pub struct QuickInput {
    pub picker: Entity<QuickPick>,
    pub kind: QuickKind,
    /// Item index → what it stands for in `kind` (rows are filtered).
    pub(crate) rows: Vec<usize>,
    _subscription: Subscription,
}

pub fn quick_pick_style(cx: &App) -> QuickPickStyle {
    let t = cx.theme();
    QuickPickStyle {
        background: color(t, "quickInput.background"),
        border: color(t, "widget.border"),
        foreground: color(t, "quickInput.foreground"),
        description: color(t, "quickInput.foreground"),
        focus_background: color(t, "quickInputList.focusBackground"),
        focus_foreground: color(t, "quickInputList.focusForeground"),
        hover_background: color(t, "list.hoverBackground"),
        highlight: color(t, "list.highlightForeground"),
        focus_highlight: color(t, "quickInputList.focusHighlightForeground"),
        separator_border: color(t, "pickerGroup.border"),
        separator_foreground: color(t, "descriptionForeground"),
        keybinding: color(t, "descriptionForeground"),
        input_border: color(t, "input.border"),
        input: TextInputStyle {
            background: color(t, "input.background"),
            foreground: color(t, "input.foreground"),
            placeholder: color(t, "input.placeholderForeground"),
            selection: color(t, "editor.selectionBackground"),
            cursor: color(t, "editorCursor.foreground"),
        },
    }
}

/// Char ranges (the fuzzy scorer's) as byte ranges of `text` (the renderer's).
pub fn byte_ranges(text: &str, chars: &[Range<usize>]) -> Vec<Range<usize>> {
    let offsets: Vec<usize> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    chars
        .iter()
        .filter_map(|r| Some(*offsets.get(r.start)?..*offsets.get(r.end)?))
        .collect()
}

/// The Seti glyph for `path` at `label_size`, for a quick pick row.
pub fn file_glyph(path: &std::path::Path, label_size: f32, cx: &App) -> Option<Glyph> {
    let light = cx.theme().kind == ThemeKind::Light;
    let icon = IconTheme::seti().icon_for_path(path, light)?;
    Some(Glyph {
        font_family: SETI_FONT_FAMILY.into(),
        character: icon.character,
        size: label_size * IconTheme::seti().font_size_percent / 100.,
        color: icon.color.map(crate::theme_ext::hsla_of),
    })
}

impl Workbench {
    /// Open a quick input for `kind` (replacing any open one and the command palette).
    pub fn show_quick(
        &mut self,
        placeholder: &str,
        kind: QuickKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette = None;
        let style = quick_pick_style(cx);
        let placeholder = placeholder.to_string();
        let picker = cx.new(|cx| QuickPick::new(placeholder, style, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |wb, emitter, ev: &QuickPickEvent, window, cx| {
                // A late event from a picker that was already replaced or closed is stale.
                if wb.quick.as_ref().map(|q| &q.picker) != Some(emitter) {
                    return;
                }
                wb.on_quick_event(ev.clone(), window, cx);
            },
        );
        self.quick = Some(QuickInput {
            picker,
            kind,
            rows: Vec::new(),
            _subscription: subscription,
        });
        self.context.set_bool("inQuickOpen", true);
        self.refresh_quick(String::new(), cx);
        cx.notify();
    }

    /// Close the quick input; focus goes back to the active editor.
    pub fn close_quick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick.take().is_none() {
            return;
        }
        self.context.set_bool("inQuickOpen", false);
        match self.active_view() {
            Some(view) => window.focus(&view.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    pub fn accept_quick(&mut self, cx: &mut Context<Self>) {
        if let Some(q) = &self.quick {
            q.picker.update(cx, |p, cx| p.accept(cx));
        }
    }

    fn on_quick_event(&mut self, ev: QuickPickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            QuickPickEvent::QueryChanged(q) => self.refresh_quick(q, cx),
            QuickPickEvent::Accepted(row) => self.accept_quick_row(row, window, cx),
            QuickPickEvent::ActiveChanged(_) => {}
            QuickPickEvent::Dismissed => self.close_quick(window, cx),
        }
    }

    /// Re-filter the open quick input for `query`.
    fn refresh_quick(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        let (items, rows) = match &q.kind {
            QuickKind::OpenRecent { entries } => recent_items(entries, &query, cx),
        };
        let picker = q.picker.clone();
        if let Some(q) = &mut self.quick {
            q.rows = rows;
        }
        picker.update(cx, |p, cx| p.set_items(items, Some(0), cx));
    }

    fn accept_quick_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        let Some(&ix) = q.rows.get(row) else { return };
        match &q.kind {
            QuickKind::OpenRecent { entries } => {
                let entry = entries[ix].clone();
                self.close_quick(window, cx);
                if !entry.path.exists() {
                    // VS Code drops a recent entry that no longer exists when it is picked.
                    folder::update_storage(cx, |s| s.remove_recent(&entry.path));
                    self.show_error(format!(
                        "Unable to open '{}': the path does not exist.",
                        folder::folder_name(&entry.path)
                    ));
                    cx.notify();
                    return;
                }
                self.open_file_or_folder(entry.path, window, cx);
            }
        }
    }

    /// `workbench.action.openRecent` (Ctrl+R).
    pub fn open_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let storage = folder::storage(cx).cloned().unwrap_or_default();
        let current = self.folder.clone();
        let entries = storage
            .recent_folders
            .iter()
            .filter(|p| Some(*p) != current.as_ref())
            .map(|p| RecentEntry {
                path: p.clone(),
                is_folder: true,
            })
            .chain(storage.recent_files.iter().map(|p| RecentEntry {
                path: p.clone(),
                is_folder: false,
            }))
            .collect();
        self.show_quick(
            OPEN_RECENT_PLACEHOLDER,
            QuickKind::OpenRecent { entries },
            window,
            cx,
        );
    }
}

/// Open Recent rows: name and `~`-relative parent folder, fuzzy-filtered on both, with the
/// "folders & workspaces" and "files" separators on each group's first shown row.
fn recent_items(
    entries: &[RecentEntry],
    query: &str,
    cx: &App,
) -> (Vec<QuickPickItem>, Vec<usize>) {
    let prepared = fuzzy::prepare_query(query);
    let mut items = Vec::new();
    let mut rows = Vec::new();
    let mut last_group = None;
    for (ix, e) in entries.iter().enumerate() {
        let label = folder::folder_name(&e.path);
        let description = e.path.parent().map(folder::tildify).unwrap_or_default();
        let score = fuzzy::score_item(
            ScoredItem {
                label: &label,
                description: &description,
                path: "",
            },
            &prepared,
            true,
        );
        if !prepared.is_empty() && score.score == 0 {
            continue;
        }
        let separator = (last_group != Some(e.is_folder)).then(|| {
            if e.is_folder {
                "folders & workspaces".to_string()
            } else {
                "files".to_string()
            }
        });
        last_group = Some(e.is_folder);
        items.push(QuickPickItem {
            label_highlights: byte_ranges(&label, &score.label_match),
            description_highlights: byte_ranges(&description, &score.description_match),
            icon: if e.is_folder {
                None
            } else {
                file_glyph(&e.path, 13., cx)
            },
            label,
            description: Some(description),
            separator,
            ..QuickPickItem::default()
        });
        rows.push(ix);
    }
    (items, rows)
}
