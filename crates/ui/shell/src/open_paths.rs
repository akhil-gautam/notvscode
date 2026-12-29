//! Paths that arrive from outside a command line: the Open dialogs, files and folders dropped
//! from the OS, and Dock or Finder opens. One function decides which window each opens in
//! (`window.openFilesInNewWindow`, `window.openFoldersInNewWindow`, nls 8267-8272), and a drop
//! follows VS Code's `ResourcesDropHandler.handleDrop` (WB, `W1`): files open pinned in the
//! group under the pointer, folders go to `handleWorkspaceDrop`.
use crate::Workbench;
use gpui::{App, Context, Window, WindowHandle};
use nv_launch::{
    cli::Target,
    urls::{LaunchPlan, OpenUrl, parse_open_url},
};
use nv_settings::OnOffDefault;
use nv_text::{SelRange, Selections};
use nv_workspace::session::WindowPlan;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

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
    should_open_new_window_with(
        origin,
        WindowForce::default(),
        files_in_new,
        folders_in_new,
        is_mac,
    )
}

/// A command line's window flags (MAIN `startOpenWindow`): `-n` is `forceNewWindow`, `-r`
/// `forceReuseWindow`, and `preferNewWindow` is `!-r && !--wait`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct WindowForce {
    pub force_new: bool,
    pub force_reuse: bool,
    /// `None`: what the origin prefers (the Dock, Finder and the command line prefer a new
    /// window for a folder).
    pub prefer_new: Option<bool>,
}

/// [`should_open_new_window`] with the force flags (1.143.0 MAIN 933274): a forced flag
/// decides for both folders and files; otherwise the settings do, as before.
pub fn should_open_new_window_with(
    origin: OpenOrigin,
    force: WindowForce,
    files_in_new: Tri,
    folders_in_new: Tri,
    is_mac: bool,
) -> (bool, bool) {
    let prefer_new = force.prefer_new.unwrap_or(matches!(
        origin,
        OpenOrigin::DockOrFinder | OpenOrigin::CommandLine
    ));
    let forced = force.force_new || force.force_reuse;
    let folders = match folders_in_new {
        _ if forced => force.force_new && !force.force_reuse,
        Tri::On => true,
        Tri::Off => false,
        Tri::Default => prefer_new,
    };
    let files = match files_in_new {
        _ if forced => force.force_new && !force.force_reuse,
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

/// `file://` URLs from the OS (the Dock, Finder) as paths; other schemes are not paths. Only
/// this machine's (an empty or `localhost` authority).
pub fn paths_from_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|u| match parse_open_url(u) {
            Some(OpenUrl::File(path)) => Some(path),
            _ => None,
        })
        .collect()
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

/// RFC 3986 section 3.1: `scheme = ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`.
fn is_valid_uri_scheme(s: &str) -> bool {
    let mut bytes = s.bytes();
    matches!(bytes.next(), Some(b) if b.is_ascii_alphabetic())
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// Reduces an unrecognized URL to `scheme://host[:port]` (or `scheme:` for opaque URIs) before
/// logging, dropping userinfo, path, query string, and fragment so credentials, OAuth codes,
/// or path-borne tokens never land in the log file (M-6, M-4). Inputs without a valid RFC 3986
/// scheme are logged as `"<unparseable>"` rather than echoed verbatim.
///
/// **Deliberate deviation from VS Code 1.143.0:** VS Code's `handleProtocolUrl` (`out/mainImpl.js`,
/// offset 1173860) logs the full URI at `trace` (`this.logService.trace("app#handleProtocolUrl():",
/// o.toString(!0), s)`). notvscode logs unrecognized URLs at `warn` (which reaches the log file at
/// the default `info` level), so it deliberately logs less to avoid persisting secrets.
pub fn sanitize_url_for_log(url: &str) -> String {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    if let Some((scheme, rest)) = base.split_once("://")
        && is_valid_uri_scheme(scheme)
    {
        let authority = rest.split('/').next().unwrap_or(rest);
        let host_port = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        return format!("{scheme}://{host_port}");
    }
    if let Some((scheme, _)) = base.split_once(':')
        && is_valid_uri_scheme(scheme)
    {
        return format!("{scheme}:");
    }
    "<unparseable>".to_string()
}

/// The Dock or Finder asks the running app to open `urls`: through [`OpenOrigin::DockOrFinder`].
/// Files go to the window whose folder holds the first, else the last active one (or a new
/// window when `window.openFilesInNewWindow` says so); a folder follows
/// [`should_open_new_window`]; with no window open the first opens one.
pub fn open_urls(cx: &mut App, urls: Vec<String>) {
    let mut paths = Vec::new();
    for url in &urls {
        match parse_open_url(url) {
            Some(OpenUrl::File(path)) => paths.push(path),
            Some(OpenUrl::Protocol { target, new_window }) => {
                open_protocol_target(target, new_window, cx)
            }
            None => tracing::warn!(
                url = %sanitize_url_for_log(url),
                "not a URL notvscode opens"
            ),
        }
    }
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

// ---- notvscode://file/… (an external application's request) ----------------------------

/// `security.promptForLocalFileProtocolHandling` (default true).
pub const PROMPT_FOR_LOCAL_FILE_PROTOCOL: &str = "security.promptForLocalFileProtocolHandling";

/// `shouldBlockOpenable`'s confirmation (1.143.0 MAIN ~1172182; `vs/code/electron-main/app`
/// nls 157 `confirmOpenMessageFileOrFolder`, 156 `confirmOpenDetail`, 162 `&&Yes`, 155
/// `&&No`, 160 `doNotAskAgainLocal`; the box is `type: "warning"` with `cancelId: 1`). A
/// `file` authority is always a `fileUri` there, so the message is the file-or-folder one.
pub fn protocol_open_dialog(path: &Path) -> crate::dialog::DialogSpec {
    use crate::dialog::{DialogButton, DialogIcon, DialogSpec};
    let button = |id: u32, label: &str| DialogButton {
        label: label.to_string(),
        sublabel: None,
        id,
    };
    DialogSpec {
        message: format!(
            "An external application wants to open '{}' in {}. Do you want to open this file or folder?",
            crate::folder::tildify(path),
            "notvscode"
        ),
        details: vec![
            "If you did not initiate this request, it may represent an attempted attack on your system. Unless you took an explicit action to initiate this request, you should press 'No'"
                .to_string(),
        ],
        icon: Some(DialogIcon::Warning),
        buttons: vec![button(0, "&&Yes"), button(1, "&&No")],
        cancel: Some(button(1, "&&No")),
        checkbox: Some(("Allow opening local paths without asking".to_string(), false)),
        disable_close: false,
    }
}

/// `handleProtocolUrl` for `notvscode://file/<path>`: on macOS with no window open (or with
/// `windowId=_blank`) a new window; the user is asked first unless
/// `security.promptForLocalFileProtocolHandling` is off ("Allow opening local paths without
/// asking" turns it off); then the path opens in goto mode. Notvscode's dialogs live in a
/// window, so with no window open the empty window opens first and asks (a deviation: VS
/// Code's box is the app's).
pub fn open_protocol_target(target: Target, new_window: bool, cx: &mut App) {
    cx.activate(true);
    let existing = crate::instance::window_holding(&target.path, cx)
        .or_else(|| crate::instance::last_active(cx));
    let host = match existing {
        Some(w) if !new_window => w,
        _ => {
            let Some(w) = crate::window::open_workbench_window(cx, WindowPlan::default(), None)
            else {
                return;
            };
            w
        }
    };
    let _ = host.update(cx, |wb, window, cx| {
        window.activate_window();
        let ask = wb.settings.value(PROMPT_FOR_LOCAL_FILE_PROTOCOL)
            != Some(serde_json::Value::Bool(false));
        if !ask {
            wb.open_target(target, window, cx);
            return;
        }
        let answer = wb.show_dialog(protocol_open_dialog(&target.path), window, cx);
        let handle = window.window_handle();
        cx.spawn(async move |wb, cx| {
            let answer = answer.await;
            if answer.button != Some(0) {
                return;
            }
            // A busy app opens it a frame later.
            nv_widgets::busy::update_window_when_free(handle, cx, |window, cx| {
                let _ = wb.update(cx, |wb, cx| {
                    if answer.checkbox {
                        let _ = wb.write_setting_where_defined(
                            PROMPT_FOR_LOCAL_FILE_PROTOCOL,
                            serde_json::Value::Bool(false),
                            window,
                            cx,
                        );
                    }
                    wb.open_target(target, window, cx);
                });
            })
            .await;
        })
        .detach();
    });
}

/// The byte offset of `line`:`column` (1-based; 0 counts as 1, and past the end clamps to the
/// last line or the line's end).
pub fn position_offset(rope: &nv_text::Rope, line: u32, column: u32) -> usize {
    let row = (line.max(1) - 1) as usize;
    let row = row.min(rope.len_lines().saturating_sub(1));
    let range = rope.line_range(row);
    let text = rope.line_text(row);
    let col = (column.max(1) - 1) as usize;
    range.start + text.char_indices().nth(col).map_or(text.len(), |(i, _)| i)
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// The cursor goes to `line`:`column` of the loaded editor of `path` in `wb`, now or once the
/// file has loaded (it loads in the background), or never when the open fails. Only an open
/// error for `path` itself ends the wait; the path is resolved once here, never per notify.
pub fn reveal_when_loaded(
    wb: &gpui::Entity<Workbench>,
    path: PathBuf,
    line: u32,
    column: u32,
    cx: &mut App,
) {
    let clean = crate::documents::absolute_clean(path);
    let canonical = std::fs::canonicalize(&clean).unwrap_or_else(|_| clean.clone());
    let open_error_key = crate::workbench::MessageSource::Open(clean.clone()).key();
    let find = move |wb: &Workbench| {
        wb.documents
            .iter()
            .find(|d| {
                !d.loading
                    && (d.key.as_deref() == Some(canonical.as_path())
                        || d.path.as_deref() == Some(clean.as_path()))
            })
            .map(|d| d.cursor_view().clone())
    };
    let reveal = move |view: &gpui::Entity<nv_editor_view::EditorView>, cx: &mut App| {
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                let at = position_offset(&ed.rope(), line, column);
                ed.set_selections(Selections::single(SelRange::cursor(at)));
                ed.reveal_primary();
            })
        });
    };
    if let Some(view) = find(wb.read(cx)) {
        reveal(&view, cx);
        return;
    }
    let slot: Rc<RefCell<Option<gpui::Subscription>>> = Rc::default();
    let held = slot.clone();
    let sub = cx.observe(wb, move |wb, cx| {
        let found = find(wb.read(cx));
        let failed = wb.read(cx).has_open_error_key(&open_error_key);
        if let Some(view) = &found {
            reveal(view, cx);
        }
        if found.is_some() || failed {
            held.borrow_mut().take();
        }
    });
    *slot.borrow_mut() = Some(sub);
    // Window close / entity release (and, at worst, a bounded timeout) also ends the wait.
    let release_slot = slot.clone();
    cx.observe_release(wb, move |_, _| {
        release_slot.borrow_mut().take();
    })
    .detach();
    let timer = cx.background_executor().clone();
    let timeout_slot = slot.clone();
    cx.spawn(async move |_| {
        timer.timer(std::time::Duration::from_secs(60)).await;
        timeout_slot.borrow_mut().take();
    })
    .detach();
}

impl Workbench {
    /// Opens `target` here (a folder as the workspace, a file in the active group) and
    /// reveals its line and column once it has loaded. A trust Cancel or an open in another
    /// window never registers a reveal on this window.
    pub fn open_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if target.path.is_dir() {
            self.open_paths_or_folder_with(vec![target.path], false, true, window, cx);
            return;
        }
        if !target.path.exists() {
            self.show_dialog(path_missing_dialog(&target.path), window, cx)
                .detach();
            return;
        }
        let path = target.path.clone();
        if let Some(line) = target.line {
            let wb = cx.entity();
            let column = target.column.unwrap_or(1);
            self.open_files_with_trust_and_then(
                vec![target.path],
                false,
                window,
                cx,
                Box::new(move |_, outcome, _, cx| {
                    if outcome == crate::trust::OpenFilesTrust::Open {
                        cx.defer(move |cx| reveal_when_loaded(&wb, path, line, column, cx));
                    }
                }),
            );
        } else {
            self.open_files_with_trust(vec![target.path], false, window, cx);
        }
    }
}

// ---- after a launch's window is there: goto, diff, --wait --------------------------------

/// What a launch does once its paths are open in `window`: `-g` reveals each file's line and
/// column, `-d` opens the compare editor of its two files (`filesToDiff`), and `--wait`'s marker
/// goes when the files close or the window does (MAIN `handleWaitMarkerFile` and the renderer's
/// `filesToWait`).
pub fn after_open(window: WindowHandle<Workbench>, plan: &LaunchPlan, cx: &mut App) {
    let wait = plan
        .wait
        .then(|| plan.wait_marker.clone())
        .flatten()
        .map(|marker| (plan.files_to_wait(), marker));
    after_open_parts(window, &plan.files, plan.diff.clone(), wait, cx);
}

/// The first launch's [`after_open`]: each window reveals the positions of the files its own
/// plan opened; the diff and `--wait` go to the window of the first file (else the first
/// window). With no window the marker goes at once: nothing could be waited on.
pub fn after_launch(
    opened: &[(WindowPlan, WindowHandle<Workbench>)],
    plan: &LaunchPlan,
    cx: &mut App,
) {
    for (window_plan, window) in opened {
        let mine: Vec<Target> = plan
            .files
            .iter()
            .filter(|t| window_plan.open_files.contains(&t.path))
            .cloned()
            .collect();
        after_open_parts(*window, &mine, None, None, cx);
    }
    let first = plan.files_to_wait().into_iter().next();
    let target = opened
        .iter()
        .find(|(wp, _)| first.as_ref().is_some_and(|f| wp.open_files.contains(f)))
        .or(opened.first())
        .map(|(_, w)| *w);
    let wait = plan
        .wait
        .then(|| plan.wait_marker.clone())
        .flatten()
        .map(|marker| (plan.files_to_wait(), marker));
    match target {
        Some(window) => after_open_parts(window, &[], plan.diff.clone(), wait, cx),
        None => {
            if let Some((_, marker)) = wait {
                let _ = std::fs::remove_file(marker);
            }
        }
    }
}

fn after_open_parts(
    window: WindowHandle<Workbench>,
    reveal: &[Target],
    diff: Option<(PathBuf, PathBuf)>,
    wait: Option<(Vec<PathBuf>, PathBuf)>,
    cx: &mut App,
) {
    let Ok(wb) = window.update(cx, |_, _, cx| cx.entity()) else {
        if let Some((_, marker)) = wait {
            let _ = std::fs::remove_file(marker);
        }
        return;
    };
    if let Some((a, b)) = diff {
        let _ = window.update(cx, |wb, window, cx| wb.compare_two(a, b, window, cx));
    }
    for target in reveal {
        if let Some(line) = target.line {
            reveal_when_loaded(
                &wb,
                target.path.clone(),
                line,
                target.column.unwrap_or(1),
                cx,
            );
        }
    }
    if let Some((files, marker)) = wait {
        track_wait(&wb, files, marker, cx);
    }
}

/// The markers of launches still waiting, deleted when the app quits.
#[derive(Default)]
struct PendingWaits(Vec<PathBuf>);

impl gpui::Global for PendingWaits {}

/// `--wait`: deletes `marker` once the files of `files` that opened in `wb` have all closed
/// (with no files, or when they never open, once the window closes). The waiting launch polls
/// for the deletion.
pub fn track_wait(
    wb: &gpui::Entity<Workbench>,
    files: Vec<PathBuf>,
    marker: PathBuf,
    cx: &mut App,
) {
    cx.default_global::<PendingWaits>().0.push(marker.clone());
    let on_close = marker.clone();
    cx.observe_release(wb, move |_, _| {
        let _ = std::fs::remove_file(&on_close);
    })
    .detach();
    if files.is_empty() {
        return;
    }
    let any_open = move |wb: &Workbench| {
        files.iter().any(|f| {
            wb.documents
                .iter()
                .any(|d| d.path.as_deref().is_some_and(|p| same_file(p, f)))
        })
    };
    let seen = Rc::new(Cell::new(any_open(wb.read(cx))));
    let slot: Rc<RefCell<Option<gpui::Subscription>>> = Rc::default();
    let held = slot.clone();
    let sub = cx.observe(wb, move |wb, cx| {
        if any_open(wb.read(cx)) {
            seen.set(true);
        } else if seen.get() {
            let _ = std::fs::remove_file(&marker);
            held.borrow_mut().take();
        }
    });
    *slot.borrow_mut() = Some(sub);
}

/// Deletes the markers of every launch still waiting: the app is quitting.
pub fn delete_wait_markers(cx: &mut App) {
    if let Some(pending) = cx.try_global::<PendingWaits>() {
        for marker in &pending.0 {
            let _ = std::fs::remove_file(marker);
        }
    }
}
