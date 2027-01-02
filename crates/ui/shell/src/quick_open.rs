//! VS Code's quick access (`workbench.action.quickOpen`, Cmd+P): one quick input whose
//! prefix picks the provider, like `QuickAccessController`: files (no prefix), `>`
//! commands, `:` go to line, `@` go to symbol (`@:` grouped by kind), `#` go to symbol in
//! workspace. Line and symbol picks preview in the active editor and restore it when the
//! picker is cancelled.
use crate::{
    documents::{DocId, update_workbench},
    folder,
    globals::{Commands, KeymapGlobal, ThemeExt, dispatch_command},
    quick_input::{QuickKind, byte_ranges, file_glyph},
    theme_ext::color,
    workbench::{CommandHistory, LastAcceptedInput, Workbench},
};
use gpui::{App, Context, Window};
use nv_icons::Icon;
use nv_keymap::ContextKeys;
use nv_palette::{Glyph, ItemButton, PaletteItem, QuickPickItem, filter_suggested, separators};
use nv_text::{SelRange, Selections};
use nv_workspace::{FileIndex, MAX_FILE_RESULTS, fuzzy, parse_quick_open_query};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

/// The files provider's placeholder (shown while the input is empty).
pub const FILES_PLACEHOLDER: &str =
    "Search files by name (append : to go to line or @ to go to symbol)";
pub const NO_RESULTS: &str = "No matching results";
pub const NO_COMMANDS: &str = "No matching commands";
pub const NO_EDITOR_FOR_LINE: &str = "Open a text editor first to go to a line or an offset.";
pub const NO_EDITOR_FOR_SYMBOL: &str =
    "To go to a symbol, first open a text editor with symbol information.";
pub const NO_MATCHING_SYMBOLS: &str = "No matching editor symbols";
pub const NO_SYMBOLS: &str = "No editor symbols";

/// Which provider the query's prefix selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessMode {
    Files,
    Commands,
    Line,
    Symbols,
    WorkspaceSymbols,
    /// `edt `, `edt active ` and `edt mru `: the open editors.
    Editors,
}

/// The provider for `query` and the text it filters on.
pub fn mode_of(query: &str) -> (AccessMode, &str) {
    if let Some((_, rest)) = crate::editor_picker::scope_of_query(query) {
        (AccessMode::Editors, rest)
    } else if let Some(rest) = query.strip_prefix('>') {
        (AccessMode::Commands, rest)
    } else if let Some(rest) = query.strip_prefix(':') {
        (AccessMode::Line, rest)
    } else if let Some(rest) = query.strip_prefix('@') {
        (AccessMode::Symbols, rest)
    } else if let Some(rest) = query.strip_prefix('#') {
        (AccessMode::WorkspaceSymbols, rest)
    } else {
        (AccessMode::Files, query)
    }
}

/// What an accepted row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessRow {
    File {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
        /// A range's end (line, column): the range is selected.
        end: Option<(u32, u32)>,
    },
    Command(&'static str),
    /// Put the cursor at this byte offset of the active editor.
    Offset(usize),
    /// A workspace symbol: open its file, the cursor at the range's start.
    Symbol {
        path: PathBuf,
        range: Option<nv_lsp::lsp::Range>,
        /// For a symbol without a range: the server that can resolve it, and the symbol.
        resolve: Option<(nv_lsp::ServerId, Box<nv_lsp::lsp::WorkspaceSymbol>)>,
    },
    /// An open editor of the editor switcher.
    Editor(crate::editor_picker::EditorRow),
    /// A message row ("No matching results"): accepting it does nothing.
    None,
}

pub struct Access {
    pub mode: AccessMode,
    pub rows: Vec<AccessRow>,
    /// The active editor when quick access opened, with its cursors and scroll.
    restore: Option<(DocId, Selections, f32)>,
    /// A line or symbol was revealed in the editor (cancel restores it).
    previewed: bool,
    /// Compare Active File With...: the file the picked one is compared with.
    pub(crate) compare_with: Option<PathBuf>,
}

/// `Cmd+P` with `:line[:column]` opens the file there once it is active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingGoto {
    pub path: PathBuf,
    pub line: u32,
    pub column: Option<u32>,
    pub end: Option<(u32, u32)>,
}

/// The folder's file list for Quick Open, built in the background when a folder opens.
pub struct FileIndexState {
    pub index: Option<FileIndex>,
    cancel: Arc<AtomicBool>,
    /// Watcher paths that arrived while the index was building or a batch was being
    /// planned; applied once it is free again.
    pending: Vec<PathBuf>,
    /// A batch is being planned on the background executor (the index's rules are out).
    applying: bool,
}

impl Drop for FileIndexState {
    fn drop(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Workbench {
    /// Open quick access with `prefix` typed (`""` files, `">"` commands, `":"`, `"@"`).
    pub fn quick_access(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        let restore = self.active_document().map(|d| {
            let ed = d.cursor_view().read(cx).editor();
            (d.id, ed.selections().clone(), ed.scroll_row())
        });
        let access = Access {
            mode: mode_of(prefix).0,
            rows: Vec::new(),
            restore,
            previewed: false,
            compare_with: None,
        };
        self.show_quick(FILES_PLACEHOLDER, QuickKind::Access(access), window, cx);
        // `workbench.commandPalette.preserveInput`: the commands picker reopens with what it
        // last accepted (selected after its prefix, so typing replaces it).
        let value = (prefix == ">"
            && crate::settings::app_settings(cx)
                .workbench
                .command_palette_preserve_input)
            .then(|| cx.try_global::<LastAcceptedInput>()?.0.get(prefix).cloned())
            .flatten();
        if let (Some(value), Some(q)) = (&value, &self.quick) {
            let (picker, from) = (q.picker.clone(), prefix.len());
            picker.update(cx, |p, cx| {
                p.set_query(value.clone(), cx);
                p.select_query_from(from, cx);
            });
            self.refresh_quick(value.clone(), cx);
            return;
        }
        if !prefix.is_empty()
            && let Some(q) = &self.quick
        {
            let picker = q.picker.clone();
            picker.update(cx, |p, cx| p.set_query(prefix.to_string(), cx));
            self.refresh_quick(prefix.to_string(), cx);
        }
    }

    /// Items, rows and the focused row for `query`; previews a line in the editor.
    pub(crate) fn access_items(
        &mut self,
        query: &str,
        cx: &mut Context<Self>,
    ) -> (Vec<QuickPickItem>, Vec<AccessRow>, Option<usize>) {
        let (mode, rest) = mode_of(query);
        let mut switched = true;
        if let Some(QuickKind::Access(a)) = self.quick.as_mut().map(|q| &mut q.kind) {
            switched = a.mode != mode;
            a.mode = mode;
        }
        let (items, rows, active) = match mode {
            AccessMode::Files => self.file_items(rest, cx),
            AccessMode::Commands => {
                // Key caps as VS Code's `lookupKeybinding` shows them: in this window's context.
                // The palette has the focus, but the commands that need a provider are
                // listed by the editor it was opened from.
                let mut ctx = self.menu_context(cx);
                if let Some(id) = self.active_document().map(|d| d.id) {
                    let mut editor = nv_keymap::ContextKeys::new();
                    self.write_lsp_context(id, &mut editor, cx);
                    ctx = nv_keymap::ContextKeys::layered(&[&ctx, &editor]);
                }
                let text_editor = self.groups.active_group().active_index().is_some();
                command_items(rest, &ctx, text_editor, cx)
            }
            AccessMode::Editors => {
                let scope = crate::editor_picker::scope_of_query(query)
                    .map_or(crate::editor_picker::Scope::AllByAppearance, |(s, _)| s);
                let (items, rows) = self.editor_pick_items(scope, rest, cx);
                let rows = rows.into_iter().map(AccessRow::Editor).collect();
                (items, rows, Some(0))
            }
            AccessMode::Line => self.line_items(rest, cx),
            AccessMode::Symbols => self.symbol_items(rest, cx),
            // The rows come when the servers answer.
            AccessMode::WorkspaceSymbols => {
                return self.workspace_symbol_items(rest, switched, cx);
            }
        };
        if items.is_empty() {
            let label = match mode {
                AccessMode::Commands => NO_COMMANDS,
                AccessMode::Editors => crate::editor_picker::NO_EDITORS,
                _ => NO_RESULTS,
            };
            return (
                vec![QuickPickItem::new(label)],
                vec![AccessRow::None],
                Some(0),
            );
        }
        (items, rows, active)
    }

    fn file_items(
        &self,
        query: &str,
        cx: &App,
    ) -> (Vec<QuickPickItem>, Vec<AccessRow>, Option<usize>) {
        let q = parse_quick_open_query(query);
        let folder = self.folder.clone().unwrap_or_default();
        let history: Vec<PathBuf> = folder::storage(cx)
            .map(|s| s.editor_history(&folder).to_vec())
            .unwrap_or_default();
        let empty;
        let index = match self.file_index.as_ref().and_then(|s| s.index.as_ref()) {
            Some(index) => index,
            None => {
                empty = FileIndex::from_paths(&folder, Vec::new());
                &empty
            }
        };
        let results = index.search(&q.filter, &history, MAX_FILE_RESULTS);
        let mut items = Vec::new();
        let mut rows = Vec::new();
        for (section, matches) in [
            ("recently opened", results.recent),
            ("file results", results.files),
        ] {
            for (i, m) in matches.into_iter().enumerate() {
                items.push(QuickPickItem {
                    icon: file_glyph(&m.path, 13., cx),
                    label: m.label,
                    label_highlights: m.label_highlights,
                    description: Some(m.description),
                    description_highlights: m.description_highlights,
                    separator: (i == 0).then(|| section.to_string()),
                    ..QuickPickItem::default()
                });
                rows.push(AccessRow::File {
                    path: m.path,
                    line: q.line,
                    column: q.column,
                    end: q.end,
                });
            }
        }
        (items, rows, Some(0))
    }

    fn line_items(
        &mut self,
        query: &str,
        cx: &mut Context<Self>,
    ) -> (Vec<QuickPickItem>, Vec<AccessRow>, Option<usize>) {
        let Some(view) = self.active_view() else {
            return (
                vec![QuickPickItem::new(NO_EDITOR_FOR_LINE)],
                vec![AccessRow::None],
                Some(0),
            );
        };
        let goto = view.read(cx).editor().parse_goto_line(query);
        if let Some(target) = goto.target {
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.reveal_offset_center(target))
            });
            self.mark_previewed();
        }
        let row = goto.target.map_or(AccessRow::None, AccessRow::Offset);
        (vec![QuickPickItem::new(goto.label)], vec![row], Some(0))
    }

    fn symbol_items(
        &mut self,
        query: &str,
        cx: &mut Context<Self>,
    ) -> (Vec<QuickPickItem>, Vec<AccessRow>, Option<usize>) {
        let Some(view) = self.active_view() else {
            return (
                vec![QuickPickItem::new(NO_EDITOR_FOR_SYMBOL)],
                vec![AccessRow::None],
                Some(0),
            );
        };
        let (by_kind, filter) = match query.strip_prefix(':') {
            Some(rest) => (true, rest),
            None => (false, query),
        };
        let symbols = view.update(cx, |v, cx| {
            v.update_editor(cx, |e| e.document_symbols().to_vec())
        });
        let cursor = view.read(cx).editor().selections().primary().head;
        let theme = cx.theme().clone();
        // VS Code: the first word filters names, the rest filters container names.
        let mut words = filter.split_whitespace();
        let name_query = fuzzy::prepare_query(words.next().unwrap_or(""));
        let container_query = fuzzy::prepare_query(&words.collect::<Vec<_>>().join(" "));
        struct Pick {
            index: usize,
            kind: nv_syntax::SymbolKind,
            score: Option<u32>,
            item: QuickPickItem,
            offset: usize,
            range: std::ops::Range<usize>,
        }
        let mut picks = Vec::new();
        for (index, flat) in nv_syntax::flatten(&symbols).into_iter().enumerate() {
            let s = flat.symbol;
            let mut score = None;
            let mut label_highlights = Vec::new();
            let mut description_highlights = Vec::new();
            if !filter.trim().is_empty() {
                let Some((sc, hl)) = fuzzy::score_label(&s.name, &name_query.piece) else {
                    continue;
                };
                score = Some(sc);
                label_highlights = byte_ranges(&s.name, &hl);
                if !container_query.is_empty() {
                    let Some((csc, chl)) = flat
                        .container
                        .and_then(|c| fuzzy::score_label(c, &container_query.piece))
                    else {
                        continue;
                    };
                    score = Some(sc + csc);
                    description_highlights = byte_ranges(flat.container.unwrap_or(""), &chl);
                }
            }
            let icon = Icon::by_name(s.kind.codicon()).map(|i| Glyph {
                font_family: nv_icons::FONT_FAMILY.into(),
                character: i.glyph(),
                size: 16.,
                color: Some(color(&theme, s.kind.color_key())),
                keeps_color: true,
            });
            picks.push(Pick {
                index,
                kind: s.kind,
                score,
                item: QuickPickItem {
                    label: s.name.clone(),
                    label_highlights,
                    description: flat.container.map(str::to_string),
                    description_highlights,
                    icon,
                    ..QuickPickItem::default()
                },
                offset: s.selection_range.start,
                range: s.range.clone(),
            });
        }
        if picks.is_empty() {
            let label = if filter.is_empty() {
                NO_SYMBOLS
            } else {
                NO_MATCHING_SYMBOLS
            };
            return (
                vec![QuickPickItem::new(label)],
                vec![AccessRow::None],
                Some(0),
            );
        }
        let by_score = |a: &Pick, b: &Pick| {
            b.score
                .unwrap_or(0)
                .cmp(&a.score.unwrap_or(0))
                .then(a.index.cmp(&b.index))
        };
        if by_kind {
            picks.sort_by(|a, b| {
                a.kind
                    .group_label()
                    .cmp(b.kind.group_label())
                    .then_with(|| by_score(a, b))
            });
            let mut i = 0;
            while i < picks.len() {
                let kind = picks[i].kind;
                let count = picks[i..].iter().take_while(|p| p.kind == kind).count();
                picks[i].item.separator =
                    Some(kind.group_label().replace("{0}", &count.to_string()));
                i += count;
            }
        } else {
            picks.sort_by(by_score);
            let label = format!("symbols ({})", picks.len());
            picks[0].item.separator = Some(label);
        }
        // With nothing typed, the innermost symbol around the cursor is focused.
        let active = if filter.is_empty() {
            picks
                .iter()
                .rposition(|p| p.range.start <= cursor && cursor <= p.range.end)
                .unwrap_or(0)
        } else {
            0
        };
        let rows = picks.iter().map(|p| AccessRow::Offset(p.offset)).collect();
        let items = picks.into_iter().map(|p| p.item).collect();
        (items, rows, Some(active))
    }

    fn mark_previewed(&mut self) {
        if let Some(QuickKind::Access(a)) = self.quick.as_mut().map(|q| &mut q.kind) {
            a.previewed = true;
        }
    }

    /// The focused symbol row changed: reveal it (`revealRangeInCenter`).
    pub(crate) fn preview_access_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(QuickKind::Access(a)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        if a.mode != AccessMode::Symbols {
            return;
        }
        let Some(AccessRow::Offset(offset)) = a.rows.get(row).cloned() else {
            return;
        };
        if let Some(view) = self.active_view() {
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| e.reveal_offset_center(offset))
            });
            self.mark_previewed();
        }
    }

    /// The picker was cancelled: undo a line or symbol preview.
    pub(crate) fn restore_access_preview(&mut self, cx: &mut Context<Self>) {
        let Some(QuickKind::Access(a)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let Some((id, selections, scroll)) = a.restore.clone().filter(|_| a.previewed) else {
            return;
        };
        if let Some(doc) = self.doc(id) {
            doc.cursor_view().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(selections);
                    e.set_scroll_row(scroll);
                })
            });
        }
    }

    pub(crate) fn quick_access_mut(&mut self) -> Option<&mut Access> {
        match self.quick.as_mut().map(|q| &mut q.kind) {
            Some(QuickKind::Access(a)) => Some(a),
            _ => None,
        }
    }

    /// The commands picker's text, kept for `workbench.commandPalette.preserveInput`.
    fn remember_accepted_input(&mut self, prefix: &str, cx: &mut Context<Self>) {
        let Some(q) = &self.quick else { return };
        let value = q.picker.read(cx).query(cx);
        cx.default_global::<LastAcceptedInput>()
            .0
            .insert(prefix.to_string(), value);
    }

    /// A recent command's button: it leaves the history and the picker stays open, on the
    /// same row (VS Code `TriggerAction.REFRESH_PICKER`).
    pub(crate) fn remove_recent_command(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(QuickKind::Access(a)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let Some(AccessRow::Command(id)) = a.rows.get(row).cloned() else {
            return;
        };
        cx.default_global::<CommandHistory>().remove(id);
        folder::update_storage(cx, |s| s.remove_recent_command(id));
        let picker = self.quick.as_ref().map(|q| q.picker.clone()).expect("open");
        let (query, active) = {
            let p = picker.read(cx);
            (p.query(cx), p.active())
        };
        self.refresh_quick(query, cx);
        picker.update(cx, |p, cx| p.set_active(active, cx));
    }

    pub(crate) fn accept_access_row(
        &mut self,
        row: AccessRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match row {
            AccessRow::None => {}
            AccessRow::Editor(row) => {
                self.close_quick(window, cx);
                self.activate_editor_row(row, window, cx);
            }
            AccessRow::Command(id) => {
                self.remember_accepted_input(">", cx);
                self.close_quick(window, cx);
                let limit = crate::settings::app_settings(cx)
                    .workbench
                    .command_palette_history;
                cx.default_global::<CommandHistory>().push(id, limit);
                folder::update_storage(cx, |s| s.add_recent_command(id, limit));
                dispatch_command(id, &nv_command::Args::none(), window, cx);
            }
            AccessRow::Offset(offset) => {
                self.close_quick(window, cx);
                if let Some(view) = self.active_view() {
                    self.with_selection_source(crate::navigation::SelectionSource::Jump, cx);
                    view.update(cx, |v, cx| v.update_editor(cx, |e| e.go_to_offset(offset)));
                }
            }
            AccessRow::Symbol {
                path,
                range,
                resolve,
            } => {
                self.close_quick(window, cx);
                match (range, resolve) {
                    // `Range.collapseToStart`.
                    (Some(r), _) => {
                        let at = nv_lsp::lsp::Range::new(r.start, r.start);
                        self.reveal_lsp_range_as(
                            path,
                            at,
                            true,
                            crate::navigation::SelectionSource::Jump,
                            window,
                            cx,
                        );
                    }
                    (None, Some((server, symbol))) => {
                        self.workspace_symbol_open(path, server, *symbol, window, cx)
                    }
                    (None, None) => self.open_path(path, window, cx),
                }
            }
            AccessRow::File {
                path,
                line,
                column,
                end,
            } => {
                let compare = match self.quick.as_mut().map(|q| &mut q.kind) {
                    Some(QuickKind::Access(a)) => a.compare_with.take(),
                    _ => None,
                };
                self.close_quick(window, cx);
                if let Some(left) = compare {
                    self.compare_with_picked(left, path, window, cx);
                    return;
                }
                self.pending_goto = line.map(|line| PendingGoto {
                    path: path.clone(),
                    line,
                    column,
                    end,
                });
                self.open_path(path, window, cx);
            }
        }
    }

    /// Apply a `file:line:column` from Quick Open once that file is the active editor.
    pub(crate) fn apply_pending_goto(&mut self, cx: &mut Context<Self>) {
        // A file still loading gets its position when the text arrives.
        let Some((path, view)) = self
            .active_document()
            .filter(|d| !d.loading)
            .and_then(|d| Some((d.path.clone()?, d.cursor_view().clone())))
        else {
            return;
        };
        if self.pending_goto.as_ref().is_none_or(|g| g.path != path) {
            return;
        }
        let Some(goto) = self.pending_goto.take() else {
            return;
        };
        self.with_selection_source(crate::navigation::SelectionSource::Navigation, cx);
        let input = match goto.column {
            Some(c) => format!("{}:{c}", goto.line),
            None => goto.line.to_string(),
        };
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let Some(target) = e.parse_goto_line(&input).target else {
                    return;
                };
                // A range is selected (clamped to the text like the start), revealed at
                // its start.
                let end = goto.end.and_then(|(line, column)| {
                    e.parse_goto_line(&format!("{line}:{column}")).target
                });
                match end {
                    Some(end) if end != target => {
                        e.set_selections(Selections::single(SelRange::new(
                            target.min(end),
                            target.max(end),
                        )));
                        e.reveal_offset_center(target.min(end));
                    }
                    _ => e.go_to_offset(target),
                }
            })
        });
    }

    /// Index the open folder's files for Quick Open on a background thread
    /// (`files.exclude` ∪ `search.exclude`, `search.useIgnoreFiles`).
    pub(crate) fn rebuild_file_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.folder.clone() else {
            self.file_index = None;
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.file_index = Some(FileIndexState {
            index: None,
            cancel: cancel.clone(),
            pending: Vec::new(),
            applying: false,
        });
        let settings = self.settings.settings();
        let exclude =
            nv_workspace::ExcludeSet::union(&[&settings.files.exclude, &settings.search.exclude]);
        let use_ignore_files = settings.search.use_ignore_files;
        let flag = cancel.clone();
        let task = cx
            .background_executor()
            .spawn(async move { FileIndex::build(&root, exclude, use_ignore_files, &flag) });
        cx.spawn_in(window, async move |this, cx| {
            let index = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                let current = wb
                    .file_index
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.cancel, &cancel));
                if current {
                    wb.install_file_index(index, window, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// Take the built index out, leaving the state as while a build is running (so tests can
    /// report changes "during the build").
    pub fn take_built_file_index(&mut self) -> Option<FileIndex> {
        self.file_index.as_mut()?.index.take()
    }

    /// The finished build becomes the index; changes reported meanwhile are applied to it.
    pub fn install_file_index(
        &mut self,
        index: FileIndex,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.file_index else {
            return;
        };
        state.index = Some(index);
        if let Some(q) = &self.quick
            && matches!(q.kind, QuickKind::Access(_))
        {
            let query = q.picker.read(cx).query(cx);
            self.refresh_quick(query, cx);
        }
        self.apply_pending_file_changes(window, cx);
    }

    /// Keep the file index in step with the disk (a watcher batch of changed paths). The
    /// disk is read on the background executor; the UI thread applies the resulting diff.
    pub fn update_file_index(
        &mut self,
        changed: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.file_index else {
            return;
        };
        state.pending.extend_from_slice(changed);
        self.apply_pending_file_changes(window, cx);
    }

    /// Plan the queued paths in the background unless the index is still building or busy
    /// with an earlier batch (it asks again when done).
    fn apply_pending_file_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &mut self.file_index else {
            return;
        };
        if state.applying || state.pending.is_empty() {
            return;
        }
        let Some(rules) = state.index.as_mut().and_then(FileIndex::take_rules) else {
            return;
        };
        state.applying = true;
        let batch = std::mem::take(&mut state.pending);
        let cancel = state.cancel.clone();
        let task = cx.background_executor().spawn(async move {
            let mut rules = rules;
            let plan = rules.plan(&batch);
            (rules, plan)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (rules, plan) = task.await;
            update_workbench(&this, cx, |wb, window, cx| {
                let Some(state) = &mut wb.file_index else {
                    return;
                };
                if !Arc::ptr_eq(&state.cancel, &cancel) {
                    return;
                }
                state.applying = false;
                if plan.rebuild {
                    // An ignore file changed: what it ignores is not known from the diff.
                    let pending = std::mem::take(&mut state.pending);
                    wb.rebuild_file_index(window, cx);
                    if let Some(state) = &mut wb.file_index {
                        state.pending = pending;
                    }
                    return;
                }
                if let Some(index) = &mut state.index {
                    index.restore_rules(rules);
                    index.apply_plan(plan);
                }
                wb.apply_pending_file_changes(window, cx);
            })
            .await;
        })
        .detach();
    }

    /// The indexed files, root-relative (`None` while indexing or without a folder).
    pub fn indexed_files(&self) -> Option<Vec<String>> {
        let index = self.file_index.as_ref()?.index.as_ref()?;
        Some(index.files().map(str::to_string).collect())
    }
}

/// VS Code's `commandPaletteSuggestedCommandIds` (product.json), in its order: the
/// "commonly used" group.
pub const SUGGESTED_COMMANDS: [&str; 11] = [
    "workbench.action.files.openFile",
    "workbench.action.files.openFileFolder",
    "workbench.action.files.openFolder",
    "workbench.action.remote.showMenu",
    "editor.action.formatDocument",
    "editor.action.commentLine",
    "workbench.action.tasks.runTask",
    "workbench.action.openSettings2",
    "workbench.action.selectTheme",
    "workbench.action.openWalkthrough",
    "workbench.action.openIssueReporter",
];

/// The recently used commands, most recent first: this session's, then those remembered
/// from earlier sessions that are still registered (VS Code `CommandsHistory`).
fn command_history(ids: &[&'static str], cx: &App) -> Vec<&'static str> {
    let mut history = cx
        .try_global::<CommandHistory>()
        .map(|h| h.0.clone())
        .unwrap_or_default();
    let stored = folder::storage(cx)
        .map(|s| s.recent_commands.clone())
        .unwrap_or_default();
    for id in stored {
        if let Some(&id) = ids.iter().find(|i| **i == id)
            && !history.contains(&id)
        {
            history.push(id);
        }
    }
    history.truncate(
        crate::settings::app_settings(cx)
            .workbench
            .command_palette_history,
    );
    history
}

/// Whether VS Code's Command Palette lists `id`: its menu entries always, the actions of the
/// focused text editor only while one is open.
fn palette_lists(id: &str, text_editor: bool) -> bool {
    use crate::palette_commands::{Source, get, shown_by_vs_code};
    shown_by_vs_code(id) && (text_editor || get(id).is_none_or(|c| c.source != Source::Editor))
}

/// Commands of built-in extensions (so not in the bundle's palette fixture) that VS Code's
/// palette lists only while a context key is set: the References view's Clear and Refresh.
const EXTENSION_PALETTE_WHEN: [(&str, &str); 2] = [
    ("references-view.clear", "reference-list.hasResult"),
    ("references-view.refresh", "reference-list.hasResult"),
];

/// A recently used command's button (VS Code adds a close button to each of them).
fn remove_from_history_button() -> ItemButton {
    ItemButton {
        glyph: Glyph {
            font_family: nv_icons::FONT_FAMILY.into(),
            character: char::from_u32(Icon::Close.codepoint()).unwrap_or(' '),
            size: 16.,
            color: None,
            keeps_color: false,
        },
        tooltip: REMOVE_FROM_RECENTLY_USED.into(),
    }
}

pub const REMOVE_FROM_RECENTLY_USED: &str = "Remove from Recently Used";

/// `>`: every palette command ranked like VS Code's (recently used, commonly used, then
/// the rest), with keybindings.
fn command_items(
    query: &str,
    ctx: &ContextKeys,
    text_editor: bool,
    cx: &App,
) -> (Vec<QuickPickItem>, Vec<AccessRow>, Option<usize>) {
    let commands = &cx.global::<Commands>().0;
    let keymap = &cx.global::<KeymapGlobal>().keymap;
    let extensions = cx.try_global::<crate::extensions::Extensions>();
    let palette_items: Vec<PaletteItem> = commands
        .iter()
        .filter(|e| {
            if let Some(listed) = extensions.and_then(|x| x.commands.lists(e.meta.id.0, ctx)) {
                return listed;
            }
            (palette_lists(e.meta.id.0, text_editor)
                && crate::palette_commands::when_holds(e.meta.id.0, ctx))
                || EXTENSION_PALETTE_WHEN
                    .iter()
                    .any(|(id, key)| *id == e.meta.id.0 && ctx.is_true(key))
                || crate::git_remote::palette_lists(e.meta.id.0, ctx)
        })
        .map(|e| PaletteItem {
            id: e.meta.id.0,
            label: crate::focus_views::palette_label(e.meta.id.0, ctx)
                .map_or_else(|| e.meta.display_title(), str::to_string),
            category: e.meta.category,
            keybinding: keymap
                .primary_binding_for(e.meta.id.0, ctx)
                .map(|k| nv_keymap::mac_label(&k)),
        })
        .collect();
    let ids: Vec<&'static str> = palette_items.iter().map(|i| i.id).collect();
    let history = command_history(&ids, cx);
    let matches = filter_suggested(query, &palette_items, &history, &SUGGESTED_COMMANDS);
    let groups = separators(&matches);
    let mut items = Vec::with_capacity(matches.len());
    let mut rows = Vec::with_capacity(matches.len());
    for (m, group) in matches.into_iter().zip(groups) {
        let it = &palette_items[m.ix];
        items.push(QuickPickItem {
            label: it.label.clone(),
            label_highlights: m.highlights,
            description: m.show_id.then(|| it.id.to_string()),
            keybinding: it.keybinding.clone(),
            separator: group.map(str::to_string),
            button: m.recent.then(remove_from_history_button),
            ..QuickPickItem::default()
        });
        rows.push(AccessRow::Command(it.id));
    }
    (items, rows, Some(0))
}
