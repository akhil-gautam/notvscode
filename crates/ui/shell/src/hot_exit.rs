//! Hot exit (`files.hotExit`, the bundle's `NativeWorkingCopyBackupTracker`): a dirty
//! document is backed up one second after its last edit, the backups of the documents that
//! `shouldBackupBeforeShutdown` selects are completed before a window closes or the app quits
//! (so no question is asked about them), the others go to the save-confirm dialog, and the next
//! start brings every backed-up document back dirty.
use crate::{
    documents::{DocId, update_workbench},
    save_actions::SaveOptions,
    workbench::Workbench,
};
use gpui::{App, Context, Global, PromptLevel, Window};
use nv_workspace::backup::{BackupKey, BackupMeta, BackupStore};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

pub use nv_settings::HotExit;

/// A dirty document is backed up this long after its last edit (the bundle's backup
/// scheduler delay for text files).
pub const BACKUP_DELAY: Duration = Duration::from_millis(1000);
/// The modal "taking a bit longer..." appears after this long (`withProgress` `delay`).
pub const PROGRESS_DELAY: Duration = Duration::from_millis(800);

// nls strings of 1.141.0 (indices found by text).
/// nls 27097.
pub const BACKING_UP_SLOW: &str =
    "Backing up editors with unsaved changes is taking a bit longer...";
/// nls 27096.
pub const BACKING_UP_SLOW_DETAIL: &str =
    "Click 'Cancel' to stop waiting and to save or revert editors with unsaved changes.";
/// nls 27099.
pub const BACKUP_FAILED: &str =
    "The following editors with unsaved changes could not be saved to the backup location.";
/// nls 27098.
pub const BACKUP_FAILED_DETAIL: &str =
    "Try saving or reverting the editors with unsaved changes first and then try again.";
/// nls 27100.
pub const SAVE_OR_REVERT_FAILED: &str =
    "The following editors with unsaved changes could not be saved or reverted.";
/// nls 27102 (`&&OK`).
pub const OK: &str = "OK";
/// nls 27105, 27106, 27107.
pub const CLOSE_ANYWAY: &str = "Close Anyway";
pub const QUIT_ANYWAY: &str = "Quit Anyway";
pub const RELOAD_ANYWAY: &str = "Reload Anyway";
/// nls 25197, 25194, 25195, 25187, 3140 (`doShowSaveConfirm`).
pub const CHANGES_LOST: &str = "Your changes will be lost if you don't save them.";
pub const SAVE: &str = "Save";
pub const SAVE_ALL: &str = "Save All";
pub const DONT_SAVE: &str = "Don't Save";
pub const CANCEL: &str = "Cancel";
/// The most names the save-confirm detail lists (`mzt`).
pub const MAX_NAMES: usize = 10;

/// Why a window is going away (the bundle's `ShutdownReason`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShutdownReason {
    Close = 1,
    Quit = 2,
    Reload = 3,
    Load = 4,
}

/// Which of a window's dirty documents are backed up for a shutdown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackupSet {
    All,
    UntitledOnly,
    Nothing,
}

/// `shouldBackupBeforeShutdown`.
pub fn backup_set(
    reason: ShutdownReason,
    hot_exit: HotExit,
    has_folder: bool,
    is_mac: bool,
    window_count: usize,
) -> BackupSet {
    if hot_exit == HotExit::Off {
        return BackupSet::Nothing;
    }
    match reason {
        ShutdownReason::Quit | ShutdownReason::Reload => BackupSet::All,
        ShutdownReason::Close => {
            if has_folder && hot_exit == HotExit::OnExitAndWindowClose {
                BackupSet::All
            } else if is_mac || window_count > 1 {
                if has_folder {
                    BackupSet::UntitledOnly
                } else {
                    BackupSet::Nothing
                }
            } else {
                BackupSet::All
            }
        }
        ShutdownReason::Load => {
            if !has_folder {
                BackupSet::Nothing
            } else if hot_exit == HotExit::OnExitAndWindowClose {
                BackupSet::All
            } else {
                BackupSet::UntitledOnly
            }
        }
    }
}

/// The text of the save-confirm dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveConfirm {
    pub message: String,
    pub detail: String,
    pub save_label: &'static str,
    pub dont_save_label: &'static str,
    pub cancel_label: &'static str,
}

/// The names the dialogs list: at most [`MAX_NAMES`], one per line, then how many more.
pub fn names_message(names: &[String]) -> String {
    let mut lines: Vec<String> = names.iter().take(MAX_NAMES).cloned().collect();
    match names.len().saturating_sub(MAX_NAMES) {
        0 => {}
        1 => lines.push("...1 additional file not shown".to_string()),
        more => lines.push(format!("...{more} additional files not shown")),
    }
    lines.join("\n")
}

/// `doShowSaveConfirm`.
pub fn save_confirm_text(names: &[String]) -> SaveConfirm {
    let (message, detail, save_label) = match names {
        [name] => (
            format!("Do you want to save the changes you made to {name}?"),
            CHANGES_LOST.to_string(),
            SAVE,
        ),
        _ => (
            format!(
                "Do you want to save the changes to the following {} files?",
                names.len()
            ),
            format!("{}\n\n{CHANGES_LOST}", names_message(names)),
            SAVE_ALL,
        ),
    };
    SaveConfirm {
        message,
        detail,
        save_label,
        dont_save_label: DONT_SAVE,
        cancel_label: CANCEL,
    }
}

/// The store the windows back up to; absent when backups are off for the process (a pinned
/// parity-capture window, or tests that do not ask for them).
struct Backups(BackupStore);
impl Global for Backups {}

/// Backs up under `root` (`<user data>/Backups`) unless `enabled` is false: the parity capture
/// (`NOTVSCODE_WINDOW_BOUNDS`) writes no session and no backups.
pub fn install_backups(cx: &mut App, root: PathBuf, enabled: bool) {
    if enabled {
        cx.set_global(Backups(BackupStore::new(root)));
    }
}

/// Removes the backups of windows that are not `keep` (ids in the saved session).
pub fn prune_backups(cx: &App, keep: &[String]) {
    if let Some(b) = cx.try_global::<Backups>() {
        b.0.prune_unreferenced(keep);
    }
}

/// A restored document's backup, waiting for its file's text.
#[derive(Default)]
pub(crate) struct HotExitState {
    /// The store, as the workbench last saw it (a document that goes away discards its
    /// backup without a context at hand).
    store: Option<BackupStore>,
    pending: HashMap<PathBuf, (BackupMeta, String)>,
}

fn ms_of(time: std::time::SystemTime) -> Option<i64> {
    let d = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(d.as_millis()).ok()
}

impl Workbench {
    /// The folder name of this window's backups.
    #[doc(hidden)]
    pub fn backup_id(&self) -> &str {
        &self.session.backup_id
    }

    /// The store to back up to, when hot exit is on and the process has one.
    pub(crate) fn backup_store(&mut self, cx: &App) -> Option<BackupStore> {
        let store = cx
            .try_global::<Backups>()
            .map(|b| b.0.clone())
            .filter(|_| self.settings.settings().files.hot_exit != HotExit::Off);
        self.hot_exit.store = store.clone();
        store
    }

    fn backup_key(&self, id: DocId) -> Option<BackupKey> {
        let d = self.doc(id)?;
        match (&d.path, d.untitled) {
            (Some(path), _) => Some(BackupKey::File(path.clone())),
            (None, Some(n)) => Some(BackupKey::Untitled(n)),
            _ => None,
        }
    }

    /// An edit reached document `id`: its backup is made [`BACKUP_DELAY`] after the last one
    /// (one timer per document: an edit restarts it). A document that is clean again has
    /// none.
    pub(crate) fn schedule_backup(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.backup_store(cx).is_none() {
            return;
        }
        let Some(doc) = self.doc_mut(id) else { return };
        doc.backup_epoch += 1;
        let epoch = doc.backup_epoch;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(BACKUP_DELAY).await;
            let job = update_workbench(&this, cx, move |wb, _, cx| {
                if wb.doc(id).is_none_or(|d| d.backup_epoch != epoch) {
                    return None;
                }
                if wb.doc(id).is_some_and(|d| !d.is_dirty(cx)) {
                    wb.discard_backup(id, cx);
                    return None;
                }
                wb.backup_job(id, cx)
            })
            .await
            .flatten();
            if let Some(job) = job {
                let written = cx
                    .background_executor()
                    .spawn(async move { job.run() })
                    .await;
                if let Err(err) = written {
                    tracing::warn!(%err, "backing up failed");
                }
            }
        })
        .detach();
    }

    /// What it takes to write document `id`'s backup now.
    fn backup_job(&mut self, id: DocId, cx: &App) -> Option<BackupJob> {
        let store = self.backup_store(cx)?;
        let key = self.backup_key(id)?;
        let doc = self.doc(id)?;
        let editor = doc.primary_view().read(cx).editor();
        let meta = BackupMeta {
            resource: match &key {
                BackupKey::File(p) => p.to_string_lossy().into_owned(),
                BackupKey::Untitled(n) => format!("untitled:{n}"),
            },
            version_id: editor.alternative_version(),
            mtime_ms: doc.disk.and_then(|s| s.mtime).and_then(ms_of),
            language: Some(editor.language().id.to_string()),
            encoding: Some(doc.meta.encoding.to_string()),
        };
        Some(BackupJob {
            id,
            store,
            window: self.session.backup_id.clone(),
            key,
            meta,
            rope: editor.rope(),
        })
    }

    /// Document `id` was saved, reverted or closed: no backup is pending or kept for it.
    pub(crate) fn discard_backup(&mut self, id: DocId, cx: &App) {
        let store = self.backup_store(cx);
        self.discard_backup_with(id, store);
    }

    pub(crate) fn discard_backup_with(&mut self, id: DocId, store: Option<BackupStore>) {
        if let Some(doc) = self.doc_mut(id) {
            doc.backup_epoch += 1;
        }
        if let (Some(store), Some(key)) = (store, self.backup_key(id)) {
            store.discard(&self.session.backup_id, &key);
        }
    }

    /// The document is going away (its last tab closed).
    pub(crate) fn discard_backup_of_closed(&mut self, id: DocId) {
        let store = self.hot_exit.store.clone();
        self.discard_backup_with(id, store);
    }

    /// The window is closing or the app quitting (`handleModifiedBeforeShutdown`): the
    /// documents [`backup_set`] selects are backed up and need no question; the rest are
    /// asked about. `proceed` runs when the window may go.
    pub fn confirm_shutdown(
        &mut self,
        reason: ShutdownReason,
        window: &mut Window,
        cx: &mut Context<Self>,
        proceed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(store) = self.backup_store(cx) else {
            self.confirm_dirty(window, cx, proceed);
            return;
        };
        let backup_id = self.session.backup_id.clone();
        let dirty: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| d.is_dirty(cx))
            .map(|d| d.id)
            .collect();
        if dirty.is_empty() {
            store.discard_window(&backup_id);
            proceed(self, window, cx);
            return;
        }
        let set = backup_set(
            reason,
            self.settings.settings().files.hot_exit,
            self.folder.is_some(),
            cfg!(target_os = "macos"),
            cx.windows().len(),
        );
        let wanted: Vec<DocId> = dirty
            .iter()
            .copied()
            .filter(|id| match set {
                BackupSet::All => true,
                BackupSet::UntitledOnly => self
                    .doc(*id)
                    .is_some_and(|d| d.untitled.is_some() || d.new_file),
                BackupSet::Nothing => false,
            })
            .collect();
        let jobs: Vec<BackupJob> = wanted
            .iter()
            .filter_map(|id| self.backup_job(*id, cx))
            .collect();
        let force = match reason {
            ShutdownReason::Close | ShutdownReason::Load => CLOSE_ANYWAY,
            ShutdownReason::Quit => QUIT_ANYWAY,
            ShutdownReason::Reload => RELOAD_ANYWAY,
        };
        cx.spawn_in(window, async move |this, cx| {
            // 1. The backups, with the modal when they take long.
            let done: Arc<Mutex<Vec<BackupResult>>> = Arc::default();
            if !jobs.is_empty() {
                let sink = done.clone();
                let work = cx.background_executor().spawn(async move {
                    for job in jobs {
                        let id = job.id;
                        let result = job.run().map_err(|e| e.to_string());
                        sink.lock().expect("backup results").push((id, result));
                    }
                });
                let timer = cx.background_executor().timer(PROGRESS_DELAY);
                match futures::future::select(work, timer).await {
                    futures::future::Either::Left(_) => {}
                    futures::future::Either::Right((_, work)) => {
                        let asked = update_workbench(&this, cx, |_, window, cx| {
                            window.prompt(
                                PromptLevel::Info,
                                BACKING_UP_SLOW,
                                Some(BACKING_UP_SLOW_DETAIL),
                                &[CANCEL],
                                cx,
                            )
                        })
                        .await;
                        if let Some(asked) = asked {
                            // Cancel stops waiting; what is not backed up by then is asked about.
                            futures::future::select(work, asked).await;
                        } else {
                            work.await;
                        }
                    }
                }
            }
            let results = done.lock().expect("backup results").clone();
            let error = results.iter().find_map(|(_, r)| r.clone().err());
            let backed: Vec<DocId> = results
                .iter()
                .filter(|(_, r)| r.is_ok())
                .map(|(id, _)| *id)
                .collect();
            let remaining: Vec<DocId> = dirty
                .iter()
                .copied()
                .filter(|id| !backed.contains(id))
                .collect();
            // 2. Everything is backed up: nothing to ask.
            if remaining.is_empty() {
                update_workbench(&this, cx, move |wb, window, cx| proceed(wb, window, cx)).await;
                return;
            }
            let names: Vec<String> = update_workbench(&this, cx, {
                let remaining = remaining.clone();
                move |wb, _, _| {
                    remaining
                        .iter()
                        .filter_map(|id| wb.doc(*id).map(|d| d.file_name()))
                        .collect()
                }
            })
            .await
            .unwrap_or_default();
            // 3. A backup failed: the error dialog. OK vetoes, the force button goes on.
            if error.is_some() {
                let detail = if names.is_empty() {
                    BACKUP_FAILED_DETAIL.to_string()
                } else {
                    format!("{}\n{BACKUP_FAILED_DETAIL}", names_message(&names))
                };
                let answer = update_workbench(&this, cx, move |_, window, cx| {
                    window.prompt(
                        PromptLevel::Critical,
                        BACKUP_FAILED,
                        Some(&detail),
                        &[OK, force],
                        cx,
                    )
                })
                .await;
                let Some(answer) = answer else { return };
                if answer.await.unwrap_or(0) == 1 {
                    update_workbench(&this, cx, move |wb, window, cx| proceed(wb, window, cx))
                        .await;
                }
                return;
            }
            // 4. The rest: the save-confirm dialog.
            let text = save_confirm_text(&names);
            let answer = update_workbench(&this, cx, move |_, window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    &text.message,
                    Some(&text.detail),
                    &[text.save_label, text.dont_save_label, text.cancel_label],
                    cx,
                )
            })
            .await;
            let Some(answer) = answer else { return };
            match answer.await.unwrap_or(2) {
                0 => {
                    for id in &remaining {
                        let id = *id;
                        let saved = update_workbench(&this, cx, move |wb, window, cx| {
                            wb.save_document_with(
                                id,
                                false,
                                SaveOptions::without_formatting(),
                                window,
                                cx,
                            )
                        })
                        .await;
                        let Some(saved) = saved else { return };
                        if !saved.await {
                            return;
                        }
                    }
                    update_workbench(&this, cx, move |wb, window, cx| {
                        if remaining
                            .iter()
                            .any(|id| wb.doc(*id).is_some_and(|d| d.is_dirty(cx)))
                        {
                            return;
                        }
                        for id in &remaining {
                            wb.discard_backup(*id, cx);
                        }
                        proceed(wb, window, cx);
                    })
                    .await;
                }
                1 => {
                    update_workbench(&this, cx, move |wb, window, cx| {
                        for id in &remaining {
                            wb.discard_backup(*id, cx);
                        }
                        proceed(wb, window, cx);
                    })
                    .await;
                }
                _ => {}
            }
        })
        .detach();
    }

    /// Brings back this window's backups (`restore_session` calls this once its tabs are
    /// open): a file's waits for its text, an untitled document is made.
    pub(crate) fn restore_backups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.backup_store(cx) else {
            return;
        };
        let backup_id = self.session.backup_id.clone();
        for key in store.list(&backup_id) {
            let Some((meta, content)) = store.read(&backup_id, &key) else {
                continue;
            };
            match key {
                BackupKey::File(path) => {
                    let path = crate::documents::absolute_clean(path);
                    self.hot_exit.pending.insert(path.clone(), (meta, content));
                    if let Some(id) = self.doc_for_path(&path) {
                        // Opened by the session already; its text may be here.
                        self.apply_restored_backup(id, cx);
                    } else {
                        // A file the session did not bring back (gone, or not a tab): it
                        // opens, as a new file when it is missing.
                        self.open_paths_or_folder(vec![path], true, window, cx);
                    }
                }
                BackupKey::Untitled(n) => self.restore_untitled(n, &meta, content, window, cx),
            }
        }
    }

    fn restore_untitled(
        &mut self,
        n: u32,
        meta: &BackupMeta,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use nv_editor::{Editor, EditorOptions};
        use nv_text::Buffer;
        if self.documents.iter().any(|d| d.untitled == Some(n)) {
            return;
        }
        let language = meta
            .language
            .as_deref()
            .and_then(|l| self.languages.by_id(l));
        let id = self.insert_document(
            None,
            Some(n),
            Editor::new(Buffer::new(&content), language, EditorOptions::default()),
            self.new_file_meta(None),
            window,
            cx,
        );
        self.groups.open(id, nv_workspace::OpenMode::Pinned, None);
        self.refresh_name(id, cx);
        self.sync_editor_state(window, cx);
    }

    /// A restored file's text arrived: the backup replaces it, so the document is dirty
    /// with the unsaved text. When the file changed on disk since the backup, the saved
    /// modification time is the document's, so the save asks about the conflict.
    pub(crate) fn apply_restored_backup(&mut self, id: DocId, cx: &mut Context<Self>) {
        let Some(path) = self
            .doc(id)
            .filter(|d| !d.loading)
            .and_then(|d| d.path.clone())
        else {
            return;
        };
        let Some((meta, content)) = self.hot_exit.pending.remove(&path) else {
            return;
        };
        let Some(doc) = self.doc(id) else { return };
        let view = doc.primary_view().clone();
        let new_file = doc.new_file;
        view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let len = e.rope().len_bytes();
                if let Err(err) = e.apply_edits(&[nv_text::TextEdit {
                    range: 0..len,
                    new_text: content,
                }]) {
                    tracing::warn!(%err, "backup not restored");
                }
            })
        });
        if let Some(doc) = self.doc_mut(id)
            && !new_file
            && let (Some(saved), Some(now)) = (
                meta.mtime_ms,
                doc.disk.and_then(|s| s.mtime).and_then(ms_of),
            )
            && saved != now
        {
            let mtime = u64::try_from(saved)
                .ok()
                .map(|ms| std::time::UNIX_EPOCH + Duration::from_millis(ms));
            doc.disk = Some(nv_fs::DiskStamp {
                mtime,
                len: doc.disk.map_or(0, |s| s.len),
            });
        }
        self.refresh_name(id, cx);
    }
}

/// How writing one document's backup went.
type BackupResult = (DocId, Result<(), String>);

/// One document's backup, ready to write on a background thread.
pub(crate) struct BackupJob {
    id: DocId,
    store: BackupStore,
    window: String,
    key: BackupKey,
    meta: BackupMeta,
    rope: nv_text::Rope,
}

impl BackupJob {
    /// Streams the text in chunks: the document is never copied whole.
    fn run(self) -> std::io::Result<()> {
        let len = self.rope.len_bytes();
        let rope = self.rope;
        self.store
            .write_with(&self.window, &self.key, &self.meta, len as u64, |w| {
                for chunk in rope.chunks_in(0..len) {
                    w.write_all(chunk.as_bytes())?;
                }
                Ok(())
            })
    }
}
