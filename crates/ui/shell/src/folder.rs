//! The open folder (VS Code's single-folder workspace): Open Folder / Open File or Folder,
//! Close Folder, the folder's `.vscode/settings.json`, the window title and command center
//! naming it, and what is remembered across sessions (recently opened folders and files,
//! each folder's editor history) in `storage.json`.
use crate::{documents::update_workbench, settings::SettingsWatch, workbench::Workbench};
use gpui::{App, Context, Global, PathPromptOptions, PromptLevel, Window};
use nv_workspace::Storage;
use std::path::{Path, PathBuf};

/// `storage.json`: where it lives (`None` keeps it in memory, as in tests) and its contents.
pub struct StorageGlobal {
    pub path: Option<PathBuf>,
    pub data: Storage,
}
impl Global for StorageGlobal {}

/// Read `storage.json` from `path` and keep writing it there.
pub fn load_storage(cx: &mut App, path: PathBuf) {
    let data = Storage::load(&path);
    cx.set_global(StorageGlobal {
        path: Some(path),
        data,
    });
}

/// The remembered state (empty and in memory until [`load_storage`]).
pub fn storage(cx: &App) -> Option<&Storage> {
    cx.try_global::<StorageGlobal>().map(|s| &s.data)
}

/// Change the remembered state and write it out (errors are logged, never fatal).
pub fn update_storage(cx: &mut App, f: impl FnOnce(&mut Storage)) {
    if !cx.has_global::<StorageGlobal>() {
        cx.set_global(StorageGlobal {
            path: None,
            data: Storage::default(),
        });
    }
    let global = cx.global_mut::<StorageGlobal>();
    f(&mut global.data);
    if let Some(path) = &global.path
        && let Err(err) = global.data.save(path)
    {
        tracing::warn!(path = %path.display(), %err, "cannot write storage");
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
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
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
                wb.open_paths_or_folder(paths, false, window, cx)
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
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
            paths.into_iter().partition(|p| p.is_dir());
        if let Some(folder) = folders.into_iter().next() {
            self.open_folder(folder, window, cx);
        }
        let files: Vec<PathBuf> = files
            .into_iter()
            .map(|p| std::path::absolute(&p).unwrap_or(p))
            .collect();
        for file in &files {
            let file = file.clone();
            update_storage(cx, |s| s.add_recent_file(file));
        }
        if !files.is_empty() {
            self.open_paths(files, create_missing, window, cx);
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
            update_storage(cx, |s| s.add_recent_file(abs.clone()));
            self.open_path(abs, window, cx);
        }
    }

    /// Make `folder` this window's workspace. Open editors stay open (VS Code reloads the
    /// window and restores the new folder's editors instead).
    pub fn open_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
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
        update_storage(cx, |s| s.add_recent_folder(folder.clone()));
        self.folder = Some(folder.clone());
        self.context.set("workbenchState", "folder");
        let settings = nv_settings::workspace_settings_path(&folder);
        self.workspace_watcher = Some(SettingsWatch::new(
            cx,
            &settings,
            reload_every_workspace_settings,
        ));
        self.reload_workspace_settings(window, cx);
        self.on_folder_changed(window, cx);
        self.sync_editor_state(window, cx);
    }

    /// `workbench.action.closeFolder`: close the editors (asking for dirty ones) and go
    /// back to an empty window. Cancel at the prompt keeps the folder open (VS Code's dirty
    /// confirmation vetoes the close).
    pub fn close_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder.is_none() {
            return;
        }
        self.close_all_editors_then(window, cx, |wb, window, cx| wb.forget_folder(window, cx));
    }

    /// Back to an empty window once the folder's editors are closed.
    fn forget_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folder = None;
        self.workspace_watcher = None;
        self.context.set("workbenchState", "empty");
        if let Err(err) = self.settings.set_workspace(None) {
            tracing::warn!(%err, "workspace settings not cleared");
        }
        self.apply_settings(window, cx);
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
        let text = self.folder.as_ref().and_then(|f| {
            let path = nv_settings::workspace_settings_path(f);
            match std::fs::read_to_string(&path) {
                Ok(t) => Some(t),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(err) => {
                    tracing::warn!(path = %path.display(), %err, "cannot read workspace settings");
                    None
                }
            }
        });
        if let Err(err) = self.settings.set_workspace(text.as_deref()) {
            tracing::warn!(%err, "workspace settings not applied");
            return;
        }
        self.apply_settings(window, cx);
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
