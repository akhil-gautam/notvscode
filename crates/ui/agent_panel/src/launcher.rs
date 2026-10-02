//! Starting an agent for the panel. The app launches the user's installed CLI
//! ([`ProcessLauncher`]); tests launch the scripted fake agent in process.
use nv_agent_host::{AgentSession, Input};
use nv_agents::{Detected, Registry, SearchPath, agents_config_path};
use nv_threads::{Thread, ThreadStore};
use std::{io, path::PathBuf, time::Duration};

/// The agents the panel offers, and the `PATH` their processes get.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Agents {
    pub list: Vec<Detected>,
    pub path_var: String,
    /// `agents.json` problems, shown once as a notice.
    pub warnings: Vec<String>,
}

impl Agents {
    /// The installed ones, in registry order.
    pub fn installed(&self) -> impl Iterator<Item = &Detected> {
        self.list.iter().filter(|d| d.installed())
    }

    pub fn get(&self, id: &str) -> Option<&Detected> {
        self.list.iter().find(|d| d.spec.id == id)
    }

    /// Find the user's agents: the login shell's `PATH`, `agents.json`, each CLI's
    /// `--version`. Blocks for up to a few seconds: run it off the UI thread.
    pub fn detect() -> Agents {
        let search = SearchPath::detect(Duration::from_secs(3));
        let (registry, warnings) = Registry::load(agents_config_path().as_deref());
        Agents {
            list: registry.detect(&search, Duration::from_secs(3)),
            path_var: search.to_var(),
            warnings,
        }
    }
}

impl Agents {
    /// The login shell's capture was still running when [`Agents::detect`] stopped waiting for
    /// it, so the `PATH` it used lacks what the shell's rc files add: look again once it
    /// ends ([`Agents::detect_after_capture`]).
    pub fn capture_pending() -> bool {
        nv_agents::login_capture_pending()
    }

    /// [`Agents::detect`] once the login shell's capture has ended (it ends by its own
    /// deadline at the latest). Blocks: run it off the UI thread.
    pub fn detect_after_capture() -> Agents {
        nv_agents::wait_for_login_capture();
        Agents::detect()
    }
}

pub trait Launcher {
    /// Start `agent` in `cwd` on `thread` (a new thread, or one from history to continue).
    fn start(
        &self,
        agent: &Detected,
        path_var: &str,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> io::Result<(AgentSession, async_channel::Receiver<Input>)>;
}

/// Runs the agent's own binary, unmodified.
pub struct ProcessLauncher;

impl Launcher for ProcessLauncher {
    fn start(
        &self,
        agent: &Detected,
        path_var: &str,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> io::Result<(AgentSession, async_channel::Receiver<Input>)> {
        let binary = agent.binary.as_deref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is not installed.", agent.spec.name),
            )
        })?;
        AgentSession::spawn(&agent.spec, binary, path_var, cwd, thread, store)
    }
}
