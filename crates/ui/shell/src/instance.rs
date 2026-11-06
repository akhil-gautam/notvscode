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
    ffi::OsString,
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

/// Opens what a later launch asked for, as `code <args>` does with a running instance:
/// - no paths: the last active window comes forward (a new one with
///   `window.openWithoutArgumentsInNewWindow: on`, or when none is open);
/// - a folder a window has open: that window comes forward and opens the files;
/// - another folder: a new window (`window.openFoldersInNewWindow`, which a launch from the
///   command line takes as "on" unless it is "off"; then the last active window opens it);
/// - files only: the window whose folder holds the first, else the last active window (a new
///   one with `window.openFilesInNewWindow: on`).
pub fn open_request(request: &Request, open_window: &dyn Fn(&mut App, WindowPlan), cx: &mut App) {
    // `--disable-workspace-trust` is for the process it starts; the running instance keeps
    // its own trust.
    let args: Vec<OsString> = request
        .args
        .iter()
        .filter(|a| *a != "--disable-workspace-trust")
        .cloned()
        .collect();
    let launch = Launch::classify(&args, &request.cwd, &|p| p.is_dir());
    // `app.focus({steal: true})`.
    cx.activate(true);
    let settings = crate::settings::app_settings(cx);
    let window = &settings.window;
    // The one routing rule (`shouldOpenNewWindow`), shared with the Dock, drops and the menus.
    let (folder_new, file_new) = crate::open_paths::should_open_new_window(
        crate::open_paths::OpenOrigin::CommandLine,
        window.open_files_in_new_window,
        window.open_folders_in_new_window,
        cfg!(target_os = "macos"),
    );
    if let Some(folder) = launch.folders.first() {
        if let Some(target) = window_with_folder(folder, cx) {
            open_in(target, launch.files, cx);
            return;
        }
        if !folder_new && let Some(target) = last_active(cx) {
            let mut paths = vec![folder.clone()];
            paths.extend(launch.files);
            open_in(target, paths, cx);
            return;
        }
        // The folder as a launch opens it: with its editors when it was open before.
        let session = crate::folder::storage(cx)
            .map(|s| s.session.clone())
            .unwrap_or_default();
        let launch = Launch {
            folders: vec![folder.clone()],
            files: launch.files,
        };
        for plan in plan_restore(
            RestoreSetting::None,
            &session,
            &launch,
            settings.workbench.restore_editors,
            &Path::exists,
        ) {
            open_window(cx, plan);
        }
        return;
    }
    if launch.files.is_empty() {
        if !window.open_without_arguments_in_new_window
            && let Some(target) = last_active(cx)
        {
            open_in(target, Vec::new(), cx);
            return;
        }
        open_window(cx, WindowPlan::default());
        return;
    }
    if !file_new
        && let Some(target) = window_holding(&launch.files[0], cx).or_else(|| last_active(cx))
    {
        open_in(target, launch.files, cx);
        return;
    }
    open_window(
        cx,
        WindowPlan {
            open_files: launch.files,
            ..WindowPlan::default()
        },
    );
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
