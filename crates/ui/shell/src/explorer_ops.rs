//! Explorer file operations, VS Code style: New File / New Folder and Rename in an inline
//! box in the tree (validated as you type, Enter or focus loss commits, Escape cancels),
//! Delete to the Trash or permanently after VS Code's confirmation, and moving entries by
//! drag and drop. Open editors follow renamed and moved files.
use crate::commands::register_on_workbench as register;
use crate::{
    documents::{DocId, dedupe_key, update_workbench},
    globals::{AppHandler, ThemeExt},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    App, Context, Entity, Focusable, KeyDownEvent, PromptLevel, SharedString, Subscription, Window,
    prelude::*,
};
use nv_command::Registry;
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use nv_workspace::{EntryKind, NameProblem, OpError, Severity};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

/// What the inline box is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// A new entry in `parent`.
    New {
        parent: PathBuf,
        folder: bool,
    },
    Rename {
        path: PathBuf,
    },
}

pub struct ExplorerEdit {
    pub kind: EditKind,
    pub input: Entity<TextInput>,
    /// The name's problem as typed (errors block Enter; warnings do not).
    pub problem: Option<NameProblem>,
    _subscriptions: [Subscription; 2],
}

/// A tree entry being dragged.
#[derive(Clone, Debug)]
pub struct DraggedEntry {
    pub path: PathBuf,
    pub name: SharedString,
}

impl Render for DraggedEntry {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        gpui::div()
            .px(gpui::px(8.))
            .py(gpui::px(2.))
            .rounded(gpui::px(4.))
            .bg(color(t, "list.activeSelectionBackground"))
            .text_color(color(t, "list.activeSelectionForeground"))
            .text_size(gpui::px(13.))
            .child(self.name.clone())
    }
}

fn input_style(cx: &App) -> TextInputStyle {
    let t = cx.theme();
    TextInputStyle {
        background: color(t, "input.background"),
        foreground: color(t, "input.foreground"),
        placeholder: color(t, "input.placeholderForeground"),
        selection: color(t, "editor.selectionBackground"),
        cursor: color(t, "editorCursor.foreground"),
    }
}

/// The part of a file name VS Code preselects for rename: up to the last `.` (all of a
/// folder's name, or of a dotfile's).
pub fn rename_selection(name: &str, is_dir: bool) -> std::ops::Range<usize> {
    if is_dir {
        return 0..name.len();
    }
    match name.rfind('.') {
        Some(0) | None => 0..name.len(),
        Some(i) => 0..i,
    }
}

impl Workbench {
    /// The folder a new entry goes in: the selected folder, the selected file's folder,
    /// else the root.
    fn new_entry_parent(&self) -> Option<PathBuf> {
        let tree = &self.explorer.as_ref()?.tree;
        Some(match tree.selected() {
            Some(sel) if tree.kind(sel) == Some(EntryKind::Dir) => sel.to_path_buf(),
            Some(sel) => sel.parent().unwrap_or(tree.root()).to_path_buf(),
            None => tree.root().to_path_buf(),
        })
    }

    /// `explorer.newFile` / `explorer.newFolder`.
    pub fn start_new_entry(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.start_new_entry_in(folder, None, window, cx)
    }

    /// New File / New Folder in `target` (a menu's resource; its folder when it is a file),
    /// or where the selection says.
    pub fn start_new_entry_in(
        &mut self,
        folder: bool,
        target: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_target = target.and_then(|t| {
            let tree = &self.explorer.as_ref()?.tree;
            (t == tree.root() || tree.contains(&t)).then(|| {
                if t == tree.root() || tree.kind(&t) == Some(EntryKind::Dir) {
                    t
                } else {
                    t.parent().unwrap_or(tree.root()).to_path_buf()
                }
            })
        });
        let Some(parent) = in_target.or_else(|| self.new_entry_parent()) else {
            return;
        };
        self.sidebar_visible = true;
        self.sidebar_view = crate::search_view::SidebarView::Explorer;
        if let Some(e) = &mut self.explorer
            && e.tree.expand(&parent)
        {
            self.load_dir(parent.clone(), window, cx);
        }
        self.begin_edit(EditKind::New { parent, folder }, "", window, cx);
    }

    /// `renameFile` (Enter in the tree on macOS).
    pub fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tree) = self.explorer.as_ref().map(|e| &e.tree) else {
            return;
        };
        let Some(path) = tree.selected().map(Path::to_path_buf) else {
            return;
        };
        let is_dir = tree.kind(&path) == Some(EntryKind::Dir);
        let name = crate::folder::folder_name(&path);
        let select = rename_selection(&name, is_dir);
        self.begin_edit(EditKind::Rename { path }, &name, window, cx);
        if let Some(edit) = self.explorer.as_ref().and_then(|e| e.edit.as_ref()) {
            edit.input.update(cx, |i, cx| i.select_range(select, cx));
        }
    }

    fn begin_edit(
        &mut self,
        kind: EditKind,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let style = input_style(cx);
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", style, cx);
            input.set_text(text.to_string(), cx);
            input
        });
        let changed = cx.subscribe(&input, |wb, _, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                wb.validate_edit(cx);
            }
        });
        // Focus leaving the box commits a valid name and cancels otherwise, like VS Code.
        let blurred = cx.on_blur(&input.focus_handle(cx), window, |wb, window, cx| {
            // The box's own menu has the focus for a moment.
            if !wb.input_menu_open() {
                wb.finish_edit(true, window, cx);
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        if let Some(e) = &mut self.explorer {
            e.edit = Some(ExplorerEdit {
                kind,
                input,
                problem: None,
                _subscriptions: [changed, blurred],
            });
        }
        self.validate_edit(cx);
        cx.notify();
    }

    fn validate_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.explorer.as_mut().and_then(|e| e.edit.as_mut()) else {
            return;
        };
        let name = edit.input.read(cx).text().to_string();
        edit.problem = match &edit.kind {
            EditKind::New { parent, .. } => nv_workspace::validate_name(parent, &name, None),
            EditKind::Rename { path } => {
                let parent = path.parent().unwrap_or(Path::new("/"));
                nv_workspace::validate_name(parent, &name, Some(path))
            }
        };
        cx.notify();
    }

    /// Enter / Escape in the inline box.
    pub(crate) fn on_edit_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev.keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                let blocked = self
                    .explorer
                    .as_ref()
                    .and_then(|e| e.edit.as_ref())
                    .and_then(|e| e.problem.as_ref())
                    .is_some_and(|p| p.severity() == Severity::Error);
                if !blocked {
                    self.finish_edit(true, window, cx);
                }
            }
            "escape" => {
                cx.stop_propagation();
                self.finish_edit(false, window, cx);
            }
            _ => {}
        }
    }

    /// End the inline edit; `commit` creates or renames when the name is acceptable.
    pub(crate) fn finish_edit(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(explorer) = self.explorer.as_mut() else {
            return;
        };
        let workspace = explorer.tree.root().to_path_buf();
        let Some(edit) = explorer.edit.take() else {
            return;
        };
        let name = edit.input.read(cx).text().to_string();
        let acceptable = edit
            .problem
            .as_ref()
            .is_none_or(|p| p.severity() == Severity::Warning);
        let unchanged = matches!(&edit.kind, EditKind::Rename { path } if crate::folder::folder_name(path) == name);
        if !commit || !acceptable || unchanged {
            window.focus(&self.explorer_focus, cx);
            cx.notify();
            return;
        }
        // The old identity, taken while the entry is there under its old name: after a
        // case-only rename the same entry resolves to the new case.
        let from_key = match &edit.kind {
            EditKind::Rename { path } => Some(crate::documents::entry_key(path)),
            EditKind::New { .. } => None,
        };
        // Writes of the documents at the entry stop now, before the file moves, and what the
        // documents knew of their files is compared with the files as they are.
        let before = match &edit.kind {
            EditKind::Rename { path } => {
                let key = from_key.as_deref().unwrap_or(path);
                stamp_documents(self.begin_move(path, key))
            }
            EditKind::New { .. } => Vec::new(),
        };
        let result = match &edit.kind {
            EditKind::New { parent, folder } => {
                let r = if *folder {
                    nv_workspace::create_folder(parent, &name)
                } else {
                    nv_workspace::create_file(parent, &name)
                };
                r.map(|p| (parent.clone(), None, p))
            }
            EditKind::Rename { path } => nv_workspace::rename(path, &name, &workspace).map(|p| {
                (
                    path.parent().unwrap_or(Path::new("/")).to_path_buf(),
                    Some(path.clone()),
                    p,
                )
            }),
        };
        match result {
            Ok((parent, from, to)) => {
                if let (Some(from), Some(from_key)) = (&from, &from_key) {
                    self.repoint_documents(from, from_key, &to, &before, window, cx);
                    self.sync_editor_state(window, cx);
                }
                // Names with `/` create folders on the way: the parent's listing shows the
                // first one, and the reveal loads the rest.
                if let Some(e) = &mut self.explorer {
                    e.pending_reveal = Some(to.clone());
                }
                self.load_dir(parent, window, cx);
                // Quick Open's index learns the new name now, not when the watcher fires.
                let changed: Vec<PathBuf> = from.iter().cloned().chain([to.clone()]).collect();
                self.update_file_index(&changed, window, cx);
                let new_file = matches!(edit.kind, EditKind::New { folder: false, .. });
                if new_file {
                    self.open_path(to, window, cx);
                } else {
                    window.focus(&self.explorer_focus, cx);
                }
            }
            Err(err) => {
                if let EditKind::Rename { path } = &edit.kind {
                    self.end_move_of(path, &before, window, cx);
                }
                self.show_op_error(err, window, cx);
            }
        }
        cx.notify();
    }

    /// The move of `from` that `before` was taken for did not happen: the saves it held back
    /// run, and the entry is free again.
    pub(crate) fn end_move_of(
        &mut self,
        from: &Path,
        before: &[(crate::documents::DocId, Option<nv_fs::DiskStamp>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_moving_entry(from);
        let ids: Vec<_> = before.iter().map(|(id, _)| *id).collect();
        self.end_move(&ids, window, cx);
    }

    fn release_moving_entry(&mut self, from: &Path) {
        if let Some(at) = self.moving_entries.iter().position(|p| p == from) {
            self.moving_entries.remove(at);
        }
    }

    /// Whether an Explorer rename or move of `path`, or of a folder above it, is under way.
    pub(crate) fn is_moving(&self, path: &Path) -> bool {
        self.moving_entries.iter().any(|m| path.starts_with(m))
    }

    pub(crate) fn show_op_error(
        &mut self,
        err: OpError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::warn!(%err, "file operation failed");
        self.show_error(err.to_string());
        window.focus(&self.explorer_focus, cx);
    }

    /// Open documents at or under `from` (which was just moved) now live under `to` (and
    /// take its name): by their path, or by the resolved identity of their file, so an
    /// editor opened through a symlink or in another letter case follows too. Their identity
    /// moves as well, so a file created later at the old name opens on its own. `from_key`
    /// is `from`'s [`entry_key`](crate::documents::entry_key) from before the move.
    /// The file was renamed: its language follows the new name (`foo.txt` → `foo.rs`
    /// highlights as Rust), the text, selection and undo history stay.
    pub(crate) fn redetect_language(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(doc) = self.doc(id) else { return };
        // A language the user chose stays.
        if doc.language_override.is_some() {
            return;
        }
        let Some(path) = doc.path.clone() else { return };
        let language = if doc.meta.syntax_disabled {
            None
        } else {
            let first = doc
                .primary_view()
                .read(cx)
                .editor()
                .rope()
                .line_text(0)
                .into_owned();
            self.detect_language(Some(&path), &first)
        };
        // Unchanged: leave the syntax tree alone.
        let current = doc.primary_view().read(cx).editor().language().id;
        if language
            .as_ref()
            .map_or(nv_editor::PLAIN_TEXT.id, |l| l.config.id)
            == current
        {
            return;
        }
        // The language, its syntax tree and its brackets live in each view's editor.
        doc.for_each_editor(cx, |e| e.set_language(language.clone()));
    }

    /// `files.associations` (or the language table) changed: every file document whose
    /// language the user did not choose follows it, as VS Code's language selection does on
    /// `languageService.onDidChange`.
    pub(crate) fn redetect_languages(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| {
                !d.loading
                    && d.path.is_some()
                    && d.language_override.is_none()
                    && d.diff.is_none()
                    && d.pane.is_none()
            })
            .map(|d| d.id)
            .collect();
        for id in ids {
            self.redetect_language(id, cx);
        }
    }

    /// Point the documents at `from` (and under it) at `to`, as an Explorer rename or move
    /// does. A seam for tests of what happens meanwhile; `from_key` is
    /// [`entry_key`](crate::documents::entry_key) of `from` from before it moved.
    #[doc(hidden)]
    pub fn repoint_documents_for_test(
        &mut self,
        from: &Path,
        from_key: &Path,
        to: &Path,
        before: &[(crate::documents::DocId, Option<nv_fs::DiskStamp>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.repoint_documents(from, from_key, to, before, window, cx);
    }

    /// The move that `before` (from [`begin_move_for_test`](Self::begin_move_for_test))
    /// began failed. For tests.
    #[doc(hidden)]
    pub fn end_move_for_test(
        &mut self,
        from: &Path,
        before: &[(crate::documents::DocId, Option<nv_fs::DiskStamp>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_move_of(from, before, window, cx);
    }

    /// What a move does first, for tests: stops the writes of the documents at `from` and
    /// reads their files' stamps, as they are right before the file moves.
    #[doc(hidden)]
    pub fn begin_move_for_test(
        &mut self,
        from: &Path,
        from_key: &Path,
    ) -> Vec<(crate::documents::DocId, Option<nv_fs::DiskStamp>)> {
        stamp_documents(self.begin_move(from, from_key))
    }

    /// The entry at `from` is about to move: a write in flight for a document there must
    /// not replace the file or put it back at its old path, so it is dropped now, before the
    /// file changes places, and no write of theirs starts until the move is over. Returns
    /// the documents there, with the path to read the stamp from when they know it.
    pub(crate) fn begin_move(
        &mut self,
        from: &Path,
        from_key: &Path,
    ) -> Vec<(crate::documents::DocId, Option<PathBuf>)> {
        self.moving_entries.push(from.to_path_buf());
        let mut at = Vec::new();
        for doc in &mut self.documents {
            if doc.path_after_move(from, from_key, from).is_none() {
                continue;
            }
            doc.abandon_saves_for_move(from);
            doc.hold_saves_for_move();
            let known = doc.path.clone().filter(|_| doc.disk.is_some());
            at.push((doc.id, known));
        }
        at
    }

    pub(crate) fn repoint_documents(
        &mut self,
        from: &Path,
        from_key: &Path,
        to: &Path,
        before: &[(crate::documents::DocId, Option<nv_fs::DiskStamp>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_moving_entry(from);
        self.nav_path_renamed(from, from_key, to);
        // The agent's changes to it are still reviewed, at the new path.
        self.agent_panel
            .update(cx, |panel, cx| panel.path_moved(from, to, cx));
        // Quick Open's history follows the file.
        if let Some(folder) = self.folder.clone() {
            crate::folder::update_storage(cx, |s| s.rename_editor_history(&folder, from, to));
        }
        let mut moved = Vec::new();
        let mut rekeyed = Vec::new();
        for doc in &mut self.documents {
            let Some(path) = doc.path_after_move(from, from_key, to) else {
                continue;
            };
            // Its backup is under the old path: it moves to the new one.
            if let Some(old) = doc.path.clone() {
                rekeyed.push((doc.id, nv_workspace::backup::BackupKey::File(old)));
            }
            if doc.key.is_some() {
                doc.key = Some(dedupe_key(&path));
            }
            // A write in flight must not put the file back where it was.
            doc.retarget_saves(doc.path.clone().as_deref(), from, to, &path);
            doc.path = Some(path);
            moved.push(doc.id);
        }
        for (id, old) in rekeyed {
            self.backup_key_changed(id, Some(old), cx);
            if self.doc(id).is_some_and(|d| d.is_dirty(cx)) {
                self.schedule_backup(id, window, cx);
            }
        }
        // A move across volumes copies the file, which gives it a new modification time:
        // take its stamp again, or the first save would find the file "newer".
        // Only a document whose stamp was the file's stamp just before the move: a file
        // someone else changed before it moved is still newer than what the document read,
        // and its save asks.
        let restamp: Vec<(crate::documents::DocId, PathBuf, nv_fs::DiskStamp)> = moved
            .iter()
            .filter_map(|id| {
                let d = self.doc(*id)?;
                let known = d.disk?;
                let current = before.iter().find(|(b, _)| b == id)?.1;
                (current == Some(known)).then_some((*id, d.path.clone()?, known))
            })
            .collect();
        // Saves held back by the move run once the new stamps are in: a stamp from before
        // would make the first one "newer on disk".
        let waiting: Vec<_> = before.iter().map(|(id, _)| *id).collect();
        if restamp.is_empty() {
            self.end_move(&waiting, window, cx);
        } else {
            let task = cx.background_executor().spawn(async move {
                restamp
                    .into_iter()
                    .map(|(id, path, known)| {
                        let stamp = nv_fs::stamp(&path);
                        (id, path, known, stamp)
                    })
                    .collect::<Vec<_>>()
            });
            cx.spawn_in(window, async move |this, cx| {
                let stamps = task.await;
                update_workbench(&this, cx, |wb, window, cx| {
                    for (id, path, known, stamp) in stamps {
                        if let Some(d) = wb.doc_mut(id)
                            && d.path.as_ref() == Some(&path)
                            && d.disk == Some(known)
                            && stamp.is_some()
                        {
                            d.disk = stamp;
                        }
                    }
                    wb.end_move(&waiting, window, cx);
                })
                .await;
            })
            .detach();
        }
        for id in moved {
            if self.doc(id).is_some_and(|d| d.stream.is_some()) {
                // A rename mid-stream cancels the old stream and reads the new path; never
                // apply the old path's remaining batches to the renamed document.
                let current = self.doc(id).and_then(|d| d.path.clone());
                self.cancel_stream(id);
                if let Some(current) = current {
                    self.spawn_open_load(id, current, false, window, cx);
                }
            }
            self.refresh_name(id, cx);
            self.redetect_language(id, cx);
            // The servers know the document by its path: the old URI closes and the new
            // one opens with the editor's text (VS Code: didClose, then didOpen, after a
            // move), so requests and edits name a document the server has.
            self.lsp_open(id, cx);
        }
        cx.notify();
    }

    /// `moveFileToTrash` (Cmd+Backspace) and `deleteFile` (Alt+Cmd+Backspace), confirmed
    /// with VS Code's dialog. With unsaved editors at or under the entry, VS Code's
    /// "unsaved changes" warning is the confirmation, and those editors close with it.
    pub fn delete_selected(&mut self, trash: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tree) = self.explorer.as_ref().map(|e| &e.tree) else {
            return;
        };
        let Some(path) = tree.selected().map(Path::to_path_buf) else {
            return;
        };
        let is_dir = tree.kind(&path) == Some(EntryKind::Dir);
        let name = crate::folder::folder_name(&path);
        let dirty = self.dirty_documents_under(&path, cx);
        let button = if trash { "Move to Trash" } else { "Delete" };
        let (message, detail, level) = if !dirty.is_empty() {
            (
                dirty_message("deleting", &name, is_dir, dirty.len()),
                "Your changes will be lost if you don't save them.",
                PromptLevel::Warning,
            )
        } else if trash {
            (
                if is_dir {
                    format!("Are you sure you want to delete '{name}' and its contents?")
                } else {
                    format!("Are you sure you want to delete '{name}'?")
                },
                "You can restore this file from the Trash.",
                PromptLevel::Info,
            )
        } else {
            (
                if is_dir {
                    format!(
                        "Are you sure you want to permanently delete '{name}' and its contents?"
                    )
                } else {
                    format!("Are you sure you want to permanently delete '{name}'?")
                },
                "This action is irreversible!",
                PromptLevel::Warning,
            )
        };
        // `explorer.confirmDelete` off: the Trash takes it without asking (a permanent
        // delete and unsaved changes always ask).
        let ask = delete_needs_confirmation(
            trash,
            !dirty.is_empty(),
            self.settings.settings().explorer.confirm_delete,
        );
        let answer = if ask {
            window.prompt(level, &message, Some(detail), &[button, "Cancel"], cx)
        } else {
            let (tx, rx) = futures::channel::oneshot::channel();
            let _ = tx.send(0);
            rx
        };
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let Some(workspace) = update_workbench(&this, cx, |wb, _, _| wb.explorer_root())
                .await
                .flatten()
            else {
                return;
            };
            // The disk work is off the UI thread; the tree and editors follow its result.
            let (target, root) = (path.clone(), workspace.clone());
            let result = cx
                .background_executor()
                .spawn(async move {
                    if trash {
                        nv_workspace::move_to_trash(&target, &root)
                    } else {
                        nv_workspace::delete_permanently(&target, &root)
                    }
                })
                .await;
            update_workbench(&this, cx, |wb, window, cx| {
                // The folder was switched meanwhile: this tree is another one.
                if wb.explorer_root().as_deref() != Some(workspace.as_path()) {
                    return;
                }
                match result {
                    Ok(()) => {
                        let parent = path.parent().map(Path::to_path_buf);
                        // The row after the deleted one, whatever was selected meanwhile.
                        if let Some(e) = &mut wb.explorer {
                            e.tree.select_after_deleting(&path);
                        }
                        // Their changes are lost, as the warning said.
                        for id in dirty {
                            wb.forget_document(id);
                        }
                        if let Some(folder) = wb.folder.clone() {
                            crate::folder::update_storage(cx, |s| {
                                s.forget_editor_history_under(&folder, &path)
                            });
                        }
                        wb.sync_editor_state(window, cx);
                        let changed = vec![path.clone()];
                        wb.on_disk_changes(&changed, false, window, cx);
                        if let Some(parent) = parent {
                            wb.load_dir(parent, window, cx);
                        }
                    }
                    Err(err) => wb.show_op_error(err, window, cx),
                }
            })
            .await;
        })
        .detach();
    }

    /// An entry dropped on folder `target`: confirm, then move (asking again to replace an
    /// entry of the same name).
    pub(crate) fn drop_entry(
        &mut self,
        from: PathBuf,
        target: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Already there, or into its own subtree (VS Code offers no drop target there).
        if from.parent() == Some(target.as_path()) || target.starts_with(&from) {
            return;
        }
        let message = format!(
            "Are you sure you want to move '{}' into '{}'?",
            crate::folder::folder_name(&from),
            crate::folder::folder_name(&target)
        );
        // `explorer.confirmDragAndDrop` off: the move happens at once.
        let answer = self
            .settings
            .settings()
            .explorer
            .confirm_drag_and_drop
            .then(|| window.prompt(PromptLevel::Info, &message, None, &["Move", "Cancel"], cx));
        self.move_entry(from, target, answer, false, window, cx);
    }

    /// Move `from` into folder `target` once `confirmed` (when there is one) is answered
    /// "Move"; asks again before replacing an entry of the same name. A `pasted` file
    /// opens afterwards, as after a paste in VS Code.
    pub(crate) fn move_entry(
        &mut self,
        from: PathBuf,
        target: PathBuf,
        confirmed: Option<futures::channel::oneshot::Receiver<usize>>,
        pasted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = confirmed
                && answer.await != Ok(0)
            {
                return;
            }
            let from_key = crate::documents::entry_key(&from);
            let Some((workspace, pending)) = update_workbench(&this, cx, |wb, _, _| {
                let root = wb.explorer_root()?;
                Some((root, wb.begin_move(&from, &from_key)))
            })
            .await
            .flatten() else {
                return;
            };
            let (moved, before) = {
                let (from, target, root) = (from.clone(), target.clone(), workspace.clone());
                cx.background_executor()
                    .spawn(async move {
                        let before = stamp_documents(pending);
                        (nv_workspace::move_into(&from, &target, false, &root), before)
                    })
                    .await
            };
            let conflict = update_workbench(&this, cx, |wb, window, cx| {
                if wb.explorer_root().as_deref() != Some(workspace.as_path()) {
                    wb.end_move_of(&from, &before, window, cx);
                    return None;
                }
                if moved.is_err() {
                    // Nothing moved: the saves held back for it run, before any question.
                    wb.end_move_of(&from, &before, window, cx);
                }
                match moved {
                    Ok(to) => {
                        wb.after_move(
                            MovedFrom {
                                path: &from,
                                key: &from_key,
                                before: &before,
                            },
                            &target,
                            to.clone(),
                            window,
                            cx,
                        );
                        if pasted {
                            wb.open_pasted(to, window, cx);
                        }
                        None
                    }
                    Err(OpError::Conflict { name, .. }) => {
                        // Unsaved editors of the entry that would be replaced are lost with
                        // it: say so, as Delete does.
                        let at = target.join(&name);
                        let dirty = wb.dirty_documents_under(&at, cx);
                        let is_dir = at.is_dir();
                        let (message, detail) = if dirty.is_empty() {
                            (
                                format!("A file or folder with the name '{name}' already exists in the destination folder. Do you want to replace it?"),
                                "This action is irreversible!",
                            )
                        } else {
                            (
                                dirty_message("replacing", &name, is_dir, dirty.len()),
                                "Your changes will be lost if you don't save them.",
                            )
                        };
                        let prompt = window.prompt(
                            PromptLevel::Warning,
                            &message,
                            Some(detail),
                            &["Replace", "Cancel"],
                            cx,
                        );
                        Some((prompt, dirty))
                    }
                    Err(err) => {
                        wb.show_op_error(err, window, cx);
                        None
                    }
                }
            })
            .await
            .flatten();
            let Some((replace, warned)) = conflict else {
                return;
            };
            if replace.await != Ok(0) {
                return;
            }
            let from_key = crate::documents::entry_key(&from);
            let Some((replaced, workspace, pending)) = update_workbench(&this, cx, |wb, _, cx| {
                let workspace = wb.explorer_root()?;
                let replaced = from
                    .file_name()
                    .map(|name| wb.documents_under(&target.join(name)))
                    .unwrap_or_default();
                // Edits made while the question was up were not warned about: keep them.
                let unwarned = replaced.iter().any(|id| {
                    !warned.contains(id) && wb.doc(*id).is_some_and(|d| d.is_dirty(cx))
                });
                (!unwarned).then(|| (replaced, workspace, wb.begin_move(&from, &from_key)))
            })
            .await
            .flatten() else {
                return;
            };
            let (moved, before) = {
                let (from, target, root) = (from.clone(), target.clone(), workspace.clone());
                cx.background_executor()
                    .spawn(async move {
                        let before = stamp_documents(pending);
                        (nv_workspace::move_into(&from, &target, true, &root), before)
                    })
                    .await
            };
            update_workbench(&this, cx, |wb, window, cx| {
                if wb.explorer_root().as_deref() != Some(workspace.as_path()) {
                    wb.end_move_of(&from, &before, window, cx);
                    return;
                }
                match moved {
                    Ok(to) => {
                        // The replaced entry is gone for good, and its editors with it
                        // (the dialog said so): one document per file.
                        for id in replaced {
                            wb.forget_document(id);
                        }
                        wb.after_move(
                            MovedFrom {
                                path: &from,
                                key: &from_key,
                                before: &before,
                            },
                            &target,
                            to.clone(),
                            window,
                            cx,
                        );
                        if pasted {
                            wb.open_pasted(to, window, cx);
                        }
                    }
                    Err(err) => {
                        wb.end_move_of(&from, &before, window, cx);
                        wb.show_op_error(err, window, cx);
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// Open documents of the file or folder at `path` (while it exists): by their path, or
    /// by the resolved identity of their file, so an editor opened through a symlink or in
    /// another letter case (on a case-insensitive volume) counts too. A symlink entry is
    /// the link, not its target: editors open on the target are not under it.
    pub(crate) fn documents_under(&self, path: &Path) -> Vec<DocId> {
        let key = crate::documents::entry_key(path);
        self.documents
            .iter()
            .filter(|d| {
                d.path.as_deref().is_some_and(|p| p.starts_with(path))
                    || d.key.as_deref().is_some_and(|k| k.starts_with(&key))
            })
            .map(|d| d.id)
            .collect()
    }

    /// The unsaved ones among the documents at or under `path`.
    fn dirty_documents_under(&self, path: &Path, cx: &App) -> Vec<DocId> {
        self.documents_under(path)
            .into_iter()
            .filter(|id| self.doc(*id).is_some_and(|d| d.is_dirty(cx)))
            .collect()
    }

    /// The folder shown in the explorer, which file operations never change.
    pub(crate) fn explorer_root(&self) -> Option<PathBuf> {
        self.explorer.as_ref().map(|e| e.tree.root().to_path_buf())
    }

    fn after_move(
        &mut self,
        source: MovedFrom<'_>,
        target: &Path,
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MovedFrom {
            path: from,
            key: from_key,
            before,
        } = source;
        // A moved cut is pasted.
        if self
            .explorer_clipboard
            .as_ref()
            .is_some_and(|c| c.is_cut(from))
        {
            self.explorer_clipboard = None;
        }
        self.repoint_documents(from, from_key, &to, before, window, cx);
        self.sync_editor_state(window, cx);
        if let Some(e) = &mut self.explorer {
            e.tree.expand(target);
            e.pending_reveal = Some(to.clone());
        }
        let changed = vec![from.to_path_buf(), to];
        self.on_disk_changes(&changed, false, window, cx);
        self.load_dir(target.to_path_buf(), window, cx);
        cx.notify();
    }
}

pub fn register_file_op_commands(reg: &mut Registry<AppHandler>) {
    // The Explorer's menu names the folder it was opened on (`{"path": ...}`); the title
    // bar button and the palette go by the selection.
    for (id, title, folder) in [
        ("explorer.newFile", "New File...", false),
        ("explorer.newFolder", "New Folder...", true),
    ] {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: Some("File"),
            },
            Rc::new(move |args: &nv_command::Args, _window, cx| {
                let target = args.get::<PathBuf>("path");
                Workbench::update_active(cx, move |wb, w, cx| {
                    wb.start_new_entry_in(folder, target, w, cx)
                })
            }),
        )
        .expect("unique");
    }
    register(
        reg,
        "renameFile",
        "Rename...",
        None,
        Workbench::start_rename,
    );
    register(reg, "moveFileToTrash", "Delete", None, |wb, w, cx| {
        wb.delete_selected(true, w, cx)
    });
    register(
        reg,
        "deleteFile",
        "Delete Permanently",
        None,
        |wb, w, cx| wb.delete_selected(false, w, cx),
    );
}

/// VS Code's `dirtyMessageFileDelete` / `dirtyMessageFolderOneDelete` /
/// `dirtyMessageFolderDelete`, for whatever `verb` loses the changes.
fn dirty_message(verb: &str, name: &str, is_dir: bool, dirty: usize) -> String {
    match (is_dir, dirty) {
        (false, _) => {
            format!("You are {verb} {name} with unsaved changes. Do you want to continue?")
        }
        (true, 1) => format!(
            "You are {verb} a folder {name} with unsaved changes in 1 file. Do you want to continue?"
        ),
        (true, n) => format!(
            "You are {verb} a folder {name} with unsaved changes in {n} files. Do you want to continue?"
        ),
    }
}

/// What each document in `known` knows of its file is only current if the file has not
/// changed since: the stamp each file has right now, read before the file moves.
pub(crate) fn stamp_documents(
    at: Vec<(crate::documents::DocId, Option<PathBuf>)>,
) -> Vec<(crate::documents::DocId, Option<nv_fs::DiskStamp>)> {
    at.into_iter()
        .map(|(id, path)| (id, path.and_then(|p| nv_fs::stamp(&p))))
        .collect()
}

/// The entry a move came from: its path, its identity from before it moved, and the stamps
/// the documents there were compared with.
struct MovedFrom<'a> {
    path: &'a Path,
    key: &'a Path,
    before: &'a [(crate::documents::DocId, Option<nv_fs::DiskStamp>)],
}

/// `explorer.confirmDelete` off: the Trash takes the entry without asking. A permanent
/// delete and unsaved changes always ask.
#[doc(hidden)]
pub fn delete_needs_confirmation(trash: bool, unsaved: bool, confirm_delete: bool) -> bool {
    !trash || unsaved || confirm_delete
}
