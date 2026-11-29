//! "Shell Command: Install 'notvscode' command in PATH" and its uninstall (plan 7E Task 8,
//! as pre-audit T8-01..T8-06 amend it): VS Code's main side (`nativeHostMainService`
//! `installShellCommand` / `installShellCommandWithPrivileges` / `uninstallShellCommand` /
//! `getShellCommandLink`; 1.143.0 `mainImpl.js` ~651145, 1.141.0 MAIN 640759–641936).
//!
//! The link is `<link_dir>/<applicationName>` (`/usr/local/bin` in production), its target
//! the bundle's launcher, `<app>/Contents/Resources/bin/notvscode` (Task 7). Every function
//! takes its directories, so tests run in a temp dir and never touch `/usr/local/bin`.
//!
//! Deviations (declared):
//! - VS Code always escalates when the link is not already ours; this tries without
//!   privileges first and escalates only on `PermissionDenied` ([`Step::NeedsPrivileges`]).
//! - A regular file at the link is never replaced (VS Code's `ln -sf` would), and uninstall
//!   removes only a symlink to our launcher (VS Code unlinks whatever is there, T8-05).
//! - The paths in the privileged script are shell-quoted, so a `'` in a path cannot end the
//!   quote (VS Code pastes them between `'…'` as they are).
use std::{
    fmt, io,
    path::{Path, PathBuf},
};

/// The link and the launcher it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallPaths {
    pub link: PathBuf,
    pub target: PathBuf,
}

/// The failures, with VS Code's texts (nls 1.143.0: `sourceMissing` 4184, `cantCreateBinFolder`
/// 4178, `cantUninstall` 4179).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The launcher is not where the link would point.
    SourceMissing(PathBuf),
    /// The link could not be made (the privileged script failed, or a file is in the way).
    CannotInstall(PathBuf),
    /// The link could not be removed (the privileged script failed, or it is not ours).
    CannotUninstall(PathBuf),
    /// Any other error, with the OS's message (VS Code rethrows it raw).
    Io(String),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::SourceMissing(p) => {
                write!(f, "Unable to find shell script in '{}'", p.display())
            }
            InstallError::CannotInstall(p) => {
                write!(f, "Unable to install the shell command '{}'.", p.display())
            }
            InstallError::CannotUninstall(p) => {
                write!(
                    f,
                    "Unable to uninstall the shell command '{}'.",
                    p.display()
                )
            }
            InstallError::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for InstallError {}

/// What the attempt without privileges did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    /// The link already resolves to the launcher: nothing to do, and the success message
    /// still shows (T8-03).
    AlreadyInstalled,
    /// Permission denied: ask, then run the privileged script.
    NeedsPrivileges,
}

/// Runs a shell script with administrator privileges. Production: [`Osascript`]; tests: a
/// recorder.
pub trait Elevate: Send + Sync {
    fn run(&self, shell_script: &str) -> io::Result<()>;
}

/// `osascript -e 'do shell script "…" with administrator privileges'`, without a shell in
/// between. macOS asks for the password.
pub struct Osascript;

impl Elevate for Osascript {
    fn run(&self, shell_script: &str) -> io::Result<()> {
        let status = std::process::Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(applescript(shell_script))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("osascript: {status}")))
        }
    }
}

/// The app a binary runs from: the first ancestor named `*.app`, or outside a bundle (a
/// `cargo run`) the binary's directory, where [`paths`] then finds no launcher.
pub fn app_root(exe: &Path) -> PathBuf {
    exe.ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"))
        .or_else(|| exe.parent())
        .unwrap_or(exe)
        .to_path_buf()
}

/// The launcher a bundle at `app_root` holds.
pub fn launcher(app_root: &Path) -> PathBuf {
    app_root.join("Contents/Resources/bin/notvscode")
}

/// `getShellCommandLink`: the link `<link_dir>/<application_name>` and the bundle's launcher,
/// which must exist.
pub fn paths(
    app_root: &Path,
    link_dir: &Path,
    application_name: &str,
) -> Result<InstallPaths, InstallError> {
    let target = launcher(app_root);
    if !target.exists() {
        return Err(InstallError::SourceMissing(target));
    }
    Ok(InstallPaths {
        link: link_dir.join(application_name),
        target,
    })
}

/// The link resolves to the launcher: `stat(link).symbolicLink && !dangling && realpath(link)
/// === target`, with both sides canonicalized (the app folder can itself be a symlink, T8-03).
fn resolves_to_target(p: &InstallPaths) -> bool {
    match (p.link.canonicalize(), p.target.canonicalize()) {
        (Ok(link), Ok(target)) => link == target,
        _ => false,
    }
}

fn is_symlink(path: &Path) -> io::Result<bool> {
    std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink())
}

fn denied(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied
}

fn io_error(e: io::Error) -> InstallError {
    InstallError::Io(e.to_string())
}

/// Without privileges: the link made or replaced (a stale or dangling link), or
/// [`Step::NeedsPrivileges`] when the directory is not writable.
pub fn install(p: &InstallPaths) -> Result<Step, InstallError> {
    match is_symlink(&p.link) {
        Ok(true) if resolves_to_target(p) => return Ok(Step::AlreadyInstalled),
        Ok(true) => {}
        // A regular file or a directory: never replaced (a deviation).
        Ok(false) => return Err(InstallError::CannotInstall(p.link.clone())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) if denied(&e) => return Ok(Step::NeedsPrivileges),
        Err(e) => return Err(io_error(e)),
    }
    let dir = p.link.parent().unwrap_or(Path::new("/"));
    if let Err(e) = std::fs::create_dir_all(dir) {
        return if denied(&e) {
            Ok(Step::NeedsPrivileges)
        } else {
            Err(io_error(e))
        };
    }
    // A new link beside the old one, renamed over it: the old link is replaced atomically.
    let name = p.link.file_name().unwrap_or_default().to_string_lossy();
    let temp = dir.join(format!(".{name}.{}.new", std::process::id()));
    let _ = std::fs::remove_file(&temp);
    if let Err(e) = std::os::unix::fs::symlink(&p.target, &temp) {
        return if denied(&e) {
            Ok(Step::NeedsPrivileges)
        } else {
            Err(io_error(e))
        };
    }
    if let Err(e) = std::fs::rename(&temp, &p.link) {
        let _ = std::fs::remove_file(&temp);
        return if denied(&e) {
            Ok(Step::NeedsPrivileges)
        } else {
            Err(io_error(e))
        };
    }
    Ok(Step::Done)
}

/// `installShellCommandWithPrivileges` after the user said OK.
pub fn install_elevated(p: &InstallPaths, e: &dyn Elevate) -> Result<(), InstallError> {
    e.run(&install_shell(p))
        .map_err(|_| InstallError::CannotInstall(p.link.clone()))
}

/// `uninstallShellCommand` without privileges: a missing link is done (`ENOENT`); a link
/// that is not ours is refused (a deviation, T8-05); `EACCES` asks.
pub fn uninstall(p: &InstallPaths) -> Result<Step, InstallError> {
    match is_symlink(&p.link) {
        Ok(true) => {}
        Ok(false) => return Err(InstallError::CannotUninstall(p.link.clone())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Step::Done),
        Err(e) if denied(&e) => return Ok(Step::NeedsPrivileges),
        Err(e) => return Err(io_error(e)),
    }
    let ours = resolves_to_target(p) || std::fs::read_link(&p.link).is_ok_and(|to| to == p.target);
    if !ours {
        return Err(InstallError::CannotUninstall(p.link.clone()));
    }
    match std::fs::remove_file(&p.link) {
        Ok(()) => Ok(Step::Done),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Step::Done),
        Err(e) if denied(&e) => Ok(Step::NeedsPrivileges),
        Err(e) => Err(io_error(e)),
    }
}

/// The privileged uninstall after the user said OK.
pub fn uninstall_elevated(p: &InstallPaths, e: &dyn Elevate) -> Result<(), InstallError> {
    e.run(&uninstall_shell(p))
        .map_err(|_| InstallError::CannotUninstall(p.link.clone()))
}

/// `'<path>'`, with a `'` inside written `'\''`.
pub fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// `mkdir -p '<link_dir>' && ln -sf '<target>' '<link>'` (VS Code: `mkdir -p /usr/local/bin`,
/// the same in production; T8-04).
pub fn install_shell(p: &InstallPaths) -> String {
    let dir = p.link.parent().unwrap_or(Path::new("/"));
    format!(
        "mkdir -p {} && ln -sf {} {}",
        shell_quote(dir),
        shell_quote(&p.target),
        shell_quote(&p.link)
    )
}

/// `rm '<link>'`.
pub fn uninstall_shell(p: &InstallPaths) -> String {
    format!("rm {}", shell_quote(&p.link))
}

/// The AppleScript that runs `shell` as root: `do shell script "<shell>" with administrator
/// privileges`, with `\` and `"` escaped for the AppleScript string.
pub fn applescript(shell: &str) -> String {
    let escaped = shell.replace('\\', r"\\").replace('"', "\\\"");
    format!("do shell script \"{escaped}\" with administrator privileges")
}

/// VS Code's command line for it: `osascript -e "do shell script \"<shell>\" with administrator
/// privileges"` (what [`Osascript`] runs, written as a shell would see it).
pub fn osascript_script(shell: &str) -> String {
    let script = applescript(shell).replace('\\', r"\\").replace('"', "\\\"");
    format!("osascript -e \"{script}\"")
}
