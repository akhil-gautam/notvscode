use nv_shell_env::search::{find_in, is_executable};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

/// The `PATH` of the user's login shell. An app launched from the Dock inherits launchd's
/// minimal `PATH`, which misses where npm, Homebrew and the agents' installers put binaries;
/// the shell's rc files know. It is the one capture of the login shell's environment
/// (`nv_shell_env`: rc-file noise ignored, `timeout` the deadline, the shell's process group
/// killed past it), not a read of its own.
pub fn login_shell_path(shell: &Path, timeout: Duration) -> Option<String> {
    let mut env = nv_shell_env::resolve(shell, timeout).ok()?;
    env.remove("PATH").filter(|path| !path.is_empty())
}

/// The app's capture of the login shell's environment has started and not ended.
pub fn login_capture_pending() -> bool {
    nv_shell_env::global().pending()
}

/// Wait for the app's capture to end (it ends by its own deadline at the latest).
pub fn wait_for_login_capture() {
    nv_shell_env::global().wait();
}

/// The directories searched for agent binaries, in order, without duplicates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchPath {
    pub dirs: Vec<PathBuf>,
}

impl SearchPath {
    /// `PATH`-style lists, earlier ones first, then `extra`.
    pub fn new<'a>(
        paths: impl IntoIterator<Item = &'a OsStr>,
        extra: impl IntoIterator<Item = PathBuf>,
    ) -> SearchPath {
        SearchPath {
            dirs: nv_shell_env::search::search_dirs(paths, extra),
        }
    }

    /// The login shell's `PATH`, this process's `PATH`, then [`fallback_dirs`]. The login
    /// shell's is the app's one capture (`nv_shell_env`, usually read already at startup);
    /// this waits for it up to `timeout`, so call it off the UI thread. A capture that is not
    /// there by then, failed, or was skipped (started from a terminal) leaves the process's.
    pub fn detect(timeout: Duration) -> SearchPath {
        SearchPath::detect_with(timeout, None)
    }

    /// [`SearchPath::detect`] with `fallback` as the directories searched last (`None`: the
    /// usual ones, [`fallback_dirs`]). Tests give their own.
    pub fn detect_with(timeout: Duration, fallback: Option<Vec<PathBuf>>) -> SearchPath {
        let login = nv_shell_env::start(nv_shell_env::system_shell)
            .and_then(|probe| {
                probe
                    .wait_timeout(timeout)
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|env| env.get("PATH").cloned())
            })
            .filter(|path| !path.is_empty());
        SearchPath::with_login(login, fallback)
    }

    /// [`SearchPath::detect`] with a read of `shell`'s own, for tests and for callers that
    /// are not the app (the app's capture is `$SHELL`'s).
    pub fn detect_from(shell: &Path, timeout: Duration) -> SearchPath {
        SearchPath::with_login(login_shell_path(shell, timeout), None)
    }

    fn with_login(login: Option<String>, fallback: Option<Vec<PathBuf>>) -> SearchPath {
        let process = std::env::var_os("PATH");
        let home = std::env::var_os("HOME").map(PathBuf::from);
        SearchPath::new(
            login
                .as_deref()
                .map(OsStr::new)
                .into_iter()
                .chain(process.as_deref()),
            fallback.unwrap_or_else(|| {
                home.as_deref()
                    .map(nv_shell_env::search::fallback_dirs)
                    .unwrap_or_default()
            }),
        )
    }

    /// The search path as a `PATH` value, for the agents' own children (`node` for an npm
    /// agent's `#!/usr/bin/env node`).
    pub fn to_var(&self) -> String {
        std::env::join_paths(&self.dirs)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The executable `command` names: itself if it contains a `/`, else the first match in
    /// the search path.
    pub fn resolve(&self, command: &str) -> Option<PathBuf> {
        if command.is_empty() {
            return None;
        }
        if command.contains('/') {
            let p = PathBuf::from(command);
            return is_executable(&p).then_some(p);
        }
        find_in(self.dirs.iter().cloned(), Path::new(command), is_executable)
    }
}
