//! The login shell's environment. An app started from the Dock gets launchd's short `PATH`,
//! so language servers installed by the user's profile (nvm, pyenv, Homebrew shims) would
//! not be found. As VS Code's `resolveShellEnv` does, the environment is read once, at
//! startup, from `$SHELL -ilc` between two markers (profiles print banners), with a 10 s
//! limit; if that fails the current environment is used.
use std::{
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Variable names and values, as the login shell has them.
pub type Env = Vec<(String, String)>;

/// Printed around the environment so a profile's own output is told apart from it.
pub const MARKER: &str = "NV_LOGIN_ENV_5d1c0b9e";

/// VS Code gives the shell ten seconds.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// One read of the login environment: started on a thread of its own, waited for only by
/// whoever needs the result.
pub struct LoginEnv {
    shell: PathBuf,
    timeout: Duration,
    cell: OnceLock<Option<Env>>,
    started: AtomicBool,
}

impl std::fmt::Debug for LoginEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginEnv")
            .field("shell", &self.shell)
            .field("finished", &self.finished())
            .finish()
    }
}

impl PartialEq for LoginEnv {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Eq for LoginEnv {}

impl LoginEnv {
    pub fn new(shell: PathBuf, timeout: Duration) -> Arc<Self> {
        Arc::new(LoginEnv {
            shell,
            timeout,
            cell: OnceLock::new(),
            started: AtomicBool::new(false),
        })
    }

    /// Begin reading on another thread (once).
    pub fn start(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        std::thread::spawn(move || {
            this.wait();
        });
    }

    /// The environment, waiting for the read if it is still running (or running it here if
    /// nobody started it). `None`: the shell did not answer; use the current environment.
    pub fn wait(&self) -> Option<&Env> {
        self.cell
            .get_or_init(|| resolve(&self.shell, self.timeout))
            .as_ref()
    }

    /// Whether the read is over, whatever it found.
    pub fn finished(&self) -> bool {
        self.cell.get().is_some()
    }

    /// The environment if the read is over and found one, without waiting.
    pub fn captured(&self) -> Option<&Env> {
        self.cell.get().and_then(Option::as_ref)
    }
}

/// The app's one read, of `$SHELL`.
pub fn global() -> &'static Arc<LoginEnv> {
    static GLOBAL: OnceLock<Arc<LoginEnv>> = OnceLock::new();
    GLOBAL.get_or_init(|| {
        let shell = std::env::var_os("SHELL")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/bin/zsh".into());
        LoginEnv::new(shell, TIMEOUT)
    })
}

/// Begin reading the login environment on another thread; called first thing at startup so
/// the shell runs while the app starts.
pub fn start_capture() {
    global().start();
}

/// The login environment, waiting for the read if it is still running. Not for the main
/// thread.
pub fn login_env() -> Option<&'static Env> {
    global().wait()
}

/// The login environment if it has been read by now, without waiting.
pub fn captured() -> Option<&'static Env> {
    global().captured()
}

/// Run `shell -ilc` and read the environment it prints between the markers. `None` when the
/// shell cannot run, fails, prints no markers, or takes longer than `timeout`.
pub fn resolve(shell: &Path, timeout: Duration) -> Option<Env> {
    let script = format!("printf '%s' {MARKER}; /usr/bin/env -0; printf '%s' {MARKER}");
    let mut child = Command::new(shell)
        .arg("-ilc")
        .arg(script)
        .env("NV_RESOLVING_ENVIRONMENT", "1")
        // A group of its own: a terminal's job control cannot stop an interactive shell.
        .process_group(0)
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
            // The capture's own variable, and what only describes the shell that ran: the
            // working directory (servers get theirs), its nesting level and last command.
            let skipped = matches!(
                name,
                "NV_RESOLVING_ENVIRONMENT" | "PWD" | "OLDPWD" | "SHLVL" | "_"
            );
            (!name.is_empty() && !skipped).then(|| (name.to_string(), value.to_string()))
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
