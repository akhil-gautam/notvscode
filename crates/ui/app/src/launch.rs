//! Which windows open at launch (`window.restoreWindows`), split out of `main` so it can be
//! tested without an app.
use nv_workspace::{
    Storage,
    session::{Launch, RestoreSetting, SessionState, WindowPlan, plan_restore},
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// What the launch reads from its surroundings.
pub struct Env {
    /// `window.restoreWindows`.
    pub restore: RestoreSetting,
    /// `workbench.editor.restoreEditors`.
    pub restore_editors: bool,
    /// `NOTVSCODE_WINDOW_BOUNDS`: a pinned window (the parity capture), which restores nothing
    /// and writes no session.
    pub bounds: Option<String>,
    /// Whether a path is there (a saved folder or file that is gone is dropped).
    pub exists: fn(&Path) -> bool,
    /// Whether a command line path is a folder.
    pub is_dir: fn(&Path) -> bool,
}

impl Env {
    pub fn from_process(settings: &nv_settings::Settings) -> Env {
        Env {
            restore: settings.window.restore_windows.into(),
            restore_editors: settings.workbench.restore_editors,
            bounds: std::env::var(nv_shell::window::BOUNDS_ENV).ok(),
            exists: Path::exists,
            is_dir: Path::is_dir,
        }
    }
}

/// Whether this launch reads and writes the session.
pub fn session_enabled(env: &Env) -> bool {
    env.bounds.is_none()
}

/// A directory on the command line is a folder, anything else a file (a missing one is a new
/// file, which the first save creates).
fn classify(args: &[OsString], env: &Env) -> Launch {
    let mut launch = Launch::default();
    for arg in args {
        let path = PathBuf::from(arg);
        if (env.is_dir)(&path) {
            launch
                .folders
                .push(path.canonicalize().unwrap_or_else(|_| absolute(path)));
        } else {
            launch.files.push(absolute(path));
        }
    }
    launch
}

fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// The windows to open: one plan each, and one window per folder.
pub fn windows_to_open(args: &[OsString], storage: &Storage, env: &Env) -> Vec<WindowPlan> {
    let launch = classify(args, env);
    if !session_enabled(env) {
        return one_window_per_folder(plan_restore(
            RestoreSetting::None,
            &SessionState::default(),
            &launch,
            false,
            &env.exists,
        ));
    }
    one_window_per_folder(plan_restore(
        env.restore,
        &storage.session,
        &launch,
        env.restore_editors,
        &env.exists,
    ))
}

/// A folder opens in one window: a plan for a folder an earlier plan already opens is
/// dropped (its files open in that window). VS Code finds the window that has the workspace
/// open and focuses it instead of opening another (MAIN 910900 `doOpenFolderOrWorkspace`,
/// which skips a folder `openedWorkspace` already shows, and `doOpenFilesInExistingWindow`,
/// which `focusMainOrChildWindow`s it). Two windows on a folder would share its backup
/// folder and its session, and one's shutdown would not know of the other's unsaved text.
pub fn one_window_per_folder(plans: Vec<WindowPlan>) -> Vec<WindowPlan> {
    // By the real path: a link or `/tmp` for `/private/tmp` names the same folder.
    let folder_of = |p: &WindowPlan| {
        p.open_folder
            .clone()
            .or_else(|| p.session.as_ref().and_then(|s| s.folder.clone()))
            .map(|f| f.canonicalize().unwrap_or(f))
    };
    let mut kept: Vec<WindowPlan> = Vec::new();
    for plan in plans {
        let folder = folder_of(&plan);
        match folder
            .as_ref()
            .and_then(|f| kept.iter_mut().find(|k| folder_of(k).as_ref() == Some(f)))
        {
            Some(first) => {
                for file in plan.open_files {
                    if !first.open_files.contains(&file) {
                        first.open_files.push(file);
                    }
                }
            }
            None => kept.push(plan),
        }
    }
    kept
}

/// The windows without a folder that left backups open again (VS Code's
/// `getEmptyWindowBackups`, added at every launch): one plan each, with the window's id so the
/// backups find it. The blank window of a launch with nothing to restore gives way to them,
/// and a window the plans already bring back is not opened twice.
pub fn with_empty_window_backups(
    mut plans: Vec<WindowPlan>,
    backed: Vec<String>,
) -> Vec<WindowPlan> {
    if backed.is_empty() {
        return plans;
    }
    plans.retain(|p| p.session.is_some() || p.open_folder.is_some() || !p.open_files.is_empty());
    for id in backed {
        let listed = plans
            .iter()
            .any(|p| p.session.as_ref().is_some_and(|s| s.backup_id == id));
        if !listed {
            plans.push(WindowPlan {
                session: Some(nv_workspace::session::WindowSession {
                    backup_id: id,
                    ..Default::default()
                }),
                ..WindowPlan::default()
            });
        }
    }
    plans
}
