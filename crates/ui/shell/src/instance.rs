//! A second launch's paths, opened by the running instance (VS Code's `LaunchMainService`:
//! `start` and `startOpenWindow`, MAIN 766151, with `windowsMainService.doOpen`, MAIN 909123,
//! and `shouldOpenNewWindow`, MAIN 920772).
use crate::Workbench;
use gpui::{AnyWindowHandle, App, Global, WindowHandle};
use nv_workspace::{
    instance::{Instance, Reply, Request},
    session::{Launch, RestoreSetting, WindowPlan, plan_restore},
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Opens a new window for a plan (the app's own `open_window`).
pub type OpenWindow = Rc<dyn Fn(&mut App, WindowPlan)>;

/// Keeps the instance (its lock and its listener) for the rest of the process, and counts
/// the requests taken from it (for tests).
struct Running(#[allow(dead_code)] Instance, Rc<Cell<usize>>);

impl Global for Running {}

/// Takes the launch requests of later launches for the rest of the process. The listener's
/// thread hands each to this thread, which opens it and then answers the launch.
pub fn serve(mut instance: Instance, open_window: OpenWindow, cx: &mut App) {
    let (tx, rx) = async_channel::unbounded::<(Request, Reply)>();
    instance.serve(move |request, reply| {
        let _ = tx.send_blocking((request, reply));
    });
    let received = Rc::new(Cell::new(0));
    cx.set_global(Running(instance, received.clone()));
    cx.spawn(async move |cx| {
        while let Ok((request, reply)) = rx.recv().await {
            received.set(received.get() + 1);
            let open_window = open_window.clone();
            // A busy app opens it a frame later.
            nv_widgets::busy::update_app_when_free(cx, |cx| {
                open_request(&request, &*open_window, cx)
            })
            .await;
            reply.done();
        }
    })
    .detach();
}

/// How many later launches' requests this instance has taken from its listener (for tests).
#[doc(hidden)]
pub fn requests_received(cx: &App) -> usize {
    cx.try_global::<Running>().map_or(0, |r| r.1.get())
}

/// Opens what a later launch asked for, as `code <args>` does with a running instance. The
/// words are read with the launch's own parser (`nv_launch::cli::parse`), so an option is never
/// a path (pre-audit G-02), and `-n`/`-r` reach the window choice (T4-05):
/// - no paths: `-n` opens a new window, `-r` brings the last active one forward; otherwise the
///   last active window comes forward (a new one with
///   `window.openWithoutArgumentsInNewWindow: on`, or when none is open);
/// - a folder a window has open: that window comes forward and opens the files;
/// - another folder: a new window (`window.openFoldersInNewWindow`, which a launch from the
///   command line takes as "on" unless it is "off" or the launch says `-r` or `--wait`; then
///   the last active window opens it);
/// - files only: the window whose folder holds the first, else the last active window (a new
///   one with `window.openFilesInNewWindow: on` or `-n`).
///
/// Returns the window the request opened in.
pub fn open_request(
    request: &Request,
    open_window: &dyn Fn(&mut App, WindowPlan),
    cx: &mut App,
) -> Option<WindowHandle<Workbench>> {
    // The launch checked the words before it forwarded them (help, version and a goto format
    // error never reach here).
    let args = match nv_launch::cli::parse(request.args.iter().cloned()) {
        Ok(args) => args,
        Err(err) => {
            tracing::warn!(%err, "ignoring a launch request");
            return None;
        }
    };
    let plan = nv_launch::urls::plan_from_args(&args, &request.cwd, &|p| p.is_dir());
    let target = route(&plan, open_window, cx);
    match target {
        Some(window) => crate::open_paths::after_open(window, &plan, cx),
        // Nothing to wait for: the launch must not wait forever.
        None => {
            if let Some(marker) = &plan.wait_marker {
                let _ = std::fs::remove_file(marker);
            }
        }
    }
    target
}

/// The window choice of [`open_request`]; opens the paths and returns the window.
fn route(
    plan: &nv_launch::urls::LaunchPlan,
    open_window: &dyn Fn(&mut App, WindowPlan),
    cx: &mut App,
) -> Option<WindowHandle<Workbench>> {
    if plan.add {
        // No multi-root workspaces: `-a` opens the folders as a plain launch would.
        tracing::warn!("--add is not supported yet: the folders open as they would without it");
    }
    // `app.focus({steal: true})`.
    cx.activate(true);
    // A plan the app's `open_window` opened: the workbench window that was not there before.
    let opened = |cx: &mut App, plan: WindowPlan| -> Option<WindowHandle<Workbench>> {
        let before: Vec<AnyWindowHandle> = cx.windows();
        open_window(cx, plan);
        workbenches(cx).find(|w| !before.contains(&(*w).into()))
    };
    let settings = crate::settings::app_settings(cx);
    let window = &settings.window;
    let force = crate::open_paths::WindowForce {
        force_new: plan.force_new_window,
        force_reuse: plan.force_reuse_window,
        prefer_new: Some(plan.prefer_new_window()),
    };
    // The one routing rule (`shouldOpenNewWindow`), shared with the Dock, drops and the menus.
    let (folder_new, file_new) = crate::open_paths::should_open_new_window_with(
        crate::open_paths::OpenOrigin::CommandLine,
        force,
        window.open_files_in_new_window,
        window.open_folders_in_new_window,
        cfg!(target_os = "macos"),
    );
    let files: Vec<PathBuf> = match &plan.diff {
        Some((a, b)) => vec![a.clone(), b.clone()],
        None => plan.files.iter().map(|t| t.path.clone()).collect(),
    };
    // A diff's two files choose the window and open as one compare editor afterwards.
    let open_files: Vec<PathBuf> = if plan.diff.is_some() {
        Vec::new()
    } else {
        files.clone()
    };
    if let Some(folder) = plan.folders.first() {
        if let Some(target) = window_with_folder(folder, cx) {
            open_in(target, open_files, cx);
            return Some(target);
        }
        if !folder_new && let Some(target) = last_active(cx) {
            let mut paths = vec![folder.clone()];
            paths.extend(open_files);
            open_in(target, paths, cx);
            return Some(target);
        }
        // The folder as a launch opens it: with its editors when it was open before.
        let session = crate::folder::storage(cx)
            .map(|s| s.session.clone())
            .unwrap_or_default();
        let launch = Launch {
            folders: vec![folder.clone()],
            files: open_files,
        };
        let mut first = None;
        for plan in plan_restore(
            RestoreSetting::None,
            &session,
            &launch,
            settings.workbench.restore_editors,
            &Path::exists,
        ) {
            let w = opened(cx, plan);
            first = first.or(w);
        }
        return first;
    }
    if files.is_empty() {
        let new = if plan.force_new_window {
            true
        } else if plan.force_reuse_window {
            false
        } else {
            window.open_without_arguments_in_new_window
        };
        if !new && let Some(target) = last_active(cx) {
            open_in(target, Vec::new(), cx);
            return Some(target);
        }
        return opened(cx, WindowPlan::default());
    }
    if !file_new && let Some(target) = window_holding(&files[0], cx).or_else(|| last_active(cx)) {
        open_in(target, open_files, cx);
        return Some(target);
    }
    opened(
        cx,
        WindowPlan {
            open_files,
            ..WindowPlan::default()
        },
    )
}

/// Brings `target` forward and opens `paths` in it (like its own command line).
fn open_in(target: WindowHandle<Workbench>, paths: Vec<PathBuf>, cx: &mut App) {
    let _ = target.update(cx, |wb, window, cx| {
        window.activate_window();
        if !paths.is_empty() {
            wb.open_paths_or_folder_with(paths, true, true, window, cx);
        }
    });
}

fn workbenches(cx: &App) -> impl Iterator<Item = WindowHandle<Workbench>> {
    cx.windows()
        .into_iter()
        .filter_map(|w| w.downcast::<Workbench>())
}

fn window_with_folder(folder: &Path, cx: &App) -> Option<WindowHandle<Workbench>> {
    workbenches(cx).find(|w| {
        w.read(cx)
            .is_ok_and(|wb| wb.folder.as_deref() == Some(folder))
    })
}

/// The window whose folder holds `file` (the bundle's `findWindowOnFile`).
pub(crate) fn window_holding(file: &Path, cx: &App) -> Option<WindowHandle<Workbench>> {
    let real = file
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .zip(file.file_name())
        .map(|(dir, name)| dir.join(name));
    workbenches(cx).find(|w| {
        w.read(cx).is_ok_and(|wb| {
            wb.folder.as_deref().is_some_and(|folder| {
                file.starts_with(folder) || real.as_deref().is_some_and(|r| r.starts_with(folder))
            })
        })
    })
}

/// The window in front (the bundle's `getLastActiveWindow`): the platform's order when it
/// gives one, else the focused window, else the newest; only a window that is still open.
pub(crate) fn last_active(cx: &App) -> Option<WindowHandle<Workbench>> {
    let open: Vec<AnyWindowHandle> = cx.windows();
    let workbench = |w: AnyWindowHandle| {
        open.contains(&w)
            .then(|| w.downcast::<Workbench>())
            .flatten()
    };
    cx.window_stack()
        .into_iter()
        .flatten()
        .find_map(workbench)
        .or_else(|| cx.active_window().and_then(workbench))
        .or_else(|| workbenches(cx).last())
}
