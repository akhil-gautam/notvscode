//! A server's `WorkspaceEdit`, applied as VS Code's bulk edit applies it: every file the
//! edit changes is a document (files nobody has open load in the background and stay in
//! memory, dirty and unsaved), every text edit is checked before any is applied, and the
//! file operations run in the order the server gave, between the text edits around them.

use crate::documents::{DocId, update_workbench};
use crate::workbench::Workbench;
use futures::channel::oneshot;
use gpui::{App, AsyncWindowContext, Context, WeakEntity, Window};
use nv_lsp::lsp;
use nv_lsp::{Change, DocumentEdits, FileOp};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// How the caller hears of the outcome: `Err` carries the reason nothing (or not everything)
/// was applied.
pub type EditDone =
    Box<dyn FnOnce(&mut Workbench, Result<(), String>, &mut Window, &mut Context<Workbench>)>;

/// Workspace edits wait their turn: validating one while another is half applied would
/// check text that is about to change.
#[derive(Default)]
pub(crate) struct EditQueue {
    waiting: VecDeque<(Vec<Change>, EditDone)>,
    busy: bool,
    /// Edits waiting for a file to load.
    loads: Vec<oneshot::Sender<()>>,
}

impl EditQueue {
    pub(crate) fn push(&mut self, changes: Vec<Change>, done: EditDone) {
        self.waiting.push_back((changes, done));
    }

    /// A file finished loading (or failed to).
    pub(crate) fn loaded(&mut self) {
        for tx in self.loads.drain(..) {
            let _ = tx.send(());
        }
    }
}

/// One text-edit step's outcome.
enum TextStep {
    Applied,
    Wait { docs: Vec<DocId> },
}

const CLOSED: &str = "the window closed";

impl Workbench {
    /// Apply `edit`; `done` runs once it has been applied or refused. Open documents change
    /// in their editors, one undo step each; other files open as documents in the
    /// background and change in memory, so they are dirty afterwards and disk is untouched
    /// until they are saved.
    pub fn apply_workspace_edit(
        &mut self,
        edit: &lsp::WorkspaceEdit,
        done: EditDone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changes = match nv_lsp::workspace_edit_changes(edit) {
            Ok(changes) => changes,
            Err(err) => return done(self, Err(err.to_string()), window, cx),
        };
        let Some(lsp) = &mut self.lsp else {
            return done(
                self,
                Err("no language server is running".into()),
                window,
                cx,
            );
        };
        lsp.edits.push(changes, done);
        self.pump_edits(window, cx);
    }

    /// [`apply_workspace_edit`](Self::apply_workspace_edit) for a rename or a code action,
    /// which VS Code applies with `respectAutoSaveConfig`: with `files.refactoring.autoSave`
    /// (on by default) an edit that touches more than one file saves every touched
    /// document, so a multi-file refactoring does not leave dirty tabs behind
    /// (`BulkEditService.apply`, then `_saveAll` of the dirty working copies it touched).
    pub fn apply_refactoring_edit(
        &mut self,
        edit: &lsp::WorkspaceEdit,
        done: EditDone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let touched = nv_lsp::workspace_edit_changes(edit)
            .map(|changes| touched_resources(&changes))
            .unwrap_or_default();
        let save = self.settings.settings().files.refactoring_auto_save && touched.len() > 1;
        self.apply_workspace_edit(
            edit,
            Box::new(move |wb, result, window, cx| {
                if save && result.is_ok() {
                    wb.save_touched(&touched, window, cx);
                }
                done(wb, result, window, cx);
            }),
            window,
            cx,
        );
    }

    /// Save the unsaved documents among `paths` (a renamed file's document is at its new
    /// path, which is among them).
    fn save_touched(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<DocId> = paths
            .iter()
            .filter_map(|p| self.doc_for_any_path(p))
            .filter(|id| self.doc(*id).is_some_and(|d| d.is_dirty(cx)))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for id in dirty {
            self.save_document(id, false, window, cx).detach();
        }
    }

    pub(crate) fn pump_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lsp) = &mut self.lsp else { return };
        if lsp.edits.busy {
            return;
        }
        let Some((changes, done)) = lsp.edits.waiting.pop_front() else {
            return;
        };
        lsp.edits.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = run(&this, cx, &changes).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if let Some(lsp) = &mut wb.lsp {
                    lsp.edits.busy = false;
                }
                done(wb, result, window, cx);
                wb.pump_edits(window, cx);
            })
            .await;
        })
        .detach();
    }

    /// The document of `path`, when it is open and has its text.
    fn loaded_document(&self, path: &Path) -> Option<DocId> {
        self.doc_for_any_path(path)
            .filter(|id| self.doc(*id).is_some_and(|d| !d.loading))
    }

    /// Open the files the text edits change and nobody has open, in the background. Returns
    /// the documents whose text is not there yet, and the ones opened just now (which a
    /// failed edit closes again).
    fn open_for_edit(
        &mut self,
        changes: &[Change],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Vec<DocId>, Vec<DocId>), String> {
        let (mut waiting, mut opened) = (Vec::new(), Vec::new());
        // The files an earlier operation of this edit creates or moves into place have no
        // text to open yet; their edits are checked against what they will hold.
        let mut made: HashSet<PathBuf> = HashSet::new();
        for change in changes {
            match change {
                Change::Op(FileOp::Create { path, .. }) => {
                    made.insert(path.clone());
                }
                Change::Op(FileOp::Rename { from, to, .. }) => {
                    made.remove(from);
                    made.insert(to.clone());
                }
                Change::Op(FileOp::Delete { path, .. }) => {
                    made.remove(path);
                }
                Change::Edits(file) if !made.contains(&file.path) => {
                    let id = match self.doc_for_any_path(&file.path) {
                        Some(id) => id,
                        // Being renamed or moved: a document opened now would sit at the old
                        // name, which the move never repoints and a save would write back.
                        // (An open one follows the move.) Nothing is changed.
                        None if self.is_moving(&file.path) => {
                            // Close what this edit opened already, as any refusal does.
                            self.close_opened(&opened, window, cx);
                            return Err(being_moved(&file.path));
                        }
                        None if file.path.is_file() => {
                            let id = self.open_background(file.path.clone(), window, cx);
                            opened.push(id);
                            id
                        }
                        // Deleted by an earlier operation, or never there: the check says so.
                        None => continue,
                    };
                    if self.doc(id).is_some_and(|d| d.large_file_prompt.is_some()) {
                        let name = self.doc(id).map(|d| d.file_name()).unwrap_or_default();
                        self.close_opened(&opened, window, cx);
                        return Err(format!(
                            "'{name}' is very large and is waiting for confirmation to open"
                        ));
                    }
                    if self.doc(id).is_some_and(|d| d.loading) && !waiting.contains(&id) {
                        waiting.push(id);
                    }
                }
                Change::Edits(_) => {}
            }
        }
        Ok((waiting, opened))
    }

    /// Close the documents a failed edit opened, unless they have changed since.
    fn close_opened(&mut self, opened: &[DocId], window: &mut Window, cx: &mut Context<Self>) {
        for &id in opened {
            if self.doc(id).is_some_and(|d| !d.loading && !d.is_dirty(cx)) {
                self.forget_document(id);
            }
        }
        self.sync_editor_state(window, cx);
    }

    /// Everything that can be known before the first change: each loaded document accepts
    /// its edits, the file operations apply to the files as they will be, and the edits of
    /// a file an operation creates or moves are checked against the text it will then hold.
    fn check_edit(&mut self, changes: &[Change], cx: &mut Context<Self>) -> Result<(), String> {
        let mut exists: HashMap<PathBuf, bool> = HashMap::new();
        // The text of the files the operations made, as the edits so far leave them.
        let mut texts: HashMap<PathBuf, String> = HashMap::new();
        let touched = touched_paths(changes);
        let is = |exists: &HashMap<PathBuf, bool>, path: &Path| {
            exists.get(path).copied().unwrap_or_else(|| path.exists())
        };
        for change in changes {
            match change {
                Change::Edits(file) => {
                    // A move may have started since the edit was accepted (it waited for
                    // files to load): a file nobody has open would get a document at its
                    // old name, so the edit is refused whole. (An open one follows the move.)
                    if self.doc_for_any_path(&file.path).is_none() && self.is_moving(&file.path) {
                        return Err(being_moved(&file.path));
                    }
                    // (A document whose file is gone from disk is still edited.)
                    if !is(&exists, &file.path) && self.doc_for_any_path(&file.path).is_none() {
                        return Err(format!("{}: no such file", file.path.display()));
                    }
                    if let Some(text) = texts.get_mut(&file.path) {
                        let rope = nv_text::Rope::from_str(text.as_str());
                        *text = nv_lsp::apply_text_edits(&rope, &file.edits)
                            .map_err(|e| format!("{}: {e}", file.path.display()))?;
                        continue;
                    }
                    let id = self
                        .loaded_document(&file.path)
                        .ok_or_else(|| format!("{}: cannot open the file", file.path.display()))?;
                    self.check_document(id, file, cx)?;
                    if touched.contains(&file.path) {
                        // A later move carries these edits along.
                        let view = self.doc(id).map(|d| d.primary_view().clone());
                        if let Some(view) = view {
                            let rope = view.read(cx).editor().rope().clone();
                            if let Ok(text) = nv_lsp::apply_text_edits(&rope, &file.edits) {
                                texts.insert(file.path.clone(), text);
                            }
                        }
                    }
                }
                Change::Op(FileOp::Create {
                    path,
                    overwrite,
                    ignore_if_exists,
                }) => {
                    if is(&exists, path) && !overwrite && !ignore_if_exists {
                        return Err(format!("{} already exists", path.display()));
                    }
                    if !is(&exists, path) || *overwrite {
                        texts.insert(path.clone(), String::new());
                    }
                    exists.insert(path.clone(), true);
                }
                Change::Op(FileOp::Rename {
                    from,
                    to,
                    overwrite,
                    ignore_if_exists,
                }) => {
                    if !is(&exists, from) {
                        return Err(format!("{} does not exist", from.display()));
                    }
                    if is(&exists, to) && !overwrite && !ignore_if_exists {
                        return Err(format!("{} already exists", to.display()));
                    }
                    if !(is(&exists, to) && !overwrite) {
                        let carried = texts.remove(from).or_else(|| self.text_of(from, cx));
                        exists.insert(from.clone(), false);
                        exists.insert(to.clone(), true);
                        texts.remove(to);
                        if let Some(text) = carried {
                            texts.insert(to.clone(), text);
                        }
                    }
                }
                Change::Op(FileOp::Delete {
                    path,
                    ignore_if_not_exists,
                    ..
                }) => {
                    if !is(&exists, path) && !ignore_if_not_exists {
                        return Err(format!("{} does not exist", path.display()));
                    }
                    if is(&exists, path) {
                        self.check_delete_keeps_unsaved(path, None, cx)?;
                    }
                    exists.insert(path.clone(), false);
                    texts.remove(path);
                }
            }
        }
        Ok(())
    }

    /// A workspace edit's Delete never discards the user's unsaved text, in this window or
    /// any other: it refuses the file or folder whole before anything is applied. Deliberate
    /// difference from VS Code, whose bulk edit delete (`DeleteFileEdit` `ADe.perform`, 1.139.1
    /// `workbench.desktop.main.js` offset 15137962, called from `FileEditGroup` `J9e` and
    /// `BulkEditService.apply` `bDt` at offsets 15144100 and 15150360) passes deletes straight
    /// to `WorkingCopyFileService.delete` without refusing dirty open working copies.
    ///
    /// `applied` is `None` before any step runs, where every dirty document holds the user's
    /// own unsaved text; on the re-check right before trashing it is `Some` of the steps
    /// already run, so unsaved changes those very steps made to the file are allowed.
    fn check_delete_keeps_unsaved(
        &self,
        path: &Path,
        applied: Option<&[Change]>,
        cx: &App,
    ) -> Result<(), String> {
        let key = crate::documents::entry_key(path);
        let refusal_in = |wb: &Workbench| -> Option<String> {
            wb.documents
                .iter()
                .filter(|d| {
                    d.path.as_deref().is_some_and(|p| p.starts_with(path))
                        || d.key.as_deref().is_some_and(|k| k.starts_with(&key))
                })
                .filter(|d| d.is_dirty(cx))
                .find(|d| !Self::dirtied_only_by_edit(d, applied, cx))
                .map(|d| {
                    format!(
                        "{} has unsaved changes, so it was not deleted.",
                        d.file_name()
                    )
                })
        };
        if let Some(reason) = refusal_in(self) {
            return Err(reason);
        }
        let me = self.window.window_id();
        for w in cx.windows() {
            if w.window_id() == me {
                continue;
            }
            if let Some(other) = w.downcast::<Workbench>()
                && let Ok(other) = other.read(cx)
                && let Some(reason) = refusal_in(other)
            {
                return Err(reason);
            }
        }
        Ok(())
    }

    /// Whether a dirty document's buffer holds just the text `applied` made of it (from
    /// what is on disk now, with the edit's text edits to that file replayed), rather than
    /// unsaved text of the user's own.
    fn dirtied_only_by_edit(
        d: &crate::documents::Document,
        applied: Option<&[Change]>,
        cx: &App,
    ) -> bool {
        let Some(applied) = applied else {
            return false;
        };
        let Some(p) = d.path.as_deref() else {
            return false;
        };
        let Some(mut text) = std::fs::read_to_string(p).ok() else {
            return false;
        };
        for change in applied {
            if let Change::Edits(file) = change
                && file.path == p
            {
                let Ok(next) =
                    nv_lsp::apply_text_edits(&nv_text::Rope::from_str(&text), &file.edits)
                else {
                    return false;
                };
                text = next;
            }
        }
        d.primary_view().read(cx).editor().text() == text
    }

    /// The text of the file at `path`: its document's, else what is on disk.
    fn text_of(&self, path: &Path, cx: &mut Context<Self>) -> Option<String> {
        if let Some(id) = self.loaded_document(path) {
            return Some(self.doc(id)?.primary_view().read(cx).editor().text());
        }
        std::fs::read_to_string(path).ok()
    }

    /// Whether document `id` takes `file`'s edits.
    fn check_document(
        &mut self,
        id: DocId,
        file: &DocumentEdits,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return Err(format!("{}: the file was closed", file.path.display()));
        };
        if view.read(cx).editor().options.read_only {
            return Err(format!(
                "{}: cannot edit in read-only editor",
                file.path.display()
            ));
        }
        if let Some(expected) = file.version {
            // What the server heard last must include the user's latest typing.
            self.lsp_changed(id, cx);
            if self
                .document_version(id)
                .is_some_and(|current| current != expected)
            {
                return Err(format!(
                    "{} has changed in the meantime",
                    nv_lsp::path_to_uri(&file.path).as_str()
                ));
            }
        }
        nv_lsp::check_text_edits(&view.read(cx).editor().rope(), &file.edits)
            .map_err(|e| format!("{}: {e}", file.path.display()))
    }

    /// Apply one step of text edits (already checked up front by `check_edit`). Returns
    /// `Wait` when the document for `file.path` is still loading.
    fn apply_edit_step(
        &mut self,
        file: &DocumentEdits,
        retried: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TextStep, String> {
        let id = match self.doc_for_any_path(&file.path) {
            Some(id) => id,
            // A move started while the edit waited: not opened at the old name.
            None if self.is_moving(&file.path) => return Err(being_moved(&file.path)),
            // Once is enough: a file that did not open does not open on a retry.
            None if file.path.is_file() && !retried => {
                self.open_background(file.path.clone(), window, cx)
            }
            None => {
                return Err(format!("{}: cannot open the file", file.path.display()));
            }
        };
        if self.doc(id).is_some_and(|d| d.large_file_prompt.is_some()) {
            return Err(format!(
                "{}: awaiting large-file confirmation",
                file.path.display()
            ));
        }
        if self.doc(id).is_some_and(|d| d.loading) {
            return Ok(TextStep::Wait { docs: vec![id] });
        }
        self.check_document(id, file, cx)?;
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return Err(format!("{}: the file was closed", file.path.display()));
        };
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                let byte_edits = nv_lsp::text_edits(&ed.rope(), &file.edits);
                ed.apply_edits(&byte_edits)
            })
        })
        .map_err(|e| format!("{}: {e}", file.path.display()))?;
        // The server hears of the edit before it hears the edit was applied.
        self.lsp_changed(id, cx);
        Ok(TextStep::Applied)
    }

    /// The documents under `to` that a rename of `from` onto it replaces. An error when one
    /// has unsaved changes.
    fn check_rename_replaces(
        &self,
        from: &Path,
        to: &Path,
        to_exists: bool,
        cx: &App,
    ) -> Result<Vec<DocId>, String> {
        let moving = self.documents_under(from);
        let replaced: Vec<DocId> = if to_exists {
            self.documents_under(to)
                .into_iter()
                .filter(|id| !moving.contains(id))
                .collect()
        } else {
            Vec::new()
        };
        if let Some(d) = replaced
            .iter()
            .find_map(|id| self.doc(*id).filter(|d| d.is_dirty(cx)))
        {
            return Err(format!(
                "{} has unsaved changes, so it was not replaced.",
                d.file_name()
            ));
        }
        Ok(replaced)
    }
}

fn text_version(d: &crate::documents::Document, cx: &App) -> u64 {
    d.primary_view().read(cx).editor().alternative_version()
}

/// One workspace-edit file operation's disk work runs on a background thread, and this
/// future is awaited before the next step starts, so an edit after an operation never
/// overtakes it and operations keep the server's order. Only the document/window bookkeeping
/// around the disk work runs on the UI thread.
async fn run_file_op(
    this: &WeakEntity<Workbench>,
    cx: &mut AsyncWindowContext,
    op: &FileOp,
    prior: &[Change],
) -> Result<(), String> {
    match op {
        FileOp::Create {
            path,
            overwrite,
            ignore_if_exists,
        } => {
            let p = path.clone();
            let (overwrite, ignore_if_exists) = (*overwrite, *ignore_if_exists);
            let wrote = cx
                .background_executor()
                .spawn(async move {
                    if p.exists() && !overwrite {
                        if ignore_if_exists {
                            return Ok(false);
                        }
                        return Err(format!("{} already exists", p.display()));
                    }
                    if let Some(dir) = p.parent() {
                        std::fs::create_dir_all(dir)
                            .map_err(|e| format!("{}: {e}", dir.display()))?;
                    }
                    std::fs::write(&p, "").map_err(|e| format!("{}: {e}", p.display()))?;
                    Ok(true)
                })
                .await?;
            if wrote {
                let path = path.clone();
                update_workbench(this, cx, move |wb, window, cx| {
                    wb.on_disk_changes(&[path], false, window, cx);
                })
                .await
                .ok_or(CLOSED)?;
            }
            Ok(())
        }
        FileOp::Rename {
            from,
            to,
            overwrite,
            ignore_if_exists,
        } => {
            let (from_bg, to_bg) = (from.clone(), to.clone());
            let (to_exists, from_key) = cx
                .background_executor()
                .spawn(async move { (to_bg.exists(), crate::documents::entry_key(&from_bg)) })
                .await;
            if to_exists && !*overwrite && !*ignore_if_exists {
                return Err(format!("{} already exists", to.display()));
            }
            if to_exists && !*overwrite {
                return Ok(());
            }
            let (from_ui, to_ui, key_ui) = (from.to_path_buf(), to.to_path_buf(), from_key.clone());
            let pending = update_workbench(this, cx, move |wb, _, cx| {
                // Closed now, while they are known to have no unsaved text: text typed into
                // them during the disk work would have no file to go to.
                for id in wb.check_rename_replaces(&from_ui, &to_ui, to_exists, cx)? {
                    wb.forget_document(id);
                }
                Ok::<_, String>(wb.begin_move(&from_ui, &key_ui))
            })
            .await
            .ok_or(CLOSED)??;
            let (from_mv, to_mv, to_dir) =
                (from.clone(), to.clone(), to.parent().map(Path::to_path_buf));
            let (before, moved) = cx
                .background_executor()
                .spawn(async move {
                    let before = crate::explorer_ops::stamp_documents(pending);
                    let result = (|| -> Result<(), String> {
                        // Made since the first look: not the server's to replace.
                        if !to_exists && to_mv.exists() {
                            return Err(format!("{} already exists", to_mv.display()));
                        }
                        if let Some(dir) = to_dir {
                            std::fs::create_dir_all(&dir)
                                .map_err(|e| format!("{}: {e}", dir.display()))?;
                        }
                        std::fs::rename(&from_mv, &to_mv)
                            .map_err(|e| format!("{}: {e}", from_mv.display()))
                    })();
                    (before, result)
                })
                .await;
            let from_end = from.clone();
            let to_end = to.clone();
            let from_key_end = from_key.clone();
            update_workbench(this, cx, move |wb, window, cx| match moved {
                Ok(()) => {
                    wb.repoint_documents(&from_end, &from_key_end, &to_end, &before, window, cx);
                    wb.on_disk_changes(&[from_end.clone(), to_end], false, window, cx);
                    Ok(())
                }
                Err(e) => {
                    wb.end_move_of(&from_end, &before, window, cx);
                    Err(e)
                }
            })
            .await
            .ok_or(CLOSED)?
        }
        FileOp::Delete {
            path,
            recursive,
            ignore_if_not_exists,
        } => {
            let (path_bg, recursive, ignore_if_not_exists) =
                (path.clone(), *recursive, *ignore_if_not_exists);
            let exists = cx
                .background_executor()
                .spawn(async move {
                    if !path_bg.exists() {
                        return if ignore_if_not_exists {
                            Ok(false)
                        } else {
                            Err(format!("{} does not exist", path_bg.display()))
                        };
                    }
                    if path_bg.is_dir()
                        && !recursive
                        && path_bg.read_dir().is_ok_and(|mut d| d.next().is_some())
                    {
                        return Err(format!("{} is not empty", path_bg.display()));
                    }
                    Ok(true)
                })
                .await?;
            if !exists {
                return Ok(());
            }
            // The user may have typed since `check_edit` (the edit waited for loads).
            let (path_ck, prior_ck) = (path.to_path_buf(), prior.to_vec());
            let (workspace, checked) = update_workbench(this, cx, move |wb, _, cx| {
                wb.check_delete_keeps_unsaved(&path_ck, Some(&prior_ck), cx)?;
                let workspace = wb
                    .folder
                    .clone()
                    .or_else(|| path_ck.parent().map(Path::to_path_buf))
                    .unwrap_or_default();
                let checked: HashMap<DocId, u64> = wb
                    .documents
                    .iter()
                    .filter(|d| d.path.as_deref().is_some_and(|p| p.starts_with(&path_ck)))
                    .map(|d| (d.id, text_version(d, cx)))
                    .collect();
                Ok::<_, String>((workspace, checked))
            })
            .await
            .ok_or(CLOSED)??;
            let (path_tr, ws_tr) = (path.to_path_buf(), workspace);
            cx.background_executor()
                .spawn(async move {
                    nv_workspace::move_to_trash(&path_tr, &ws_tr).map_err(|e| e.to_string())
                })
                .await?;
            let path_done = path.to_path_buf();
            update_workbench(this, cx, move |wb, window, cx| {
                // Text typed since the check has no file to go to: its tab stays.
                let gone: Vec<DocId> = wb
                    .documents
                    .iter()
                    .filter(|d| d.path.as_deref().is_some_and(|p| p.starts_with(&path_done)))
                    .filter(|d| !d.is_dirty(cx) || checked.get(&d.id) == Some(&text_version(d, cx)))
                    .map(|d| d.id)
                    .collect();
                for id in gone {
                    wb.forget_document(id);
                }
                wb.sync_editor_state(window, cx);
                wb.on_disk_changes(&[path_done], false, window, cx);
            })
            .await
            .ok_or_else(|| CLOSED.to_string())
        }
    }
}

/// The files `changes` edit, create or move into place, each once, in order.
fn touched_resources(changes: &[Change]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for change in changes {
        let path = match change {
            Change::Edits(file) => &file.path,
            Change::Op(FileOp::Create { path, .. }) => path,
            Change::Op(FileOp::Rename { to, .. }) => to,
            Change::Op(FileOp::Delete { .. }) => continue,
        };
        if !out.contains(path) {
            out.push(path.clone());
        }
    }
    out
}

fn being_moved(path: &Path) -> String {
    let name = crate::folder::folder_name(path);
    format!("'{name}' is being moved, so it was not changed.")
}

/// The paths the operations of `changes` create, move or remove.
fn touched_paths(changes: &[Change]) -> HashSet<PathBuf> {
    let mut out = HashSet::new();
    for change in changes {
        match change {
            Change::Op(FileOp::Create { path, .. } | FileOp::Delete { path, .. }) => {
                out.insert(path.clone());
            }
            Change::Op(FileOp::Rename { from, to, .. }) => {
                out.extend([from.clone(), to.clone()]);
            }
            Change::Edits(_) => {}
        }
    }
    out
}

/// Wait until none of `docs` is loading. A document that vanished (the file could not be
/// read) is not waited for; the next step reports it.
async fn loaded(
    this: &WeakEntity<Workbench>,
    cx: &mut AsyncWindowContext,
    docs: &[DocId],
) -> Result<(), String> {
    loop {
        let docs = docs.to_vec();
        let woken = update_workbench(this, cx, move |wb, _, _| {
            let pending = docs.iter().any(|id| wb.doc(*id).is_some_and(|d| d.loading));
            let lsp = wb.lsp.as_mut().filter(|_| pending)?;
            let (tx, rx) = oneshot::channel();
            lsp.edits.loads.push(tx);
            Some(rx)
        })
        .await
        .ok_or("the window closed")?;
        match woken {
            None => return Ok(()),
            // A load finished: look again.
            Some(rx) => {
                let _ = rx.await;
            }
        }
    }
}

async fn run(
    this: &WeakEntity<Workbench>,
    cx: &mut AsyncWindowContext,
    changes: &[Change],
) -> Result<(), String> {
    let (waiting, opened) = update_workbench(this, cx, |wb, window, cx| {
        wb.open_for_edit(changes, window, cx)
    })
    .await
    .ok_or(CLOSED)??;
    let result = apply(this, cx, changes, &waiting).await;
    if result.is_err() {
        update_workbench(this, cx, move |wb, window, cx| {
            wb.close_opened(&opened, window, cx)
        })
        .await;
    }
    result
}

async fn apply(
    this: &WeakEntity<Workbench>,
    cx: &mut AsyncWindowContext,
    changes: &[Change],
    waiting: &[DocId],
) -> Result<(), String> {
    loaded(this, cx, waiting).await?;
    // All steps are checked up front before the first change, so a refusal applies nothing.
    update_workbench(this, cx, move |wb, _, cx| wb.check_edit(changes, cx))
        .await
        .ok_or(CLOSED)??;
    let mut at = 0;
    while at < changes.len() {
        match &changes[at] {
            Change::Edits(file) => {
                let mut retried = false;
                loop {
                    let file = file.clone();
                    let step = update_workbench(this, cx, move |wb, window, cx| {
                        wb.apply_edit_step(&file, retried, window, cx)
                    })
                    .await
                    .ok_or(CLOSED)??;
                    match step {
                        TextStep::Applied => break,
                        TextStep::Wait { docs } => {
                            loaded(this, cx, &docs).await?;
                            retried = true;
                        }
                    }
                }
            }
            Change::Op(op) => run_file_op(this, cx, op, &changes[..at]).await?,
        }
        at += 1;
    }
    Ok(())
}
