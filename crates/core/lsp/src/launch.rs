//! How a language server is started: a command found on the search path, run by a
//! [`Launcher`] (a process, or in tests an in-process fake over pipes).
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
};

/// A resolved server command: the executable's path and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// The server's end of a connection.
pub enum Transport {
    /// A child process with stdin, stdout and stderr piped, the leader of its own process
    /// group: killing it kills what it started (`tsserver` behind
    /// `typescript-language-server`).
    Process(nv_process::GroupChild),
    /// Any byte streams (tests run a fake server over pipes).
    Streams {
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        stderr: Option<Box<dyn Read + Send>>,
    },
}

pub trait Launcher: Send + Sync {
    fn launch(&self, command: &ServerCommand, root: &Path) -> std::io::Result<Transport>;
}

/// Runs the command as a child process in the workspace folder, in a process group of its
/// own.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessLauncher;

impl Launcher for ProcessLauncher {
    fn launch(&self, command: &ServerCommand, root: &Path) -> std::io::Result<Transport> {
        // The login shell's environment when the app has read it (see [`crate::shell_env`]).
        let mut cmd = crate::shell_env::command_for(command, root, crate::shell_env::captured());
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        nv_process::spawn(&mut cmd).map(Transport::Process)
    }
}

impl<F> Launcher for F
where
    F: Fn(&ServerCommand, &Path) -> std::io::Result<Transport> + Send + Sync,
{
    fn launch(&self, command: &ServerCommand, root: &Path) -> std::io::Result<Transport> {
        self(command, root)
    }
}
