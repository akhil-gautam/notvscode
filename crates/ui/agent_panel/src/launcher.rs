//! Starting an agent for the panel. The app launches the user's installed CLI
//! ([`ProcessLauncher`]); tests launch the scripted fake agent in process.
use nv_agent_host::{AgentSession, Input};
use nv_agents::{Detected, Registry, SearchPath, agents_config_path};
use nv_threads::{Thread, ThreadStore};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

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

    /// Find the user's agents: the login shell's `PATH`, `agents.json`, then the files on
    /// the `PATH`; no agent is started. Blocks for up to a few seconds: run it off the UI thread.
    pub fn detect() -> Agents {
        Agents::detect_with(&Detection::default())
    }

    /// [`Agents::detect`] as `detection` says.
    pub fn detect_with(detection: &Detection) -> Agents {
        let search = SearchPath::detect_with(Duration::from_secs(3), detection.fallback.clone());
        let config = match &detection.config {
            Some(path) => Some(path.clone()),
            None => agents_config_path(),
        };
        let (registry, warnings) = Registry::load(config.as_deref());
        let path_var = search.to_var();
        let list = match &detection.probe {
            Some(probe) => {
                let probe = probe.clone();
                registry.detect_with(&search, move |binary| probe(binary))
            }
            // Nothing shows a version, and `--version` starts each agent's whole program
            // (hundreds of MB) every time the window comes back: only look for the files.
            None => registry.detect_with(&search, |_| None),
        };
        Agents {
            list,
            path_var,
            warnings,
        }
    }

    /// The login shell's capture was still running when [`Agents::detect`] stopped waiting for
    /// it, so the `PATH` it used lacks what the shell's rc files add: look again once it
    /// ends ([`Agents::detect_after_capture`]).
    pub fn capture_pending() -> bool {
        nv_agents::login_capture_pending()
    }

    /// [`Agents::detect_with`] once the login shell's capture has ended (it ends by its own
    /// deadline at the latest). Blocks: run it off the UI thread.
    pub fn detect_after_capture(detection: &Detection) -> Agents {
        nv_agents::wait_for_login_capture();
        Agents::detect_with(detection)
    }
}

/// Gives the version of a binary found.
pub type VersionProbe = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// Where and how agents are looked for. The default is the app's: the user's `agents.json`,
/// the usual directories after the `PATH`s, no version asked. Tests give their
/// own, so that detection never reaches a CLI installed on the machine.
#[derive(Clone)]
pub struct Detection {
    /// The directories searched after the login shell's and the process's `PATH` (`None`: the
    /// usual ones, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin` ...).
    pub fallback: Option<Vec<PathBuf>>,
    /// The `agents.json` to read (`None`: the user's).
    pub config: Option<PathBuf>,
    /// Asked for each binary's version (`None`: no version is asked).
    pub probe: Option<VersionProbe>,
    /// The least time between two looks the window's activation asks for.
    pub refresh_every: Duration,
}

impl Default for Detection {
    fn default() -> Self {
        Detection {
            fallback: None,
            config: None,
            probe: None,
            refresh_every: Duration::from_secs(30),
        }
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
