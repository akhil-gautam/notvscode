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
            restore: RestoreSetting::parse(settings.window.restore_windows.as_str())
                .unwrap_or(RestoreSetting::All),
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

/// The windows to open: one plan each.
pub fn windows_to_open(args: &[OsString], storage: &Storage, env: &Env) -> Vec<WindowPlan> {
    let launch = classify(args, env);
    if !session_enabled(env) {
        return plan_restore(
            RestoreSetting::None,
            &SessionState::default(),
            &launch,
            false,
            &env.exists,
        );
    }
    plan_restore(
        env.restore,
        &storage.session,
        &launch,
        env.restore_editors,
        &env.exists,
    )
}
