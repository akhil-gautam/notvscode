//! The login shell's environment. An app started from the Dock gets launchd's short `PATH`,
//! so language servers installed by the user's profile (nvm, pyenv, Homebrew shims) would
//! not be found. As VS Code's `resolveShellEnv` does, the environment is read once, at
//! startup, from `$SHELL -i -l -c` between two markers (profiles print banners), with a 10 s
//! limit; if that fails the current environment is used.
//!
//! The read itself is `nv_shell_env`'s, shared with the terminals: one capture in the
//! background that never blocks startup, bounded by its deadline however the profile
//! behaves, whose process group is killed when it fails.
use nv_shell_env::Probe;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Variable names and values, as the login shell has them.
pub type Env = Vec<(String, String)>;

/// Printed around the environment so a profile's own output is told apart from it.
pub use nv_shell_env::MARK as MARKER;

/// VS Code gives the shell ten seconds.
pub use nv_shell_env::SHELL_ENV_TIMEOUT as TIMEOUT;

/// One read of the login environment: started on a thread of its own, waited for only by
/// whoever needs the result.
pub struct LoginEnv {
    shell: PathBuf,
    timeout: Duration,
    /// Where the read ends up: the app's one read ([`nv_shell_env::global`]) for the
    /// [`global`] one, a read of its own otherwise.
    probe: Arc<Probe>,
    shared: bool,
    started: AtomicBool,
    /// `probe`'s environment as pairs, made once it is read.
    pairs: OnceLock<Option<Env>>,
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
        Self::over(shell, timeout, Arc::new(Probe::default()), false)
    }

    fn over(shell: PathBuf, timeout: Duration, probe: Arc<Probe>, shared: bool) -> Arc<Self> {
        Arc::new(LoginEnv {
            shell,
            timeout,
            probe,
            shared,
            started: AtomicBool::new(false),
            pairs: OnceLock::new(),
        })
    }

    /// Begin reading on another thread (once).
    pub fn start(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.shared {
            // The terminals' read is this one: whoever starts first names the shell.
            nv_shell_env::start(|| Some(self.shell.to_string_lossy().into_owned()));
        } else {
            let (shell, timeout) = (self.shell.clone(), self.timeout);
            nv_shell_env::read_into(&self.probe, move || nv_shell_env::resolve(&shell, timeout));
        }
    }

    /// The environment, waiting for the read (it ends by its deadline at the latest),
    /// starting it first if nobody did. `None`: the shell did not answer; use the current
    /// environment.
    pub fn wait(self: &Arc<Self>) -> Option<&Env> {
        self.start();
        self.probe.wait();
        self.captured()
    }

    /// Whether the read is over, whatever it found.
    pub fn finished(&self) -> bool {
        !self.probe.pending()
    }

    /// The environment if the read is over and found one, without waiting.
    pub fn captured(&self) -> Option<&Env> {
        if !self.finished() {
            return None;
        }
        self.pairs
            .get_or_init(|| self.probe.env().map(pairs))
            .as_ref()
    }
}

fn pairs(env: &BTreeMap<String, String>) -> Env {
    env.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The app's one read, of `$SHELL` (else the user's login shell), shared with the terminals.
pub fn global() -> &'static Arc<LoginEnv> {
    static GLOBAL: OnceLock<Arc<LoginEnv>> = OnceLock::new();
    GLOBAL.get_or_init(|| {
        let shell = nv_shell_env::system_shell()
            .map(PathBuf::from)
            .unwrap_or_else(|| "/bin/zsh".into());
        LoginEnv::over(shell, TIMEOUT, nv_shell_env::global().clone(), true)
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

/// Run `shell` as a login shell and read the environment it prints between the markers.
/// `None` when the shell cannot run, fails, prints no environment, or takes longer than
/// `timeout` (then it is killed with everything it started).
pub fn resolve(shell: &Path, timeout: Duration) -> Option<Env> {
    nv_shell_env::resolve(shell, timeout)
        .ok()
        .filter(|env| !env.is_empty())
        .map(|env| pairs(&env))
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
