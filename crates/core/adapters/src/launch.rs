use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

/// A running agent CLI: its stdout, stdin and stderr, and the process when there is one.
pub struct Transport {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub child: Option<Child>,
}

/// Starts the agent CLI for one session (tests start a scripted stand-in instead).
pub trait Launch: Send + Sync + 'static {
    fn launch(&self, args: &[String], cwd: &Path) -> io::Result<Transport>;
}

/// The user's installed CLI, with the agent's configured arguments and environment.
#[derive(Clone, Debug)]
pub struct ProcessLaunch {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub path_var: String,
}

impl Launch for ProcessLaunch {
    fn launch(&self, args: &[String], cwd: &Path) -> io::Result<Transport> {
        let mut cmd = Command::new(&self.binary);
        cmd.args(&self.args)
            .args(args)
            .current_dir(cwd)
            .env("PATH", &self.path_var)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn()?;
        let missing = || io::Error::other("child pipes missing");
        Ok(Transport {
            reader: Box::new(child.stdout.take().ok_or_else(missing)?),
            writer: Box::new(child.stdin.take().ok_or_else(missing)?),
            stderr: child
                .stderr
                .take()
                .map(|e| Box::new(e) as Box<dyn Read + Send>),
            child: Some(child),
        })
    }
}
