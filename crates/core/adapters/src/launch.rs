use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
};

/// A running agent CLI: its stdout, stdin and stderr, and the process when there is one (the
/// leader of its own process group, so killing it ends what it started).
pub struct Transport {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub child: Option<nv_process::GroupChild>,
}

/// Starts the agent CLI for one session (tests start a scripted stand-in instead).
pub trait Launch: Send + Sync + 'static {
    fn launch(&self, args: &[String], cwd: &Path) -> io::Result<Transport>;

    /// Start the CLI with extra process environment variables (used for MCP env values so
    /// secrets never appear in argv, pre-audit T18-04).
    fn launch_with_env(
        &self,
        args: &[String],
        _env: &[(String, String)],
        cwd: &Path,
    ) -> io::Result<Transport> {
        self.launch(args, cwd)
    }

    /// Environment variable keys configured on the agent itself (never overridden by MCP env).
    fn agent_env_keys(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The user's installed CLI, with the agent's configured arguments and environment, started
/// from the login shell's environment.
#[derive(Clone, Debug)]
pub struct ProcessLaunch {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub path_var: String,
}

impl Launch for ProcessLaunch {
    fn launch(&self, args: &[String], cwd: &Path) -> io::Result<Transport> {
        self.launch_with_env(args, &[], cwd)
    }

    fn agent_env_keys(&self) -> Vec<String> {
        self.env.keys().cloned().collect()
    }

    fn launch_with_env(
        &self,
        args: &[String],
        extra_env: &[(String, String)],
        cwd: &Path,
    ) -> io::Result<Transport> {
        let mut cmd = nv_shell_env::agent_fuse::agent_command(&self.binary);
        // The user's login environment (the sign-in variables of their rc files), then
        // non-reserved MCP env variables, then the agent's own `PATH` and variables on top so
        // MCP config can never override the agent's own environment.
        nv_shell_env::apply(&mut cmd);
        for (k, v) in extra_env {
            if !crate::mcp_args::is_codex_reserved_env_key(k) && !self.env.contains_key(k) {
                cmd.env(k, v);
            }
        }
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
        let mut child = nv_process::spawn(&mut cmd)?;
        let missing = || io::Error::other("child pipes missing");
        Ok(Transport {
            reader: Box::new(child.take_stdout().ok_or_else(missing)?),
            writer: Box::new(child.take_stdin().ok_or_else(missing)?),
            stderr: child
                .take_stderr()
                .map(|e| Box::new(e) as Box<dyn Read + Send>),
            child: Some(child),
        })
    }
}
