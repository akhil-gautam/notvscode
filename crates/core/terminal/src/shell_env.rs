//! The login shell's environment (VS Code `getResolvedShellEnv`). An app started from the
//! Dock inherits launchd's minimal environment (`PATH=/usr/bin:/bin:/usr/sbin:/sbin`), which
//! misses Homebrew's shells and everything the user's rc files set up. It is read once, off
//! the UI thread, by running the login shell (`-ilc`) with a timeout, and terminals start
//! from it (profile detection included).
use std::{
    collections::BTreeMap,
    io::Read,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

/// VS Code's `application.shellEnvironmentResolutionTimeout` default.
pub const SHELL_ENV_TIMEOUT: Duration = Duration::from_secs(10);

const MARK: &str = "__NOTVSCODE_SHELL_ENV__";

/// Variables that describe the probe itself, not the user's environment.
const DROPPED: [&str; 5] = ["PWD", "OLDPWD", "SHLVL", "_", "__CF_USER_TEXT_ENCODING"];

static RESOLVED: OnceLock<Option<BTreeMap<String, String>>> = OnceLock::new();

/// Start reading the login shell's environment on a background thread, unless this process
/// was started from a terminal and so already has it (VS Code skips it when launched from
/// its CLI).
pub fn resolve_in_background() {
    // SAFETY: `isatty` only inspects the descriptor.
    if unsafe { libc::isatty(0) } == 1 || RESOLVED.get().is_some() {
        return;
    }
    let Some(shell) = crate::launch::system_shell() else {
        return;
    };
    std::thread::spawn(move || {
        let env = resolve(Path::new(&shell), SHELL_ENV_TIMEOUT);
        if env.is_none() {
            tracing::warn!(%shell, "the login shell's environment could not be read");
        }
        let _ = RESOLVED.set(env);
    });
}

/// The login shell's environment, once [`resolve_in_background`] has read it.
pub fn resolved() -> Option<&'static BTreeMap<String, String>> {
    RESOLVED.get().and_then(Option::as_ref)
}

/// Run `shell -ilc` and read the environment its rc files leave, between markers so their
/// output is ignored; `None` when it fails or runs past `timeout` (it is then killed, with
/// everything it started).
pub fn resolve(shell: &Path, timeout: Duration) -> Option<BTreeMap<String, String>> {
    let mut cmd = Command::new(shell);
    cmd.arg("-ilc")
        .arg(format!("printf '{MARK}'; /usr/bin/env -0; printf '{MARK}'"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // Read up to the closing marker rather than to end of file: something the rc files
    // start in the background can keep the pipe open after the shell exits.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        while let Ok(n @ 1..) = stdout.read(&mut chunk) {
            buf.extend_from_slice(&chunk[..n]);
            if marks(&buf) >= 2 {
                break;
            }
        }
        let _ = tx.send(buf);
    });
    let Ok(out) = rx.recv_timeout(timeout) else {
        // SAFETY: `killpg` only sends a signal to the group `process_group(0)` made.
        unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
        let _ = child.wait();
        return None;
    };
    // Reap the shell without waiting on it here.
    std::thread::spawn(move || child.wait());
    let text = String::from_utf8_lossy(&out);
    let start = text.find(MARK)? + MARK.len();
    let len = text[start..].find(MARK)?;
    let env: BTreeMap<String, String> = text[start..start + len]
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(name, _)| !name.is_empty() && !DROPPED.contains(name))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    (!env.is_empty()).then_some(env)
}

/// How many markers `buf` holds.
fn marks(buf: &[u8]) -> usize {
    buf.windows(MARK.len())
        .filter(|w| *w == MARK.as_bytes())
        .count()
}
