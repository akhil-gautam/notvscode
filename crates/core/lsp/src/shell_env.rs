//! The login shell's environment. An app started from the Dock gets launchd's short `PATH`,
//! so language servers installed by the user's profile (nvm, pyenv, Homebrew shims) would
//! not be found. As VS Code's `resolveShellEnv` does, the environment is read once, at
//! startup, from `$SHELL -ilc` between two markers (profiles print banners), with a 10 s
//! limit; if that fails the current environment is used.
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

/// Variable names and values, as the login shell has them.
pub type Env = Vec<(String, String)>;

/// Printed around the environment so a profile's own output is told apart from it.
pub const MARKER: &str = "NV_LOGIN_ENV_5d1c0b9e";

/// VS Code gives the shell ten seconds.
pub const TIMEOUT: Duration = Duration::from_secs(10);

static LOGIN_ENV: OnceLock<Option<Env>> = OnceLock::new();

/// Begin reading the login environment on another thread; called first thing at startup so
/// the shell runs while the app starts.
pub fn start_capture() {
    std::thread::spawn(|| {
        login_env();
    });
}

/// The login environment, waiting for the read if it is still running. `None`: the shell
/// did not answer; use the current environment.
pub fn login_env() -> Option<&'static Env> {
    LOGIN_ENV
        .get_or_init(|| {
            let shell = std::env::var_os("SHELL")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| "/bin/zsh".into());
            resolve(&shell, TIMEOUT)
        })
        .as_ref()
}

/// The login environment if it has been read by now, without waiting.
pub fn captured() -> Option<&'static Env> {
    LOGIN_ENV.get().and_then(Option::as_ref)
}

/// Run `shell -ilc` and read the environment it prints between the markers. `None` when the
/// shell cannot run, fails, prints no markers, or takes longer than `timeout`.
pub fn resolve(shell: &Path, timeout: Duration) -> Option<Env> {
    let script = format!("printf '%s' {MARKER}; /usr/bin/env -0; printf '%s' {MARKER}");
    let mut child = Command::new(shell)
        .arg("-ilc")
        .arg(script)
        .env("NV_RESOLVING_ENVIRONMENT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            // Too slow: the reader may be held open by the shell's children, so it is left.
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?;
    if !status.success() {
        return None;
    }
    parse(&out)
}

/// The NUL-separated `NAME=value` records between the first and the last marker.
fn parse(output: &[u8]) -> Option<Env> {
    let text = String::from_utf8_lossy(output);
    let start = text.find(MARKER)? + MARKER.len();
    let end = text.rfind(MARKER)?;
    let body = text.get(start..end)?;
    let env: Env = body
        .split('\0')
        .filter_map(|record| {
            let (name, value) = record.split_once('=')?;
            (!name.is_empty()).then(|| (name.to_string(), value.to_string()))
        })
        .collect();
    (!env.is_empty()).then_some(env)
}

/// The process for `command` in `root`, in `env` when there is a login environment and
/// otherwise in ours.
pub fn command_for(command: &crate::ServerCommand, root: &Path, env: Option<&Env>) -> Command {
    let mut cmd = Command::new(&command.program);
    cmd.args(&command.args);
    if let Some(env) = env {
        cmd.envs(env.iter().map(|(k, v)| (k, v)));
    }
    if root.is_dir() {
        cmd.current_dir(root);
    }
    cmd
}
