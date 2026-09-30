use crate::process::output_with_timeout;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const MARK: &str = "__NOTVSCODE_PATH__";

/// The `PATH` of the user's login shell. An app launched from the Dock inherits launchd's
/// minimal `PATH`, which misses where npm, Homebrew and the agents' installers put binaries;
/// the shell's rc files know. Output around the markers (rc-file noise) is ignored.
pub fn login_shell_path(shell: &Path, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(shell);
    cmd.arg("-ilc")
        .arg(format!("printf '{MARK}%s{MARK}' \"$PATH\""));
    let out = output_with_timeout(cmd, timeout)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let start = text.find(MARK)? + MARK.len();
    let len = text[start..].find(MARK)?;
    let path = &text[start..start + len];
    (!path.is_empty()).then(|| path.to_string())
}

/// Where agent installers put binaries when the shell's `PATH` does not say.
pub fn fallback_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [
        ".local/bin",
        ".claude/local",
        ".opencode/bin",
        ".bun/bin",
        ".npm-global/bin",
        ".cargo/bin",
        ".volta/bin",
    ]
    .iter()
    .map(|d| home.join(d))
    .collect();
    dirs.extend(
        ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
            .iter()
            .map(PathBuf::from),
    );
    dirs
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
        let mut dirs = Vec::new();
        for dir in paths
            .into_iter()
            .flat_map(std::env::split_paths)
            .chain(extra)
        {
            if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        SearchPath { dirs }
    }

    /// The login shell's `PATH`, this process's `PATH`, then [`fallback_dirs`]. Runs the
    /// login shell (up to `timeout`): call it once, off the UI thread.
    pub fn detect(timeout: Duration) -> SearchPath {
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
        let login = login_shell_path(Path::new(&shell), timeout);
        let process = std::env::var_os("PATH");
        let home = std::env::var_os("HOME").map(PathBuf::from);
        SearchPath::new(
            login
                .as_deref()
                .map(OsStr::new)
                .into_iter()
                .chain(process.as_deref()),
            home.as_deref().map(fallback_dirs).unwrap_or_default(),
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
        self.dirs
            .iter()
            .map(|d| d.join(command))
            .find(|p| is_executable(p))
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}
