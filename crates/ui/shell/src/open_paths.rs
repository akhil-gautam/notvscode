//! Paths that arrive from outside a command line: the Open dialogs, files and folders dropped
//! from the OS, and Dock or Finder opens. One function decides which window each opens in
//! (`window.openFilesInNewWindow`, `window.openFoldersInNewWindow`, nls 8267-8272), and a drop
//! follows VS Code's `ResourcesDropHandler.handleDrop` (WB, `W1`): files open pinned in the
//! group under the pointer, folders go to `handleWorkspaceDrop`.
use crate::Workbench;
use gpui::{App, Context, Window};
use nv_settings::OnOffDefault;
use nv_workspace::session::WindowPlan;
use std::path::{Path, PathBuf};

/// The three-way value of `window.openFilesInNewWindow` and `window.openFoldersInNewWindow`.
pub type Tri = OnOffDefault;

/// Where one group of paths opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenTarget {
    ThisWindow,
    NewWindow,
}

/// How the paths reached the app: the main process's open context (`doOpen`'s `context`), which
/// the `default` values of the two settings depend on ("unless opened via the Dock or from
/// Finder", "unless a folder is picked from within the application").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenOrigin {
    /// File > Open..., Open Folder..., a Welcome link: picked from within the application.
    FileMenu,
    /// Dropped on an editor group.
    OsDropOnEditor,
    /// Dropped elsewhere: the activity bar, the title bar, an empty window.
    OsDropOutsideEditor,
    /// The Dock icon, Finder, `open -a`: context DOCK, `preferNewWindow: true`.
    DockOrFinder,
    /// A later `notvscode a b` launch: context CLI, which prefers a new window for a folder.
    CommandLine,
}

impl OpenOrigin {
    fn is_drop(self) -> bool {
        matches!(self, Self::OsDropOnEditor | Self::OsDropOutsideEditor)
    }
}

/// The main process's `shouldOpenNewWindow`, the one rule every way of opening paths follows:
/// `(open_folder_in_new_window, open_files_in_new_window)`.
/// - Folders: `preferNewWindow` (the Dock, Finder and the command line ask for it; a drop, the
///   File menu and the Open dialogs do not) unless the setting is `on` or `off`, which decides.
///   Whether this window has a folder plays no part.
/// - Files: `window.openFilesInNewWindow` `on` or `off` decides; `default` opens them in a new
///   window on macOS only for the Dock and Finder, elsewhere for everything but the menu and
///   the dialogs.
pub fn should_open_new_window(
    origin: OpenOrigin,
    files_in_new: Tri,
    folders_in_new: Tri,
    is_mac: bool,
) -> (bool, bool) {
    let prefer_new = matches!(origin, OpenOrigin::DockOrFinder | OpenOrigin::CommandLine);
    let folders = match folders_in_new {
        Tri::On => true,
        Tri::Off => false,
        Tri::Default => prefer_new,
    };
    let files = match files_in_new {
        Tri::On => true,
        Tri::Off => false,
        Tri::Default if is_mac => origin == OpenOrigin::DockOrFinder,
        Tri::Default => origin != OpenOrigin::FileMenu,
    };
    (folders, files)
}

/// Where each folder opens, in order, and where the files open.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OpenPlan {
    pub folders: Vec<(PathBuf, OpenTarget)>,
    pub files: (Vec<PathBuf>, OpenTarget),
}

/// Plan `paths` (those that are directories are folders, the rest files) by
/// [`should_open_new_window`]. Notvscode has no multi-root workspaces, so of several folders
/// the first follows the rule and each other opens in its own new window
/// (`handleWorkspaceDrop` would make one multi-root workspace of them). A drop opens files in
/// the window it was dropped on (the renderer's `handleDrop` opens them in the editor group),
/// and a drop that has a folder opens only the folders: `handleDrop` returns once
/// `handleWorkspaceDrop` took the drop.
pub fn plan_open(
    paths: &[PathBuf],
    origin: OpenOrigin,
    files_in_new: Tri,
    folders_in_new: Tri,
    is_mac: bool,
) -> OpenPlan {
    let (folders, files): (Vec<&PathBuf>, Vec<&PathBuf>) = paths.iter().partition(|p| p.is_dir());
    let (folder_new, file_new) =
        should_open_new_window(origin, files_in_new, folders_in_new, is_mac);
    let target = |new: bool| {
        if new {
            OpenTarget::NewWindow
        } else {
            OpenTarget::ThisWindow
        }
    };
    let file_target = if origin.is_drop() {
        OpenTarget::ThisWindow
    } else {
        target(file_new)
    };
    let files = if origin.is_drop() && !folders.is_empty() {
        Vec::new()
    } else {
        files.into_iter().cloned().collect()
    };
    OpenPlan {
        folders: folders
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let t = if i == 0 {
                    target(folder_new)
                } else {
                    OpenTarget::NewWindow
                };
                (f.clone(), t)
            })
            .collect(),
        files: (files, file_target),
    }
}

/// `file://` URLs from the OS (the Dock, Finder) as paths; other schemes are not paths.
pub fn paths_from_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|u| {
            let rest = u.strip_prefix("file://")?;
            // `file://host/path` and `file:///path`: the path starts at the first slash.
            let path = &rest[rest.find('/')?..];
            Some(PathBuf::from(percent_decode(path)))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Opens the URLs the Dock or Finder hands the app (`on_open_urls`, whose callback runs on
/// no thread of the app's, so it sends them here) for the rest of the process.
pub fn serve_urls(urls: async_channel::Receiver<Vec<String>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(urls) = urls.recv().await {
            // A busy app opens them a frame later.
            nv_widgets::busy::update_app_when_free(cx, |cx| open_urls(cx, urls)).await;
        }
    })
    .detach();
}

/// The Dock or Finder asks the running app to open `urls`: through [`OpenOrigin::DockOrFinder`].
/// Files go to the window whose folder holds the first, else the last active one (or a new
/// window when `window.openFilesInNewWindow` says so); a folder follows
/// [`should_open_new_window`]; with no window open the first opens one.
pub fn open_urls(cx: &mut App, urls: Vec<String>) {
    let paths = paths_from_urls(&urls);
    if paths.is_empty() {
        return;
    }
    cx.activate(true);
    let has_folder = paths.iter().any(|p| p.is_dir());
    let target = if has_folder {
        crate::instance::last_active(cx)
    } else {
        paths
            .first()
            .and_then(|p| crate::instance::window_holding(p, cx))
            .or_else(|| crate::instance::last_active(cx))
    };
    let Some(target) = target else {
        // No window: the first path opens one, a folder before files.
        let existing: Vec<PathBuf> = paths.into_iter().filter(|p| p.exists()).collect();
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
            existing.into_iter().partition(|p| p.is_dir());
        let mut files = Some(files);
        for (i, folder) in folders.into_iter().enumerate() {
            let plan = WindowPlan {
                open_folder: Some(folder),
                open_files: if i == 0 {
                    files.take().unwrap_or_default()
                } else {
                    Vec::new()
                },
                ..WindowPlan::default()
            };
            crate::window::open_workbench_window(cx, plan, None);
        }
        if let Some(files) = files.filter(|f| !f.is_empty()) {
            let plan = WindowPlan {
                open_files: files,
                ..WindowPlan::default()
            };
            crate::window::open_workbench_window(cx, plan, None);
        }
        return;
    };
    let _ = target.update(cx, |wb, window, cx| {
        window.activate_window();
        wb.open_paths_with_origin(paths, OpenOrigin::DockOrFinder, window, cx);
    });
}

/// The dialog `doOpen` shows for a path that is gone (MI nls 4441, 4442, 4443): "Path does not
/// exist", the path (tildified) in the detail, an OK button.
pub fn path_missing_dialog(path: &Path) -> crate::dialog::DialogSpec {
    use crate::dialog::{DialogButton, DialogIcon, DialogSpec};
    DialogSpec {
        message: "Path does not exist".to_string(),
        details: vec![format!(
            "The path '{}' does not exist on this computer.",
            crate::folder::tildify(path)
        )],
        icon: Some(DialogIcon::Info),
        buttons: vec![DialogButton {
            label: "OK".to_string(),
            sublabel: None,
            id: 0,
        }],
        cancel: None,
        checkbox: None,
        disable_close: false,
    }
}

impl Workbench {
    /// Open `paths` the way `origin` and the two window settings say (see [`plan_open`]). A
    /// path that no longer exists gets the bundle's "Path does not exist" dialog, and the
    /// rest open.
    pub fn open_paths_with_origin(
        &mut self,
        paths: Vec<PathBuf>,
        origin: OpenOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut existing = Vec::with_capacity(paths.len());
        for path in paths {
            if path.exists() {
                existing.push(path);
            } else {
                self.show_dialog(path_missing_dialog(&path), window, cx)
                    .detach();
            }
        }
        if existing.is_empty() {
            cx.notify();
            return;
        }
        let settings = crate::settings::app_settings(cx).window.clone();
        let plan = plan_open(
            &existing,
            origin,
            settings.open_files_in_new_window,
            settings.open_folders_in_new_window,
            cfg!(target_os = "macos"),
        );
        let anchor = Some(window.window_bounds());
        for (folder, target) in plan.folders {
            match target {
                OpenTarget::ThisWindow => {
                    // A reload of the window runs the startup editor again.
                    self.open_paths_or_folder_with(vec![folder], false, true, window, cx);
                }
                OpenTarget::NewWindow => self.open_folder_in_new_window(folder, anchor, window, cx),
            }
        }
        let (files, target) = plan.files;
        if files.is_empty() {
            return;
        }
        match target {
            OpenTarget::ThisWindow => self.open_files_with_trust(files, false, window, cx),
            OpenTarget::NewWindow => {
                let plan = WindowPlan {
                    open_files: files,
                    ..WindowPlan::default()
                };
                crate::window::open_workbench_window(cx, plan, anchor);
            }
        }
    }

    pub(crate) fn open_folder_in_new_window(
        &mut self,
        folder: PathBuf,
        anchor: Option<gpui::WindowBounds>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A folder another window has open is brought forward instead.
        let canonical = folder.canonicalize().unwrap_or_else(|_| folder.clone());
        if self.folder.as_ref() == Some(&canonical)
            || self.focus_window_of(&canonical, window, cx).is_some()
        {
            if self.folder.as_ref() == Some(&canonical) {
                window.activate_window();
            }
            return;
        }
        let plan = WindowPlan {
            open_folder: Some(folder),
            ..WindowPlan::default()
        };
        crate::window::open_workbench_window(cx, plan, anchor);
    }

    /// Files and folders dropped from the OS (`ResourcesDropHandler.handleDrop`): the window
    /// comes forward; files open pinned in group `group` (the one under the pointer, or the
    /// active one for a drop outside the editor groups) and join the recent files.
    pub fn drop_external_paths(
        &mut self,
        paths: Vec<PathBuf>,
        group: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_external_paths_with(paths, group, true, window, cx)
    }

    /// [`Workbench::drop_external_paths`] for a drop site with its own `allowWorkspaceOpen`:
    /// without it a dropped folder is ignored (the tab bar's handler).
    pub fn drop_external_paths_with(
        &mut self,
        mut paths: Vec<PathBuf>,
        group: Option<usize>,
        allow_workspace_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !allow_workspace_open {
            paths.retain(|p| !p.is_dir());
        }
        window.activate_window();
        if let Some(gi) = group
            && gi != self.groups.active_index()
        {
            self.groups.focus_group(gi);
        }
        let origin = if group.is_some() {
            OpenOrigin::OsDropOnEditor
        } else {
            OpenOrigin::OsDropOutsideEditor
        };
        self.open_paths_with_origin(paths, origin, window, cx);
    }

    /// `security.workspace.trust.untrustedFiles: newWindow`, or the dialog's "Open in New
    /// Window": the files do not open here but in a new window (`handleWorkspaceTrust`, WB
    /// 7200236: `openWindow(files, {forceNewWindow: true})`). They are that window's startup
    /// files, so it is trusted only if they are.
    pub(crate) fn open_files_in_new_window(
        &mut self,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plan = WindowPlan {
            open_files: files,
            ..WindowPlan::default()
        };
        crate::window::open_workbench_window(cx, plan, Some(window.window_bounds()));
    }
}
