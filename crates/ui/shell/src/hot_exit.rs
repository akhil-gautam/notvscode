//! Hot exit (`files.hotExit`, the bundle's `NativeWorkingCopyBackupTracker`): a dirty
//! document is backed up one second after its last edit, the backups of the documents that
//! `shouldBackupBeforeShutdown` selects are completed before a window closes or the app quits
//! (so no question is asked about them), the others go to the save-confirm dialog, and the next
//! start brings every backed-up document back dirty.
use crate::{
    dialog::{DialogButton, DialogIcon, DialogSpec},
    documents::{DocId, update_workbench},
    save_actions::SaveOptions,
    workbench::Workbench,
};
use gpui::{App, Context, Global, PromptLevel, Window};
use nv_workspace::backup::{BackupKey, BackupMeta, BackupStore, Move};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

pub use nv_settings::HotExit;

/// A dirty document is backed up this long after its last edit (the bundle's backup
/// scheduler delay for text files).
pub const BACKUP_DELAY: Duration = Duration::from_millis(1000);
/// The delay for a file with a short auto save delay (`DEFAULT_BACKUP_SCHEDULE_DELAYS.delayed`).
pub const BACKUP_DELAY_SHORT_AUTO_SAVE: Duration = Duration::from_millis(2000);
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

/// Which of a window's dirty documents are backed up for a shutdown. The bundle's
/// `shouldBackupBeforeShutdown` has a third answer, "only the working copies with
/// `capabilities & 4`", and that bit is the scratchpad (an untitled model has `capabilities = 2`,
/// WB offset 4685351): notvscode has no scratchpads, so it selects nothing, and a dirty
/// untitled buffer is asked about instead (`confirmBeforeShutdown`), never silently backed up
/// for a window that will not come back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackupSet {
    All,
    Nothing,
}

/// `shouldBackupBeforeShutdown` (WB offset 19416065), row by row:
/// - hot exit `off`: `[]`.
/// - Close (reason 1): a folder with `onExitAndWindowClose` is everything; otherwise, on macOS
///   or with several windows, a folder window backs up the scratchpads and an empty window
///   `[]` (both nothing here); the last window of Windows or Linux backs up everything.
/// - Quit (2) and Reload (3): everything.
/// - Load (4): a folder with `onExitAndWindowClose` is everything, another folder window the
///   scratchpads (nothing), an empty window `[]`.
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
                BackupSet::Nothing
            } else {
                BackupSet::All
            }
        }
        ShutdownReason::Load => {
            if has_folder && hot_exit == HotExit::OnExitAndWindowClose {
                BackupSet::All
            } else {
                BackupSet::Nothing
            }
        }
    }
}

/// `getBackupScheduleDelay`: a file whose auto save fires within a second backs up after two
/// (the auto save usually writes it first), everything else after one.
pub fn backup_schedule_delay(
    untitled: bool,
    auto_save: nv_settings::AutoSave,
    auto_save_delay_ms: u64,
    auto_save_when_no_errors: bool,
    out_of_workspace_only: bool,
) -> Duration {
    let short = !untitled
        && auto_save == nv_settings::AutoSave::AfterDelay
        && auto_save_delay_ms <= 1000
        && !auto_save_when_no_errors
        && !out_of_workspace_only;
    if short {
        BACKUP_DELAY_SHORT_AUTO_SAVE
    } else {
        BACKUP_DELAY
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

/// Tests only: every backup of a shutdown waits this long (on the clock the test controls)
/// before it is written, which is how a slow disk is made.
struct SlowBackups(Duration);
impl Global for SlowBackups {}

/// Backs up under `root` (`<user data>/Backups`) unless `enabled` is false: the parity capture
/// (`NOTVSCODE_WINDOW_BOUNDS`) writes no session and no backups.
pub fn install_backups(cx: &mut App, root: PathBuf, enabled: bool) {
    if enabled {
        cx.set_global(Backups(BackupStore::new(root)));
    }
}

/// Startup housekeeping: folders without a whole backup go. Nothing else is ever deleted at
/// startup: a folder workspace's backups wait until that folder is opened again, those of a
/// folder that no longer exists become an empty window's, and an empty window's come back in
/// an empty window (the bundle's `BackupMainService`, MAIN 493494 `validateFolders`).
pub fn prune_backups(cx: &App) {
    if let Some(b) = cx.try_global::<Backups>() {
        b.0.prune_empty();
        b.0.rehome_gone_folders();
    }
}

/// The ids of the windows without a folder that have backups: each opens again at launch,
/// whatever `files.hotExit` says (the bundle's `getEmptyWindowBackups`, MAIN 492137): the
/// setting only chooses what a shutdown backs up, and the window restores its text and
/// discards it at a clean close.
pub fn empty_window_backups(cx: &App) -> Vec<String> {
    cx.try_global::<Backups>()
        .map(|b| b.0.empty_window_ids())
        .unwrap_or_default()
}

/// The app is quitting, whatever started it (gpui's quit observers run for every way out).
/// The Quit command closed its windows through [`Workbench::confirm_shutdown`] first, so
/// none is left here. A quit the OS starts (Dock > Quit, logout, restart, Activity Monitor)
/// reaches no shutdown of the windows: gpui's delegate has no `applicationShouldTerminate:`,
/// so AppKit terminates at once (Electron turns it into `before-quit`, MAIN 456837, and the
/// windows unload with reason QUIT). Nothing can be asked then: every dirty document of
/// every window is backed up now, on this thread, whatever `files.hotExit` says (its text
/// comes back dirty at the next launch, as after a crash), then storage is written and the
/// session kept.
pub fn on_app_quit(cx: &mut App) {
    for handle in cx.windows() {
        if let Some(wb) = handle.downcast::<Workbench>() {
            let _ = wb.update(cx, |wb, _, cx| wb.back_up_dirty_now(cx));
        }
    }
    crate::folder::flush_storage(cx);
    crate::session::save_all_windows(cx);
}

/// Tests only: backups of a shutdown take `delay` of the test clock.
#[doc(hidden)]
pub fn slow_backups_for_tests(cx: &mut App, delay: Duration) {
    cx.set_global(SlowBackups(delay));
}

/// A backup by where it lives (the folder name) and what it is of.
pub(crate) type Located = (String, BackupKey);

/// A restored document's backup, waiting for its file's text.
#[derive(Default)]
pub(crate) struct HotExitState {
    /// The store, as the workbench last saw it (a document that goes away discards its
    /// backup without a context at hand).
    store: Option<BackupStore>,
    pending: HashMap<PathBuf, (BackupMeta, String)>,
    /// The backups that are on disk and have not been brought back (yet): nothing discards
    /// them. The bundle's `unrestoredBackups`. Each is qualified by its folder: a window
    /// that goes from one backup folder to another keeps the two apart.
    unrestored: HashSet<Located>,
    /// The backups this window wrote or brought back: the only ones a clean shutdown of a
    /// folder window removes. A folder's backup folder can be shared with another window of
    /// the same folder, so it is never removed as a whole.
    owned: HashSet<Located>,
    /// The backup folders restored in this window since it last came to them.
    restored_dirs: HashSet<String>,
}

fn ms_of(time: std::time::SystemTime) -> Option<i64> {
    let d = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(d.as_millis()).ok()
}

impl Workbench {
    /// The folder name of this window's backups: the folder's own when one is open (so
    /// whichever window opens it next finds them), else the window's id.
    #[doc(hidden)]
    pub fn backup_id(&self) -> String {
        match &self.folder {
            Some(folder) => nv_workspace::backup::folder_dir(folder),
            None => self.session.backup_id.clone(),
        }
    }

    /// The store to back up to, when the process has one. `files.hotExit` does not turn it
    /// off: a dirty document is backed up and brought back after a crash whatever the setting
    /// (the bundle schedules backups and restores them regardless, WB 19411162 and 19414370);
    /// the setting only selects what a shutdown backs up ([`backup_set`]).
    pub(crate) fn backup_store(&mut self, cx: &App) -> Option<BackupStore> {
        let store = cx.try_global::<Backups>().map(|b| b.0.clone());
        self.hot_exit.store = store.clone();
        store
    }

    pub(crate) fn backup_key(&self, id: DocId) -> Option<BackupKey> {
        let d = self.doc(id)?;
        match (&d.path, d.untitled) {
            (Some(path), _) => Some(BackupKey::File(path.clone())),
            (None, Some(n)) => Some(BackupKey::Untitled(n)),
            _ => None,
        }
    }

    /// An edit reached document `id`: its backup is made [`BACKUP_DELAY`] after the last one
    /// (one timer per document, kept on it: an edit replaces it, a save, revert or close drops
    /// it).
    pub(crate) fn schedule_backup(
        &mut self,
        id: DocId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.backup_store(cx).is_none() {
            return;
        }
        if self.doc(id).is_none_or(|d| d.loading) {
            return;
        }
        let files = &self.settings.settings().files;
        let delay = match self.doc(id) {
            Some(d) => backup_schedule_delay(
                d.path.is_none(),
                files.auto_save,
                files.auto_save_delay,
                files.auto_save_when_no_errors,
                files.auto_save_workspace_files_only
                    && !d
                        .path
                        .as_deref()
                        .zip(self.folder.as_deref())
                        .is_some_and(|(p, f)| p.starts_with(f)),
            ),
            None => return,
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, window, cx| {
                if wb.doc(id).is_some_and(|d| !d.is_dirty(cx)) {
                    // Clean again (undone to the saved text): no backup, unless it is one
                    // that was never brought back.
                    let store = wb.backup_store(cx);
                    wb.discard_backup_with(id, store, false);
                } else if let Some(job) = wb.backup_job(id, cx) {
                    wb.write_backup(job, window, cx);
                }
            })
            .await;
        });
        if let Some(doc) = self.doc_mut(id) {
            doc.backup_timer = Some(task);
        }
    }

    /// Writes `job` on a background thread. The write is not tied to the timer that started
    /// it: a later edit replaces the timer, never a write in flight, and when the write ends
    /// the document is looked at again (saved or closed meanwhile: the file just written is
    /// removed, so a backup never outlives its need).
    fn write_backup(&mut self, job: BackupJob, window: &mut Window, cx: &mut Context<Self>) {
        let (id, store, dir, key) = (
            job.id,
            job.store.clone(),
            job.window.clone(),
            job.key.clone(),
        );
        cx.spawn_in(window, async move |this, cx| {
            let written = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            if let Err(err) = &written {
                tracing::warn!(%err, "backing up failed");
            }
            update_workbench(&this, cx, move |wb, _, cx| {
                let clean = wb.doc(id).is_none_or(|d| !d.is_dirty(cx));
                if clean {
                    store.discard(&dir, &key);
                    wb.hot_exit.owned.remove(&(dir, key));
                } else if written.is_ok() {
                    // The document's own text is the backup now (a restored one that was not
                    // applied to it, being older, is replaced).
                    wb.hot_exit.unrestored.remove(&(dir.clone(), key.clone()));
                    wb.hot_exit.owned.insert((dir.clone(), key.clone()));
                    wb.retire_stale_backups(id, &store, &(dir, key));
                }
            })
            .await;
        })
        .detach();
    }

    /// The backups document `id` had before its key or its folder changed (Save As, rename,
    /// Open Folder) go, now that a write under `written` has completed. Only a write under the
    /// document's current key and folder retires them: one that began before the change and
    /// ended after it leaves them, so the text always has a backup.
    fn retire_stale_backups(&mut self, id: DocId, store: &BackupStore, written: &Located) {
        let current = (self.backup_id(), self.backup_key(id));
        let Some(doc) = self.doc_mut(id) else { return };
        if current.1.as_ref() != Some(&written.1) || current.0 != written.0 {
            // A write that began before the key or the folder changed and ended after: its
            // backup is a stale one of the document too, and goes with the others once a
            // write under the current ones completes.
            if !doc.stale_backups.contains(written) {
                doc.stale_backups.push(written.clone());
            }
            return;
        }
        for (dir, key) in std::mem::take(&mut doc.stale_backups) {
            if (&dir, &key) != (&written.0, &written.1) {
                store.discard(&dir, &key);
                self.hot_exit.owned.remove(&(dir, key));
            }
        }
    }

    /// A write of `key` in the folder `dir` completed for document `id`. For tests.
    #[doc(hidden)]
    pub fn backup_written_for_test(&mut self, id: DocId, dir: &str, key: BackupKey, cx: &App) {
        if let Some(store) = self.backup_store(cx) {
            self.retire_stale_backups(id, &store, &(dir.to_string(), key));
        }
    }

    /// What it takes to write document `id`'s backup now.
    fn backup_job(&mut self, id: DocId, cx: &App) -> Option<BackupJob> {
        let store = self.backup_store(cx)?;
        let key = self.backup_key(id)?;
        let doc = self.doc(id)?;
        if doc.loading {
            return None;
        }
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
            folder: self
                .folder
                .as_ref()
                .map(|f| f.to_string_lossy().into_owned()),
        };
        Some(BackupJob {
            id,
            store,
            window: self.backup_id(),
            key,
            meta,
            rope: editor.rope(),
        })
    }

    /// Document `id` was saved or reverted: no backup is pending or kept for it (under its
    /// key now, nor under any it had).
    pub(crate) fn discard_backup(&mut self, id: DocId, cx: &App) {
        let store = self.backup_store(cx);
        self.discard_backup_with(id, store, true);
    }

    /// Takes document `id`'s backups away: the one under its key and every stale one. A backup
    /// that was never brought back stays through a close (nothing was lost by the close); only
    /// an explicit save or revert (`even_unrestored`) makes it moot.
    fn discard_backup_with(
        &mut self,
        id: DocId,
        store: Option<BackupStore>,
        even_unrestored: bool,
    ) {
        let located = self.backup_key(id).map(|key| (self.backup_id(), key));
        if let Some(located) = located.as_ref().filter(|_| !even_unrestored)
            && self.hot_exit.unrestored.contains(located)
        {
            if let Some(doc) = self.doc_mut(id) {
                doc.backup_timer = None;
            }
            return;
        }
        if let Some(located) = &located {
            self.hot_exit.unrestored.remove(located);
        }
        let Some(doc) = self.doc_mut(id) else { return };
        doc.backup_timer = None;
        let stale = std::mem::take(&mut doc.stale_backups);
        if let Some(store) = store {
            for (dir, key) in located.iter().chain(&stale) {
                store.discard(dir, key);
            }
        }
        for gone in located.iter().chain(&stale) {
            self.hot_exit.owned.remove(gone);
        }
    }

    /// The document is going away (its last tab closed).
    pub(crate) fn discard_backup_of_closed(&mut self, id: DocId) {
        let store = self.hot_exit.store.clone();
        self.discard_backup_with(id, store, false);
    }

    /// Document `id` now has another backup key (Save As, rename, move): the old key's backup
    /// goes once the text is backed up under the new one (the caller schedules that backup). A
    /// clean document has none.
    pub(crate) fn backup_key_changed(
        &mut self,
        id: DocId,
        old: Option<BackupKey>,
        cx: &mut Context<Self>,
    ) {
        let new = self.backup_key(id);
        if old == new {
            return;
        }
        let store = self.backup_store(cx);
        if let Some(old) = old {
            let dir = self.backup_id();
            self.hot_exit.unrestored.remove(&(dir.clone(), old.clone()));
            if self.doc(id).is_some_and(|d| !d.is_dirty(cx)) {
                if let Some(store) = &store {
                    store.discard(&dir, &old);
                }
                self.hot_exit.owned.remove(&(dir, old));
            } else if let Some(doc) = self.doc_mut(id) {
                doc.stale_backups.push((dir, old));
            }
        }
    }

    /// The window's backup folder changed (Open Folder from an empty window, or from another
    /// folder): its open documents keep their editors, so their backups follow.
    /// - A dirty document's text is written under the new folder again, and the old folder's
    ///   backup goes once that write completes (it is a stale backup of the document).
    /// - A backup that was never brought back stays where it is, with the workspace it
    ///   belongs to, and its text no longer waits for a file here: VS Code reloads into the
    ///   other workspace, and moves a backup folder only for `registerWorkspaceBackup`'s
    ///   `migrateFrom` (a saved untitled workspace, MAIN 492393), never a folder's.
    /// - Another backup in the old folder that no open dirty document stands for moves to the
    ///   new folder when it has no backup of that key.
    pub(crate) fn backup_dir_changed(
        &mut self,
        old: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new = self.backup_id();
        if old == new {
            return;
        }
        let Some(store) = self.backup_store(cx) else {
            return;
        };
        for key in store.list(old) {
            let from = (old.to_string(), key.clone());
            let doc = self
                .documents
                .iter()
                .find(|d| self.backup_key(d.id).as_ref() == Some(&key))
                .map(|d| d.id)
                .filter(|id| {
                    !self.hot_exit.unrestored.contains(&from)
                        && self.doc(*id).is_some_and(|d| d.is_dirty(cx))
                });
            match doc {
                Some(id) => {
                    if let Some(d) = self.doc_mut(id) {
                        d.stale_backups.push(from);
                    }
                    self.schedule_backup(id, window, cx);
                }
                None if self.hot_exit.unrestored.remove(&from) => {
                    if let BackupKey::File(path) = &key {
                        let path = crate::documents::absolute_clean(path.clone());
                        self.hot_exit.pending.remove(&path);
                    }
                }
                None => {
                    let open: Vec<u32> = self.documents.iter().filter_map(|d| d.untitled).collect();
                    match store.move_key(old, &new, &key, &|m| open.contains(&m)) {
                        Move::Moved(moved) => {
                            self.hot_exit.owned.insert((new.clone(), moved));
                        }
                        Move::Superseded | Move::Stayed => {}
                    }
                }
            }
        }
    }

    /// The window left the backup folder `dir` (it switched to another folder or closed
    /// its folder): coming back to it restores its backups again, as the window reload of a
    /// folder switch does in VS Code (`restoreBackups` runs for the new workspace).
    pub(crate) fn left_backup_dir(&mut self, dir: &str) {
        self.hot_exit.restored_dirs.remove(dir);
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
        // `onFinalBeforeShutdown`: pending backup operations are cancelled first, so no
        // timer writes beside the shutdown's own backups.
        for doc in &mut self.documents {
            doc.backup_timer = None;
        }
        // `onBeforeShutdownWithModified`: what auto save covers is saved first.
        let files = &self.settings.settings().files;
        let covered: Vec<DocId> = if files.auto_save == nv_settings::AutoSave::Off {
            Vec::new()
        } else {
            self.documents
                .iter()
                .filter(|d| d.auto_saves() && d.is_dirty(cx) && self.auto_save_allowed(d.id))
                .map(|d| d.id)
                .collect()
        };
        if covered.is_empty() {
            self.confirm_shutdown_now(reason, window, cx, proceed);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            for id in covered {
                let saved = update_workbench(&this, cx, move |wb, window, cx| {
                    wb.save_document_with(
                        id,
                        false,
                        SaveOptions {
                            skip_participants: true,
                            ..SaveOptions::auto(nv_editor::save_actions::SaveReason::AutoAfterDelay)
                        },
                        window,
                        cx,
                    )
                })
                .await;
                if let Some(saved) = saved {
                    saved.await;
                }
            }
            update_workbench(&this, cx, move |wb, window, cx| {
                wb.confirm_shutdown_now(reason, window, cx, proceed)
            })
            .await;
        })
        .detach();
    }

    fn confirm_shutdown_now(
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
        let backup_id = self.backup_id();
        let dirty: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| d.is_dirty(cx))
            .map(|d| d.id)
            .collect();
        if dirty.is_empty() {
            self.discard_for_clean_shutdown(&store, &backup_id);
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
        let wanted: Vec<DocId> = match set {
            BackupSet::All => dirty.clone(),
            BackupSet::Nothing => Vec::new(),
        };
        let jobs: Vec<BackupJob> = wanted
            .iter()
            .filter_map(|id| self.backup_job(*id, cx))
            .collect();
        let snapshot_versions: HashMap<DocId, u64> =
            jobs.iter().map(|j| (j.id, j.meta.version_id)).collect();
        let written_to: HashMap<DocId, Located> = jobs
            .iter()
            .map(|j| (j.id, (j.window.clone(), j.key.clone())))
            .collect();
        let slow = cx.try_global::<SlowBackups>().map(|s| s.0);
        let force = match reason {
            ShutdownReason::Close | ShutdownReason::Load => CLOSE_ANYWAY,
            ShutdownReason::Quit => QUIT_ANYWAY,
            ShutdownReason::Reload => RELOAD_ANYWAY,
        };
        type Proceed = dyn FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>);
        let proceed: std::rc::Rc<std::cell::RefCell<Option<Box<Proceed>>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Some(Box::new(proceed))));
        cx.spawn_in(window, async move |this, cx| {
            // 1. The backups, with the modal when they take long (`withProgress` with
            // `delay: 800`): it closes when the backups are done, whatever came of them.
            let done: Arc<Mutex<Vec<BackupResult>>> = Arc::default();
            if !jobs.is_empty() {
                let sink = done.clone();
                let executor = cx.background_executor().clone();
                let work = cx.background_executor().spawn(async move {
                    for job in jobs {
                        if let Some(delay) = slow {
                            executor.timer(delay).await;
                        }
                        let id = job.id;
                        let result = job.run().map_err(|e| e.to_string());
                        sink.lock().expect("backup results").push((id, result));
                    }
                });
                let timer = cx.background_executor().timer(PROGRESS_DELAY);
                match futures::future::select(work, timer).await {
                    futures::future::Either::Left(_) => {}
                    futures::future::Either::Right((_, work)) => {
                        let asked = update_workbench(&this, cx, |wb, window, cx| {
                            wb.show_dialog(slow_backups_dialog(), window, cx)
                        })
                        .await;
                        if let Some(asked) = asked {
                            // Cancel stops waiting; what is not backed up by then is asked about.
                            futures::future::select(work, asked).await;
                        } else {
                            work.await;
                        }
                        update_workbench(&this, cx, |wb, window, cx| {
                            wb.dismiss_dialog_titled(BACKING_UP_SLOW, window, cx)
                        })
                        .await;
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
            let backed_versions: HashMap<DocId, u64> = backed
                .iter()
                .filter_map(|id| snapshot_versions.get(id).map(|v| (*id, *v)))
                .collect();
            let backed_locs: Vec<(DocId, Located)> = backed
                .iter()
                .filter_map(|id| written_to.get(id).map(|l| (*id, l.clone())))
                .collect();
            let remaining = update_workbench(&this, cx, {
                let proceed = proceed.clone();
                move |wb, window, cx| {
                    // What was written is this window's, and the backups its documents had
                    // before a rename or a folder change are moot now (the timers that would
                    // have retired them were cancelled).
                    for (id, located) in backed_locs {
                        wb.hot_exit.owned.insert(located.clone());
                        wb.retire_stale_backups(id, &store, &located);
                    }
                    // Text typed after a snapshot is not in that backup: a dirty document
                    // counts as backed up only while it is clean or still at the version
                    // written. Checked right before `proceed` so nothing can slip between.
                    let remaining: Vec<DocId> = dirty
                        .iter()
                        .copied()
                        .filter(|id| {
                            wb.doc(*id).is_some_and(|d| {
                                if !d.is_dirty(cx) {
                                    return false;
                                }
                                match backed_versions.get(id) {
                                    Some(v) => {
                                        d.primary_view().read(cx).editor().alternative_version()
                                            != *v
                                    }
                                    None => true,
                                }
                            })
                        })
                        .collect();
                    if remaining.is_empty() {
                        if let Some(p) = proceed.borrow_mut().take() {
                            p(wb, window, cx);
                        }
                        None
                    } else {
                        Some(remaining)
                    }
                }
            })
            .await
            .flatten();
            // 2. Everything is backed up at its current text: nothing to ask (`proceed` ran).
            let Some(remaining) = remaining else { return };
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
                    let proceed = proceed.clone();
                    update_workbench(&this, cx, move |wb, window, cx| {
                        if let Some(p) = proceed.borrow_mut().take() {
                            p(wb, window, cx);
                        }
                    })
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
                    let proceed = proceed.clone();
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
                        if let Some(p) = proceed.borrow_mut().take() {
                            p(wb, window, cx);
                        }
                    })
                    .await;
                }
                1 => {
                    let proceed = proceed.clone();
                    update_workbench(&this, cx, move |wb, window, cx| {
                        for id in &remaining {
                            wb.discard_backup(*id, cx);
                        }
                        if let Some(p) = proceed.borrow_mut().take() {
                            p(wb, window, cx);
                        }
                    })
                    .await;
                }
                _ => {}
            }
        })
        .detach();
    }

    /// Nothing is unsaved: the backups that served go (`onBeforeShutdownWithoutModified`:
    /// `discardBackups({except: workbenchState === EMPTY ? [] : unrestoredBackups})`, WB
    /// 19419540).
    /// - An empty window owns its folder: everything in it goes, a backup that cannot be
    ///   brought back too (a path that is a folder now, an unreadable file), so a window with
    ///   nothing to show does not reopen for ever. A file's backup whose text is still waiting
    ///   for its document stays: the bundle had opened every backup before the window could
    ///   close, and here a tab closed before its file loaded never showed the text.
    /// - A folder window shares its folder's backups with whoever else has that folder open
    ///   (another window of it, a crashed one): only the backups this window wrote or
    ///   brought back go, and never one that was not brought back.
    fn discard_for_clean_shutdown(&mut self, store: &BackupStore, backup_id: &str) {
        if self.folder.is_none() {
            let pending = &self.hot_exit.pending;
            let waiting: Vec<BackupKey> = self
                .hot_exit
                .unrestored
                .iter()
                .filter(|(dir, key)| {
                    dir == backup_id
                        && matches!(key, BackupKey::File(p)
                            if pending.contains_key(&crate::documents::absolute_clean(p.clone())))
                })
                .map(|(_, key)| key.clone())
                .collect();
            store.discard_window_except(backup_id, &waiting);
            self.hot_exit.owned.clear();
            self.hot_exit
                .unrestored
                .retain(|(dir, key)| dir == backup_id && waiting.contains(key));
            return;
        }
        let owned: Vec<Located> = self.hot_exit.owned.drain().collect();
        for located in owned {
            if !self.hot_exit.unrestored.contains(&located) {
                store.discard(&located.0, &located.1);
            }
        }
    }

    /// Every dirty document's backup, written now on this thread (the app is ending: no
    /// background write would finish). The timers go first, so none writes after.
    fn back_up_dirty_now(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.backup_store(cx) else {
            return;
        };
        for doc in &mut self.documents {
            doc.backup_timer = None;
        }
        let dirty: Vec<DocId> = self
            .documents
            .iter()
            .filter(|d| d.is_dirty(cx))
            .map(|d| d.id)
            .collect();
        for id in dirty {
            let Some(job) = self.backup_job(id, cx) else {
                continue;
            };
            let located = (job.window.clone(), job.key.clone());
            match job.run() {
                Ok(()) => {
                    self.hot_exit.unrestored.remove(&located);
                    self.hot_exit.owned.insert(located.clone());
                    self.retire_stale_backups(id, &store, &located);
                }
                Err(err) => tracing::error!(%err, "backing up at quit failed"),
            }
        }
    }

    /// Closes the dialog on screen if it is the one titled `message` (the backup progress
    /// dialog, whose work ended).
    fn dismiss_dialog_titled(
        &mut self,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog_message(cx).as_deref() == Some(message) {
            self.dismiss_dialog(window, cx);
        }
    }

    /// Brings back this window's backups (`restore_session` calls this once its tabs are
    /// open, and opening a folder does): a file's waits for its text, an untitled document is
    /// made. A backup that is not brought back stays on disk, and stays "unrestored".
    pub(crate) fn restore_backups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.backup_store(cx) else {
            return;
        };
        let backup_id = self.backup_id();
        if !self.hot_exit.restored_dirs.insert(backup_id.clone()) {
            return;
        }
        let mut opened = false;
        for key in store.list(&backup_id) {
            let located = (backup_id.clone(), key.clone());
            if self.hot_exit.owned.contains(&located)
                && self
                    .documents
                    .iter()
                    .any(|d| self.backup_key(d.id).as_ref() == Some(&key))
            {
                // This window's own backup of a document it has open: the window left the
                // folder and came back before that document's backup under the other folder
                // was written, so this one is still there. The document is the text.
                continue;
            }
            let Some((meta, content)) = store.read(&backup_id, &key) else {
                // Whole by its length but unreadable now: it stays where it is.
                self.hot_exit.unrestored.insert(located);
                continue;
            };
            self.hot_exit.unrestored.insert(located);
            match key {
                BackupKey::File(path) => {
                    let path = crate::documents::absolute_clean(path);
                    if path.is_dir() {
                        // Nothing to open it as; the text stays in the backup.
                        continue;
                    }
                    if let Some(id) = self.doc_for_path(&path) {
                        // Already open. The bundle's `restoreBackups` (WB 19414370) only
                        // resolves editors for working copies that are not open: an open
                        // document that was edited keeps its text, and the backup stays
                        // where it is, not brought back, with nothing deleted.
                        if self.doc(id).is_some_and(|d| d.is_dirty(cx)) {
                            continue;
                        }
                        // Opened by the session and not edited; its text may be here.
                        self.hot_exit.pending.insert(path.clone(), (meta, content));
                        self.apply_restored_backup(id, cx);
                    } else {
                        self.hot_exit.pending.insert(path.clone(), (meta, content));
                        // A file the session did not bring back (gone, or not a tab): it
                        // opens, as a new file when it is missing.
                        self.open_restored_file(path, window, cx);
                        opened = true;
                    }
                }
                BackupKey::Untitled(n) => self.restore_untitled(n, &meta, content, window, cx),
            }
        }
        if opened {
            self.sync_editor_state(window, cx);
        }
    }

    /// A backed-up file comes back the way the bundle's `restoreBackups` resolves it (WB
    /// 19414370: `openEditors` with `pinned`, `preserveFocus` and `inactive`, and no
    /// `validateTrust`): a pinned tab in this window that does not take the active one's place.
    /// It is not a user's open: no trust prompt (the text was this window's before), no recent
    /// file, and no other window that has the file's folder takes it.
    fn open_restored_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let group = self.groups.active_index();
        let active = self.groups.active_group().active_doc();
        let id = self.start_open_at_opts(
            path,
            nv_workspace::OpenMode::Pinned,
            true,
            (None, false),
            false,
            window,
            cx,
        );
        if let Some(active) = active.filter(|a| *a != id)
            && let Some(tab) = self.groups.groups()[group].index_of(active)
        {
            self.groups.activate(group, tab);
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
        let mut n = n;
        if self.documents.iter().any(|d| d.untitled == Some(n)) {
            // That number is another open document's (one carried in from the window's
            // previous folder): the backup is another text and comes back under a free
            // number, before that document's own backup is written over it. When it cannot be
            // moved it stays, unrestored.
            let dir = self.backup_id();
            let Some(store) = self.backup_store(cx) else {
                return;
            };
            let open: Vec<u32> = self.documents.iter().filter_map(|d| d.untitled).collect();
            let Some(m) = store.renumber_untitled(&dir, n, &dir, &|m| open.contains(&m)) else {
                return;
            };
            self.hot_exit
                .unrestored
                .remove(&(dir, BackupKey::Untitled(n)));
            n = m;
        }
        let language = meta
            .language
            .as_deref()
            .and_then(|l| self.languages.by_id(l));
        let mut file_meta = self.new_file_meta(None);
        if let Some(info) = meta.encoding.as_deref().and_then(nv_fs::encoding::info) {
            file_meta.encoding = info.id;
        }
        let id = self.insert_document(
            None,
            Some(n),
            Editor::new(Buffer::new(&content), language, EditorOptions::default()),
            file_meta,
            window,
            cx,
        );
        self.groups.open(id, nv_workspace::OpenMode::Pinned, None);
        self.refresh_name(id, cx);
        self.sync_editor_state(window, cx);
        let located = (self.backup_id(), BackupKey::Untitled(n));
        self.hot_exit.unrestored.remove(&located);
        self.hot_exit.owned.insert(located);
    }

    /// Whether a restored backup waits for the text of `path`.
    pub(crate) fn has_pending_backup(&self, path: &std::path::Path) -> bool {
        self.hot_exit.pending.contains_key(path)
    }

    /// A restored file's text arrived: the backup replaces it, so the document is dirty
    /// with the unsaved text. When the file changed on disk since the backup, the saved
    /// modification time is the document's, so the save asks about the conflict. The
    /// backup's own encoding is the document's (the text may not survive the one the file
    /// was read with), and a read-only editor takes the text all the same: what could not
    /// be applied stays in the backup.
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
        let Some(doc) = self.doc(id) else {
            self.hot_exit.pending.insert(path, (meta, content));
            return;
        };
        let view = doc.primary_view().clone();
        let new_file = doc.new_file;
        let recorded = meta
            .encoding
            .as_deref()
            .and_then(nv_fs::encoding::info)
            .map(|i| i.id);
        let switch_encoding = recorded.filter(|r| *r != doc.meta.encoding);
        let backup_text = content.clone();
        let applied = view.update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let was_read_only = e.options.read_only;
                e.options.read_only = false;
                let len = e.rope().len_bytes();
                let result = e.apply_edits(&[nv_text::TextEdit {
                    range: 0..len,
                    new_text: content,
                }]);
                e.options.read_only = was_read_only && switch_encoding.is_none();
                match result {
                    Ok(_) => true,
                    Err(err) => {
                        tracing::warn!(%err, "backup not restored");
                        false
                    }
                }
            })
        });
        if !applied {
            // Not applied: the backup is kept, and waits for another chance.
            self.hot_exit.pending.insert(path, (meta, backup_text));
            return;
        }
        drop(backup_text);
        let located = (self.backup_id(), BackupKey::File(path));
        self.hot_exit.unrestored.remove(&located);
        self.hot_exit.owned.insert(located);
        if let Some(doc) = self.doc_mut(id) {
            if let Some(encoding) = switch_encoding {
                doc.meta.encoding = encoding;
                doc.meta.read_only = false;
                doc.meta.replacements = 0;
            }
            if !new_file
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
        }
        self.refresh_name(id, cx);
    }
}

/// The modal that shows while backups take long.
fn slow_backups_dialog() -> DialogSpec {
    let cancel = DialogButton {
        label: CANCEL.to_string(),
        sublabel: None,
        id: 0,
    };
    DialogSpec {
        message: BACKING_UP_SLOW.to_string(),
        details: vec![BACKING_UP_SLOW_DETAIL.to_string()],
        icon: Some(DialogIcon::Info),
        buttons: vec![cancel.clone()],
        cancel: Some(cancel),
        checkbox: None,
        disable_close: false,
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
