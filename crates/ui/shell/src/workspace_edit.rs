//! A server's `WorkspaceEdit`, applied as VS Code's bulk edit applies it: every file the
//! edit changes is a document (files nobody has open load in the background and stay in
//! memory, dirty and unsaved), every text edit is checked before any is applied, and the
//! file operations run in the order the server gave, between the text edits around them.

use crate::documents::{DocId, update_workbench};
use crate::workbench::Workbench;
use futures::channel::oneshot;
use gpui::{AsyncWindowContext, Context, WeakEntity, Window};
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

/// Where applying the steps of an edit stands.
enum Progress {
    Done,
    /// Step `next` waits for these documents to finish loading.
    Wait {
        next: usize,
        docs: Vec<DocId>,
    },
}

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

    /// Open the files the text edits change and nobody has open, in the background.
    /// Returns the documents whose text is not there yet.
    fn open_for_edit(
        &mut self,
        changes: &[Change],
        touched: &HashSet<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<DocId>, String> {
        let mut waiting = Vec::new();
        for change in changes {
            let Change::Edits(file) = change else {
                continue;
            };
            // A file an operation of this edit creates or moves is opened when its turn comes.
            if touched.contains(&file.path) {
                continue;
            }
            let id = match self.doc_for_any_path(&file.path) {
                Some(id) => id,
                None if file.path.is_file() => self.open_background(file.path.clone(), window, cx),
                None => return Err(format!("{}: no such file", file.path.display())),
            };
            if self.doc(id).is_some_and(|d| d.loading) && !waiting.contains(&id) {
                waiting.push(id);
            }
        }
        Ok(waiting)
    }

    /// Everything that can be known before the first change: each loaded document accepts
    /// its edits, and the file operations apply to the files as they will be.
    fn check_edit(
        &mut self,
        changes: &[Change],
        touched: &HashSet<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut exists: HashMap<PathBuf, bool> = HashMap::new();
        let is = |exists: &HashMap<PathBuf, bool>, path: &Path| {
            exists.get(path).copied().unwrap_or_else(|| path.exists())
        };
        for change in changes {
            match change {
                Change::Edits(file) if !touched.contains(&file.path) => {
                    let id = self
                        .loaded_document(&file.path)
                        .ok_or_else(|| format!("{}: cannot open the file", file.path.display()))?;
                    self.check_document(id, file, cx)?;
                }
                Change::Edits(_) => {}
                Change::Op(FileOp::Create {
                    path,
                    overwrite,
                    ignore_if_exists,
                }) => {
                    if is(&exists, path) && !overwrite && !ignore_if_exists {
                        return Err(format!("{} already exists", path.display()));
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
                        exists.insert(from.clone(), false);
                        exists.insert(to.clone(), true);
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
                    exists.insert(path.clone(), false);
                }
            }
        }
        Ok(())
    }

    /// Whether document `id` takes `file`'s edits.
    fn check_document(
        &mut self,
        id: DocId,
        file: &DocumentEdits,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(view) = self.doc(id).map(|d| d.view.clone()) else {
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
        nv_lsp::check_text_edits(view.read(cx).editor().rope(), &file.edits)
            .map_err(|e| format!("{}: {e}", file.path.display()))
    }

    /// Run the steps from `from` until one has to wait for a file to load.
    fn apply_steps(
        &mut self,
        changes: &[Change],
        from: usize,
        retry: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Progress, String> {
        for (at, change) in changes.iter().enumerate().skip(from) {
            match change {
                Change::Edits(file) => {
                    let id = match self.doc_for_any_path(&file.path) {
                        Some(id) => id,
                        // Once is enough: a file that did not open does not open on a retry.
                        None if file.path.is_file() && !(retry && at == from) => {
                            self.open_background(file.path.clone(), window, cx)
                        }
                        None => {
                            return Err(format!("{}: cannot open the file", file.path.display()));
                        }
                    };
                    if self.doc(id).is_some_and(|d| d.loading) {
                        return Ok(Progress::Wait {
                            next: at,
                            docs: vec![id],
                        });
                    }
                    self.check_document(id, file, cx)?;
                    let Some(view) = self.doc(id).map(|d| d.view.clone()) else {
                        return Err(format!("{}: the file was closed", file.path.display()));
                    };
                    let result = view.update(cx, |v, cx| {
                        v.update_editor(cx, |ed| {
                            let byte_edits = nv_lsp::text_edits(ed.rope(), &file.edits);
                            ed.apply_edits(&byte_edits)
                        })
                    });
                    result.map_err(|e| format!("{}: {e}", file.path.display()))?;
                    // The server hears of the edit before it hears the edit was applied.
                    self.lsp_changed(id, cx);
                }
                Change::Op(op) => self.file_op(op, window, cx)?,
            }
        }
        Ok(Progress::Done)
    }

    /// One resource operation of an edit, on disk (as VS Code's `WorkingCopyFileService`
    /// does); open documents follow a rename and close with a delete.
    fn file_op(
        &mut self,
        op: &FileOp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let fail = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        let mut changed = Vec::new();
        match op {
            FileOp::Create {
                path,
                overwrite,
                ignore_if_exists,
            } => {
                if path.exists() && !overwrite {
                    if *ignore_if_exists {
                        return Ok(());
                    }
                    return Err(format!("{} already exists", path.display()));
                }
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| fail(dir, e))?;
                }
                std::fs::write(path, "").map_err(|e| fail(path, e))?;
                changed.push(path.clone());
            }
            FileOp::Rename {
                from,
                to,
                overwrite,
                ignore_if_exists,
            } => {
                if to.exists() && !overwrite {
                    if *ignore_if_exists {
                        return Ok(());
                    }
                    return Err(format!("{} already exists", to.display()));
                }
                if let Some(dir) = to.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| fail(dir, e))?;
                }
                // As an Explorer rename: writes of the documents there stop before the
                // file moves, and the documents follow it after.
                let from_key = crate::documents::entry_key(from);
                let before = crate::explorer_ops::stamp_documents(self.begin_move(from, &from_key));
                if let Err(e) = std::fs::rename(from, to) {
                    self.end_move_of(&before, window, cx);
                    return Err(fail(from, e));
                }
                self.repoint_documents(from, &from_key, to, &before, window, cx);
                changed.extend([from.clone(), to.clone()]);
            }
            FileOp::Delete {
                path,
                recursive,
                ignore_if_not_exists,
            } => {
                if !path.exists() {
                    if *ignore_if_not_exists {
                        return Ok(());
                    }
                    return Err(format!("{} does not exist", path.display()));
                }
                if path.is_dir()
                    && !recursive
                    && path.read_dir().is_ok_and(|mut d| d.next().is_some())
                {
                    return Err(format!("{} is not empty", path.display()));
                }
                let workspace = self
                    .folder
                    .clone()
                    .or_else(|| path.parent().map(Path::to_path_buf))
                    .unwrap_or_default();
                nv_workspace::move_to_trash(path, &workspace).map_err(|e| e.to_string())?;
                let gone: Vec<DocId> = self
                    .documents
                    .iter()
                    .filter(|d| d.path.as_deref().is_some_and(|p| p.starts_with(path)))
                    .map(|d| d.id)
                    .collect();
                for id in gone {
                    self.forget_document(id);
                }
                self.sync_editor_state(window, cx);
                changed.push(path.clone());
            }
        }
        self.on_disk_changes(&changed, false, window, cx);
        Ok(())
    }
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
    const CLOSED: &str = "the window closed";
    let touched = touched_paths(changes);
    let waiting = update_workbench(this, cx, |wb, window, cx| {
        wb.open_for_edit(changes, &touched, window, cx)
    })
    .await
    .ok_or(CLOSED)??;
    loaded(this, cx, &waiting).await?;
    update_workbench(this, cx, |wb, _, cx| wb.check_edit(changes, &touched, cx))
        .await
        .ok_or(CLOSED)??;
    let (mut from, mut retry) = (0, false);
    loop {
        let progress = update_workbench(this, cx, move |wb, window, cx| {
            wb.apply_steps(changes, from, retry, window, cx)
        })
        .await
        .ok_or(CLOSED)??;
        match progress {
            Progress::Done => return Ok(()),
            Progress::Wait { next, docs } => {
                loaded(this, cx, &docs).await?;
                (from, retry) = (next, true);
            }
        }
    }
}
