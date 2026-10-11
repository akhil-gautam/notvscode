//! Paths that arrive from outside a command line: the Open dialogs, files and folders dropped
//! from the OS, and Dock or Finder opens. One function decides which window each opens in
//! (`window.openFilesInNewWindow`, `window.openFoldersInNewWindow`, nls 8267-8272), and a drop
//! follows VS Code's `ResourcesDropHandler.handleDrop` (WB, `W1`): files open pinned in the
//! group under the pointer, folders go to `handleWorkspaceDrop`.
use crate::Workbench;
use gpui::{App, Context, Window};
use nv_settings::OnOffDefault;
use std::path::PathBuf;

/// The three-way value of `window.openFilesInNewWindow` and `window.openFoldersInNewWindow`.
pub type Tri = OnOffDefault;

/// Where one group of paths opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenTarget {
    ThisWindow,
    NewWindow,
}

/// How the paths reached the app: the `default` values of the two settings depend on it
/// ("unless opened via the Dock or from Finder", "unless a folder is picked from within the
/// application").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenOrigin {
    /// File > Open..., Open Folder..., a Welcome link: picked from within the application.
    FileMenu,
    /// Dropped on an editor group.
    OsDropOnEditor,
    /// Dropped elsewhere: the activity bar, the title bar, an empty window.
    OsDropOutsideEditor,
    /// The Dock icon, Finder, `open -a`.
    DockOrFinder,
}

impl OpenOrigin {
    fn is_drop(self) -> bool {
        matches!(self, Self::OsDropOnEditor | Self::OsDropOutsideEditor)
    }
}

/// Where each folder opens, in order, and where the files open.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OpenPlan {
    pub folders: Vec<(PathBuf, OpenTarget)>,
    pub files: (Vec<PathBuf>, OpenTarget),
}

/// Plan `paths` (those that are directories are folders, the rest files). Notvscode has no
/// multi-root workspaces, so of several folders the first follows `window.openFoldersInNewWindow`
/// and each other opens in its own new window (`handleWorkspaceDrop` would make one
/// multi-root workspace of them). A drop opens files in the window it was dropped on, and a
/// drop that has a folder opens only the folders: `handleDrop` returns once
/// `handleWorkspaceDrop` took the drop.
pub fn plan_open(
    paths: &[PathBuf],
    origin: OpenOrigin,
    files_in_new: Tri,
    folders_in_new: Tri,
    has_folder: bool,
    is_mac: bool,
) -> OpenPlan {
    let (folders, files): (Vec<&PathBuf>, Vec<&PathBuf>) = paths.iter().partition(|p| p.is_dir());
    let folder_target = match folders_in_new {
        Tri::Off => OpenTarget::ThisWindow,
        Tri::On => OpenTarget::NewWindow,
        Tri::Default => match origin {
            OpenOrigin::FileMenu => OpenTarget::ThisWindow,
            _ if has_folder => OpenTarget::NewWindow,
            _ => OpenTarget::ThisWindow,
        },
    };
    let file_target = if origin.is_drop() {
        OpenTarget::ThisWindow
    } else {
        match files_in_new {
            Tri::Off => OpenTarget::ThisWindow,
            Tri::On => OpenTarget::NewWindow,
            Tri::Default if is_mac && origin == OpenOrigin::DockOrFinder => OpenTarget::NewWindow,
            Tri::Default => OpenTarget::ThisWindow,
        }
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
                let target = if i == 0 {
                    folder_target
                } else {
                    OpenTarget::NewWindow
                };
                (f.clone(), target)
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
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The Dock or Finder asks the running app to open `urls`: through [`OpenOrigin::DockOrFinder`],
/// in the window that was last active, or in a new one when none is open.
pub fn open_urls(cx: &mut App, urls: Vec<String>) {
    let paths = paths_from_urls(&urls);
    if paths.is_empty() {
        return;
    }
    cx.activate(true);
    let target = cx
        .active_window()
        .and_then(|w| w.downcast::<Workbench>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .rev()
                .find_map(|w| w.downcast::<Workbench>())
        });
    let target = match target {
        Some(t) => Some(t),
        None => crate::window::open_new_window(cx, None),
    };
    if let Some(target) = target {
        let _ = target.update(cx, |wb, window, cx| {
            window.activate_window();
            wb.open_paths_with_origin(paths, OpenOrigin::DockOrFinder, window, cx);
        });
    }
}

impl Workbench {
    /// Open `paths` the way `origin` and the two window settings say (see [`plan_open`]). A
    /// path that no longer exists is skipped with a message, and the rest open.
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
                self.show_error(format!(
                    "Unable to open '{}': the file or folder does not exist.",
                    crate::folder::folder_name(&path)
                ));
            }
        }
        if existing.is_empty() {
            cx.notify();
            return;
        }
        let settings = crate::settings::app_settings(cx).window;
        let plan = plan_open(
            &existing,
            origin,
            settings.open_files_in_new_window,
            settings.open_folders_in_new_window,
            self.folder.is_some(),
            cfg!(target_os = "macos"),
        );
        let anchor = Some(window.bounds());
        for (folder, target) in plan.folders {
            match target {
                OpenTarget::ThisWindow => {
                    self.open_paths_or_folder(vec![folder], false, window, cx)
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
                if let Some(new) = crate::window::open_new_window(cx, anchor) {
                    let _ = new.update(cx, |wb, window, cx| {
                        // Files named without a folder decide the empty window's trust.
                        wb.set_startup_files(files.clone(), window, cx);
                        wb.open_files_with_trust(files, false, window, cx);
                    });
                }
            }
        }
    }

    pub(crate) fn open_folder_in_new_window(
        &mut self,
        folder: PathBuf,
        anchor: Option<gpui::Bounds<gpui::Pixels>>,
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
        if let Some(new) = crate::window::open_new_window(cx, anchor) {
            let _ = new.update(cx, |wb, window, cx| wb.open_folder(folder, window, cx));
        }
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

    /// `security.workspace.trust.untrustedFiles: newWindow`: the files do not open here; an
    /// empty window opens instead (VS Code's `newWindow` choice opens an empty window, where
    /// the files are then outside any trusted folder).
    pub(crate) fn open_files_in_new_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::window::open_new_window(cx, Some(window.bounds()));
    }
}
