//! The open folder (VS Code's single-folder workspace): Open Folder / Open File or Folder,
//! Close Folder, the folder's `.vscode/settings.json`, the window title and command center
//! naming it, and what is remembered across sessions (recently opened folders and files,
//! each folder's editor history) in `storage.json`.
use crate::{
    documents::update_workbench,
    open_paths::OpenOrigin,
    settings::SettingsWatch,
    workbench::{MessageSource, Workbench},
};
use gpui::{App, Context, Global, PathPromptOptions, PromptLevel, Window};
use nv_workspace::Storage;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// `storage.json`: where it lives (`None` keeps it in memory, as in tests) and its contents.
pub struct StorageGlobal {
    pub path: Option<PathBuf>,
    pub data: Storage,
    writer: Arc<StorageWriter>,
}
impl Global for StorageGlobal {}

/// Writes `storage.json` off the UI thread: the latest contents wait in `pending`, and one
/// background write at a time takes them, so a burst of changes is written once or twice.
#[derive(Default)]
struct StorageWriter {
    /// The latest contents not yet written, numbered in the order they were made.
    pending: Mutex<Option<(u64, String)>>,
    /// Held for a whole write: the number of the contents last written. Writes happen one at
    /// a time, and older contents never land after newer ones.
    written: Mutex<u64>,
    generation: AtomicU64,
    /// A background task is writing (or about to).
    running: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl StorageWriter {
    fn submit(&self, json: String) {
        let mut pending = lock(&self.pending);
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        *pending = Some((generation, json));
    }

    /// Write the pending contents with `write`, after any write in flight has finished.
    /// `false` when nothing was pending.
    fn write_pending(&self, path: &Path, write: impl Fn(&Path, &str)) -> bool {
        let mut written = lock(&self.written);
        let Some((generation, json)) = lock(&self.pending).take() else {
            return false;
        };
        if generation > *written {
            write(path, &json);
            *written = generation;
        }
        true
    }

    fn write(path: &Path, json: &str) {
        if let Err(err) = Storage::write_json(path, json) {
            tracing::warn!(path = %path.display(), %err, "cannot write storage");
        }
    }
}

/// Read `storage.json` from `path` and keep writing it there.
pub fn load_storage(cx: &mut App, path: PathBuf) {
    let data = Storage::load(&path);
    cx.set_global(StorageGlobal {
        path: Some(path),
        data,
        writer: Arc::default(),
    });
}

/// [`load_storage`] for the parity capture (`NOTVSCODE_WINDOW_BOUNDS`), which may run beside
/// the user's notvscode: the state is read, and every change stays in memory.
pub fn load_storage_read_only(cx: &mut App, path: PathBuf) {
    let data = Storage::load(&path);
    cx.set_global(StorageGlobal {
        path: None,
        data,
        writer: Arc::default(),
    });
}

/// The remembered state (empty and in memory until [`load_storage`]).
pub fn storage(cx: &App) -> Option<&Storage> {
    cx.try_global::<StorageGlobal>().map(|s| &s.data)
}

/// Change the remembered state and write it out in the background (errors are logged,
/// never fatal).
pub fn update_storage(cx: &mut App, f: impl FnOnce(&mut Storage)) {
    if !cx.has_global::<StorageGlobal>() {
        cx.set_global(StorageGlobal {
            path: None,
            data: Storage::default(),
            writer: Arc::default(),
        });
    }
    let global = cx.global_mut::<StorageGlobal>();
    f(&mut global.data);
    let Some(path) = global.path.clone() else {
        return;
    };
    let json = match global.data.to_json() {
        Ok(json) => json,
        Err(err) => {
            tracing::warn!(%err, "cannot serialize storage");
            return;
        }
    };
    let writer = global.writer.clone();
    writer.submit(json);
    if writer.running.swap(true, Ordering::AcqRel) {
        return;
    }
    cx.background_executor()
        .spawn(async move {
            loop {
                while writer.write_pending(&path, StorageWriter::write) {}
                writer.running.store(false, Ordering::Release);
                // Contents that arrived after the last take, while `running` was still set.
                let more = lock(&writer.pending).is_some();
                if !more || writer.running.swap(true, Ordering::AcqRel) {
                    break;
                }
            }
        })
        .detach();
}

/// Before quitting: wait for a background write in flight to finish, then write what is still
/// waiting to be written.
pub fn flush_storage(cx: &mut App) {
    let Some(global) = cx.try_global::<StorageGlobal>() else {
        return;
    };
    if let Some(path) = &global.path {
        global.writer.write_pending(path, StorageWriter::write);
    }
}

/// The folder's display name (`${rootName}`): its last component.
pub fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.display().to_string())
}

/// `~/…` for paths under the home directory, like VS Code's `tildify`.
pub fn tildify(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    nv_workspace::tildify(path, home.as_deref())
}

impl Workbench {
    /// `workbench.action.files.openFileFolder` (Cmd+O on macOS): one panel for files and
    /// folders; a folder opens as the workspace, files open as editors.
    pub fn open_file_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_paths(true, true, window, cx);
    }

    /// `workbench.action.files.openFolder`: the panel for folders only.
    pub fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_paths(false, true, window, cx);
    }

    fn prompt_paths(
        &mut self,
        files: bool,
        directories: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: files,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            update_workbench(&this, cx, |wb, window, cx| {
                wb.open_paths_with_origin(paths, OpenOrigin::FileMenu, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// Paths from a panel or the command line, like `code a b`: the first folder becomes the
    /// workspace, and the files open in tabs (the first activated) and are remembered as
    /// recent. With `create_missing`, a path that does not exist opens as a new file.
    pub fn open_paths_or_folder(
        &mut self,
        paths: Vec<PathBuf>,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_paths_or_folder_with(paths, create_missing, false, window, cx)
    }

    /// [`Workbench::open_paths_or_folder`] for a window that is asked to open them: with
    /// `startup_editor`, a folder that really replaces this window's workspace (no other
    /// window has it, this one does not already, a chat was not left running, and no file
    /// came along) is followed by `workbench.startupEditor`, as a reloaded window would be.
    pub(crate) fn open_paths_or_folder_with(
        &mut self,
        paths: Vec<PathBuf>,
        create_missing: bool,
        startup_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
            paths.into_iter().partition(|p| p.is_dir());
        let files: Vec<PathBuf> = files
            .into_iter()
            .map(|p| std::path::absolute(&p).unwrap_or(p))
            .collect();
        if let Some(folder) = folders.into_iter().next() {
            // A folder another window has open takes the files too: that window is focused and
            // opens them (MAIN 910500-911900 `doOpenFilesInExistingWindow` with the files).
            let canonical = folder.canonicalize().unwrap_or_else(|_| folder.clone());
            if self.folder.as_ref() != Some(&canonical)
                && let Some(other) = self.focus_window_of(&canonical, window, cx)
            {
                if !files.is_empty() {
                    let _ = other.update(cx, |wb, window, cx| {
                        wb.open_files_with_trust(files, create_missing, window, cx)
                    });
                }
                return;
            }
            self.open_folder_with(folder, startup_editor && files.is_empty(), window, cx);
        }
        if !files.is_empty() {
            // Files outside the trusted set may need the user's say (Workspace Trust).
            self.open_files_with_trust(files, create_missing, window, cx);
        }
    }

    /// A folder opens as the workspace; a file opens (and is remembered as recent).
    pub fn open_file_or_folder(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_dir() {
            self.open_folder(path, window, cx);
        } else {
            let abs = std::path::absolute(&path).unwrap_or(path);
            self.open_files_with_trust(vec![abs], false, window, cx);
        }
    }

    /// Make `folder` this window's workspace. Open editors stay open (VS Code reloads the
    /// window and restores the new folder's editors instead).
    pub fn open_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_folder_with(folder, false, window, cx)
    }

    /// [`Workbench::open_folder`]; with `startup_editor`, `workbench.startupEditor` runs once
    /// the window has switched to the folder (not when the folder was only brought forward,
    /// was already this window's, is not a folder, or the switch waits on an answer).
    pub(crate) fn open_folder_with(
        &mut self,
        folder: PathBuf,
        startup_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = folder
            .canonicalize()
            .unwrap_or_else(|_| std::path::absolute(&folder).unwrap_or(folder));
        if !folder.is_dir() {
            self.show_error(format!(
                "Unable to open '{}': not a folder.",
                folder_name(&folder)
            ));
            cx.notify();
            return;
        }
        if self.folder.as_ref() != Some(&folder)
            && self.focus_window_of(&folder, window, cx).is_some()
        {
            // A folder is open in one window: that one is brought forward (MAIN 910900
            // `doOpenFolderOrWorkspace` skips a folder an open window shows, and
            // `focusMainOrChildWindow` focuses it).
            return;
        }
        if self.folder.as_ref() == Some(&folder) {
            // The chat keeps working in it.
            self.open_folder_now(folder, window, cx);
            self.restore_backups(window, cx);
            return;
        }
        crate::chat::confirm_workspace_change(self, window, cx, move |wb, window, cx| {
            wb.open_folder_now(folder, window, cx);
            // The folder's unsaved text comes back (`restoreBackups` of the new workspace).
            wb.restore_backups(window, cx);
            if startup_editor {
                wb.apply_startup_editor(window, cx);
            }
        });
    }

    /// Brings forward the other window that has `folder` open, and returns it.
    pub(crate) fn focus_window_of(
        &self,
        folder: &std::path::Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::WindowHandle<Workbench>> {
        let me = window.window_handle().window_id();
        let found = cx
            .windows()
            .into_iter()
            .filter(|w| w.window_id() != me)
            .filter_map(|w| w.downcast::<Workbench>())
            .find(|w| {
                w.read(cx)
                    .is_ok_and(|wb| wb.folder.as_deref() == Some(folder))
            });
        if let Some(other) = &found {
            let _ = other.update(cx, |_, window, _| window.activate_window());
        }
        found
    }

    pub(crate) fn open_folder_now(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        update_storage(cx, |s| s.add_recent_folder(folder.clone()));
        let switching = self.folder.as_ref() != Some(&folder);
        let backup_dir = self.backup_id();
        self.folder = Some(folder.clone());
        // The window's backups are the folder's now: those of the open editors follow.
        self.backup_dir_changed(&backup_dir, window, cx);
        if switching {
            self.left_backup_dir(&backup_dir);
        }
        // Review Focus 2: Workspace Trust is decided from the store before anything the
        // folder controls starts or is read: its settings, its language servers, Git and
        // terminals. A different folder first closes every gate and forgets the old folder's
        // settings, so nothing of the old folder runs under the new one's trust.
        if switching {
            self.fence_folder_switch(window, cx);
        }
        self.refresh_trust(window, cx);
        if !switching {
            self.lsp_folder_changed(cx);
        }
        self.context.set("workbenchState", "folder");
        self.context.set("workspaceFolderCount", 1.0);
        let settings = nv_settings::workspace_settings_path(&folder);
        self.workspace_watcher = Some(SettingsWatch::new(
            cx,
            &settings,
            reload_every_workspace_settings,
        ));
        crate::snippets::set_workspace_snippets(
            cx,
            window.window_handle().window_id(),
            Some(&folder),
        );
        self.reload_workspace_settings(window, cx);
        // Whether the folder's settings applied or not (a broken or unreadable file applies
        // nothing, and untrusted to untrusted changes no trust), the Settings editor follows
        // the folder: its Workspace tab and its pending edits belong to the new one.
        self.sync_settings_editor(cx);
        self.on_folder_changed(window, cx);
        self.sync_editor_state(window, cx);
        // The window has the new folder and its trust: the startup dialog, if the rules ask.
        self.show_modal_on_start(window, cx);
    }

    /// The folder is about to change: no gate is open, the old folder's workspace settings
    /// are gone and the language servers are rooted at the new folder, all before its trust
    /// is decided. Trust then reopens the gates for the folder it is granted to.
    fn fence_folder_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_trust_closed(window, cx);
        if let Err(err) = self.settings.set_workspace(None) {
            tracing::warn!(%err, "workspace settings not applied");
        }
        self.lsp_folder_changed(cx);
    }

    /// `workbench.action.closeFolder`: close the editors (asking for dirty ones) and go
    /// back to an empty window. Cancel at the prompt keeps the folder open (VS Code's dirty
    /// confirmation vetoes the close).
    pub fn close_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder.is_none() {
            return;
        }
        crate::chat::confirm_workspace_change(self, window, cx, |wb, window, cx| {
            wb.close_folder_now(window, cx)
        });
    }

    fn close_folder_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder.is_none() {
            return;
        }
        self.close_all_editors_then(window, cx, |wb, window, cx| wb.forget_folder(window, cx));
    }

    /// Back to an empty window once the folder's editors are closed.
    fn forget_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backup_dir = self.backup_id();
        self.folder = None;
        self.left_backup_dir(&backup_dir);
        // The folder's gates close and its settings go first; an empty window then follows
        // `security.workspace.trust.emptyWindow`.
        self.fence_folder_switch(window, cx);
        self.refresh_trust(window, cx);
        self.workspace_watcher = None;
        crate::snippets::set_workspace_snippets(cx, window.window_handle().window_id(), None);
        self.context.set("workbenchState", "empty");
        self.context.set("workspaceFolderCount", 0.0);
        self.clear_workspace_settings(window, cx);
        self.on_folder_changed(window, cx);
        self.sync_editor_state(window, cx);
    }

    /// Re-read the open folder's `.vscode/settings.json` and apply it. The watch on it
    /// first moves into `.vscode` once that folder exists.
    pub fn reload_workspace_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(folder), Some(watch)) = (&self.folder, &mut self.workspace_watcher) {
            let path = nv_settings::workspace_settings_path(folder);
            watch.follow(cx, &path, reload_every_workspace_settings);
        }
        let Some(path) = self
            .folder
            .as_deref()
            .map(nv_settings::workspace_settings_path)
        else {
            self.clear_workspace_settings(window, cx);
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => Some(t),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "cannot read workspace settings");
                self.workspace_settings_error(&path, &err.to_string(), cx);
                return;
            }
        };
        match self.settings.set_workspace(text.as_deref()) {
            Ok(()) => {
                self.clear_message(&MessageSource::WorkspaceSettings);
                self.apply_settings(window, cx);
                self.apply_color_theme(window, false, cx);
                self.lsp_settings_changed();
            }
            Err(err) => {
                tracing::warn!(%err, "workspace settings not applied");
                let err = err.to_string();
                let detail = err.strip_prefix("settings.json: ").unwrap_or(&err);
                self.workspace_settings_error(&path, detail, cx);
            }
        }
    }

    /// No folder: drop the workspace layer and apply that.
    fn clear_workspace_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = self.settings.set_workspace(None) {
            tracing::warn!(%err, "workspace settings not applied");
        }
        self.clear_message(&MessageSource::WorkspaceSettings);
        self.apply_settings(window, cx);
        self.apply_color_theme(window, false, cx);
        self.lsp_settings_changed();
    }

    /// The folder's settings file cannot be read or parsed: the previous settings stay, and
    /// a notification says why (until the file is fixed).
    fn workspace_settings_error(&mut self, path: &Path, detail: &str, cx: &mut Context<Self>) {
        self.show_keyed_error(
            &MessageSource::WorkspaceSettings,
            format!(
                "Unable to apply the workspace settings in '{}': {detail}",
                tildify(path)
            ),
        );
        cx.notify();
    }

    /// `workbench.action.clearRecentFiles`: asks first, like VS Code.
    pub fn clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Do you want to clear all recently opened files and workspaces?",
            Some("This action is irreversible!"),
            &["Clear", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                update_workbench(&this, cx, |_, _, cx| {
                    update_storage(cx, Storage::clear_recent)
                })
                .await;
            }
        })
        .detach();
    }
}

impl Workbench {
    /// The folder changed: Quick Open re-indexes and the views that show it refresh.
    fn on_folder_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rebuild_file_index(window, cx);
        self.reset_explorer(window, cx);
        self.search_again_in_new_folder(cx);
        crate::chat::folder_changed(self, cx);
        self.discover_repository(window, cx);
        // Written at once, not after the session's delay (M4): a folder change is rare and
        // small, and a crash within the delay would bring the old folder back and leave the
        // new one's backups waiting. After this update, so the tabs a restore opens with the
        // folder are in it.
        cx.defer_in(window, |wb, window, cx| {
            wb.save_session_entry(window, cx);
            flush_storage(cx);
        });
        cx.notify();
    }
}

/// What the workspace settings watch runs: every window re-reads its folder's settings.
fn reload_every_workspace_settings(cx: &mut App) {
    crate::settings::for_each_workbench(cx, |wb, window, cx| {
        wb.reload_workspace_settings(window, cx)
    })
}

impl Workbench {
    /// The folders the workspace settings watch covers. For tests.
    #[doc(hidden)]
    pub fn workspace_settings_watched(&self) -> Vec<PathBuf> {
        self.workspace_watcher
            .as_ref()
            .map(|w| w.dirs().to_vec())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A write that takes a while, like one to a slow disk.
    fn slow_write(path: &Path, json: &str) {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(path, json).unwrap();
    }

    fn fast_write(path: &Path, json: &str) {
        std::fs::write(path, json).unwrap();
    }

    /// The probe: the background write has taken the latest contents and is still writing
    /// when Quit flushes. The flush waits for it, so the contents are on disk after it.
    #[test]
    fn a_flush_waits_for_the_write_in_flight() {
        let dir = std::env::temp_dir().join(format!("nv-storage-flush-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("storage");
        let writer = Arc::new(StorageWriter::default());
        writer.submit("1".into());
        let background = {
            let (writer, path) = (writer.clone(), path.clone());
            std::thread::spawn(move || writer.write_pending(&path, slow_write))
        };
        while lock(&writer.pending).is_some() {
            std::thread::yield_now();
        }
        assert!(!writer.write_pending(&path, fast_write));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "1");
        assert!(background.join().unwrap());

        // Newer contents made while an older write is in flight are written after it.
        writer.submit("2".into());
        let background = {
            let (writer, path) = (writer.clone(), path.clone());
            std::thread::spawn(move || writer.write_pending(&path, slow_write))
        };
        while lock(&writer.pending).is_some() {
            std::thread::yield_now();
        }
        writer.submit("3".into());
        assert!(writer.write_pending(&path, fast_write));
        background.join().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "3");
        std::fs::remove_dir_all(&dir).ok();
    }
}
