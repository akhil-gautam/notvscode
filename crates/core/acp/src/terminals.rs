//! ACP `terminal/*`: commands an agent asks the client to run. Each runs as a plain child
//! process (no PTY) with stdout and stderr merged into one buffer, like a terminal shows them.
//! A command leads its own process group: killing or releasing it, or its exit, ends what it
//! started too.
use crate::{
    AgentRequest, Reply,
    schema::v1::{
        CreateTerminalRequest, CreateTerminalResponse, KillTerminalResponse,
        ReleaseTerminalResponse, TerminalExitStatus, TerminalId, TerminalOutputResponse,
        WaitForTerminalExitResponse,
    },
};
use nv_agents::terminal_fuse::Verdict;
use nv_jsonrpc::RpcError;
use std::{
    collections::HashMap,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// Output kept when the agent sets no `outputByteLimit`.
pub const DEFAULT_OUTPUT_LIMIT: usize = 1024 * 1024;
/// Host ceiling for an agent's `outputByteLimit`, regardless of what the agent asks (4 MiB).
pub const MAX_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
/// Most unreleased terminals one session may keep at once.
pub const MAX_LIVE_TERMINALS: usize = 16;

/// Discarded front bytes accumulate before the backing `Vec` is compacted: cursor advances
/// are O(1) and a `memmove` runs only after at least a full window of progress.
const TRIM_BATCH_BYTES: usize = 64 * 1024;

fn retention_limit(requested: Option<u64>) -> usize {
    requested
        .map(|l| l.min(MAX_OUTPUT_LIMIT as u64) as usize)
        .unwrap_or(DEFAULT_OUTPUT_LIMIT)
        .min(MAX_OUTPUT_LIMIT)
}

/// What a tool call card shows for an embedded terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub command: String,
    pub output: String,
    pub truncated: bool,
    pub exit: Option<TerminalExitStatus>,
}

struct Output {
    bytes: Vec<u8>,
    start: usize,
    limit: usize,
    truncated: bool,
}

impl Output {
    fn push(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
        if self.bytes.len() - self.start > self.limit {
            let mut cut = self.bytes.len() - self.limit;
            // Truncate from the beginning at a character boundary (ACP `outputByteLimit`).
            while cut < self.bytes.len() && (self.bytes[cut] & 0xC0) == 0x80 {
                cut += 1;
            }
            // Advance the start cursor (O(1), no per-chunk memmove) and compact only in
            // batches once at least a full window's worth of bytes has been discarded.
            self.start = cut;
            self.truncated = true;
            if self.start >= TRIM_BATCH_BYTES.max(self.limit) {
                self.bytes.drain(..self.start);
                self.start = 0;
            }
        }
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes[self.start..]).into_owned()
    }
}

struct Proc {
    command: String,
    output: Mutex<Output>,
    child: Mutex<Option<nv_process::GroupChild>>,
    exit: Mutex<Option<TerminalExitStatus>>,
    exited: Condvar,
}

impl Proc {
    fn exit_status(&self) -> Option<TerminalExitStatus> {
        self.exit.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    fn wait(&self) -> TerminalExitStatus {
        let mut exit = self.exit.lock().unwrap_or_else(|p| p.into_inner());
        while exit.is_none() {
            exit = self.exited.wait(exit).unwrap_or_else(|p| p.into_inner());
        }
        exit.clone().unwrap_or_default()
    }
    fn kill(&self) {
        if let Some(child) = self
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            child.kill();
        }
    }
}

/// The terminals of one agent connection.
#[derive(Clone, Default)]
pub struct Terminals {
    procs: Arc<Mutex<HashMap<String, Arc<Proc>>>>,
    /// What released terminals last showed: their tool cards keep it.
    released: Arc<Mutex<HashMap<String, TerminalSnapshot>>>,
    next: Arc<AtomicU64>,
    /// `PATH` for commands: the user's login-shell one, so a Dock-launched app finds what a
    /// terminal would (VS Code resolves the shell environment for the same reason).
    path_var: Option<String>,
}

/// `command` and its `args` as one line, as a tool card shows it.
fn display_command(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

fn not_found(id: &TerminalId) -> RpcError {
    RpcError::new(-32002, format!("unknown terminal {}", id.0))
}

fn signal_name(signal: i32) -> String {
    match signal {
        1 => "SIGHUP".into(),
        2 => "SIGINT".into(),
        9 => "SIGKILL".into(),
        15 => "SIGTERM".into(),
        n => format!("SIG{n}"),
    }
}

fn exit_status(status: std::process::ExitStatus) -> TerminalExitStatus {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status).map(signal_name);
    #[cfg(not(unix))]
    let signal: Option<String> = None;
    TerminalExitStatus::new()
        .exit_code(status.code().map(|c| c as u32))
        .signal(signal)
}

impl Terminals {
    pub fn new() -> Self {
        Self::default()
    }

    /// Terminals whose commands run with `path_var` as `PATH` (the agent's `env` can still
    /// override it).
    pub fn with_path(path_var: impl Into<String>) -> Self {
        Terminals {
            path_var: Some(path_var.into()),
            ..Self::default()
        }
    }

    /// The variables a command gets on top of the client's own environment, in order (a later
    /// one wins): the login shell's (`JAVA_HOME`, `GOPATH`, proxies: what a terminal tab has),
    /// then the agent's `PATH` ([`with_path`](Self::with_path)), then the request's. While the
    /// test fuse is armed a command gets the fuse's fixed environment instead, and nothing of
    /// this or the client's (`nv_agents::terminal_fuse::confined_env`).
    pub fn environment(&self, req: &CreateTerminalRequest) -> Vec<(String, String)> {
        let mut vars: Vec<(String, String)> = nv_shell_env::resolved()
            .map(|env| env.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        if let Some(path) = &self.path_var {
            vars.push(("PATH".to_string(), path.clone()));
        }
        vars.extend(req.env.iter().map(|v| (v.name.clone(), v.value.clone())));
        vars
    }

    fn get(&self, id: &TerminalId) -> Result<Arc<Proc>, RpcError> {
        self.procs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id.0.as_ref())
            .cloned()
            .ok_or_else(|| not_found(id))
    }

    /// `terminal/create`. A command with arguments runs directly; a bare command line (no
    /// `args`) runs through `/bin/sh -c`, since agents send whole command lines that way.
    /// Relative or missing `cwd` resolves against `default_cwd` (the session's directory).
    pub fn create(
        &self,
        req: &CreateTerminalRequest,
        default_cwd: &Path,
    ) -> Result<TerminalId, RpcError> {
        // The test fuse (P7-FU-1): while it is armed, a command off its allowlist is refused
        // before anything is spawned, and an allowed one runs in the fuse's fixed environment.
        let confined = match nv_agents::terminal_fuse::terminal_verdict(
            &req.command,
            &req.args,
            req.env.iter().map(|v| (v.name.as_str(), v.value.as_str())),
        ) {
            Verdict::Refused(why) => {
                let message = format!(
                    "the test fuse refused the terminal command `{}`: {why} ({}=1)",
                    display_command(&req.command, &req.args),
                    nv_agents::NO_REAL_AGENTS_VAR
                );
                tracing::warn!("{message}");
                // An internal error, as when the command cannot be started (ACP gives the
                // -32000s their own meanings).
                return Err(RpcError::internal(message));
            }
            Verdict::Unarmed => None,
            Verdict::Confined(env) => Some(env),
        };
        if self.procs.lock().unwrap_or_else(|p| p.into_inner()).len() >= MAX_LIVE_TERMINALS {
            return Err(RpcError::internal(format!(
                "too many live terminals in this session (limit {MAX_LIVE_TERMINALS}); release a terminal first"
            )));
        }
        let mut cmd = if req.args.is_empty() {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(&req.command);
            c
        } else {
            let mut c = Command::new(&req.command);
            c.args(&req.args);
            c
        };
        let cwd = match &req.cwd {
            Some(p) if p.is_absolute() => p.clone(),
            Some(p) => default_cwd.join(p),
            None => default_cwd.to_path_buf(),
        };
        match confined {
            Some(env) => {
                cmd.env_clear().envs(env);
            }
            None => {
                cmd.envs(self.environment(req));
            }
        }
        cmd.current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = nv_process::spawn(&mut cmd)
            .map_err(|e| RpcError::internal(format!("cannot run {}: {e}", req.command)))?;
        let limit = retention_limit(req.output_byte_limit);
        let command = display_command(&req.command, &req.args);
        let readers: Vec<Box<dyn Read + Send>> = [
            child
                .take_stdout()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
            child
                .take_stderr()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .collect();
        let proc = Arc::new(Proc {
            command,
            output: Mutex::new(Output {
                bytes: Vec::new(),
                start: 0,
                limit,
                truncated: false,
            }),
            child: Mutex::new(Some(child)),
            exit: Mutex::new(None),
            exited: Condvar::new(),
        });
        let mut handles = Vec::new();
        for mut r in readers {
            let p = proc.clone();
            handles.push(thread::spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match r.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => p
                            .output
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(&buf[..n]),
                    }
                }
            }));
        }
        let p = proc.clone();
        thread::spawn(move || {
            let status = loop {
                let polled = p
                    .child
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_mut()
                    .map(|c| c.try_wait());
                match polled {
                    Some(Ok(Some(status))) => break exit_status(status),
                    Some(Ok(None)) => thread::sleep(Duration::from_millis(10)),
                    Some(Err(_)) | None => break TerminalExitStatus::new(),
                }
            };
            // Let the readers drain what the command wrote before exiting (bounded: a
            // grandchild may keep the pipes open).
            let deadline = Instant::now() + Duration::from_millis(300);
            while handles.iter().any(|h| !h.is_finished()) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            *p.exit.lock().unwrap_or_else(|e| e.into_inner()) = Some(status);
            p.exited.notify_all();
        });
        let id = format!("term-{}", self.next.fetch_add(1, Ordering::SeqCst) + 1);
        self.procs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id.clone(), proc);
        Ok(TerminalId::new(id))
    }

    /// `terminal/output`: everything kept so far, and the exit status once it has exited.
    pub fn output(&self, id: &TerminalId) -> Result<TerminalOutputResponse, RpcError> {
        let p = self.get(id)?;
        let out = p.output.lock().unwrap_or_else(|e| e.into_inner());
        Ok(TerminalOutputResponse::new(out.text(), out.truncated).exit_status(p.exit_status()))
    }

    /// `terminal/wait_for_exit`, answered from a waiter thread when the command exits.
    pub fn wait_for_exit(&self, id: &TerminalId, reply: Reply<WaitForTerminalExitResponse>) {
        match self.get(id) {
            Ok(p) => {
                thread::spawn(move || {
                    let status = p.wait();
                    reply.ok(WaitForTerminalExitResponse::new(status));
                });
            }
            Err(e) => reply.err(e),
        }
    }

    /// The process id of terminal `id`'s command, which leads its own process group (so it is
    /// also the group's id), until the terminal is released.
    pub fn pid(&self, id: &TerminalId) -> Option<u32> {
        let p = self.get(id).ok()?;
        let child = p.child.lock().unwrap_or_else(|e| e.into_inner());
        child.as_ref().map(nv_process::GroupChild::id)
    }

    /// Block until terminal `id` exits (tests, shutdown).
    pub fn wait(&self, id: &TerminalId) -> Result<TerminalExitStatus, RpcError> {
        Ok(self.get(id)?.wait())
    }

    /// `terminal/kill`: stop the command; its output stays readable until released.
    pub fn kill(&self, id: &TerminalId) -> Result<(), RpcError> {
        self.get(id)?.kill();
        Ok(())
    }

    /// `terminal/release`: kill the command if still running and forget the terminal. Its
    /// last [`snapshot`](Self::snapshot) stays for the tool card.
    pub fn release(&self, id: &TerminalId) -> Result<(), RpcError> {
        let snapshot = self.snapshot(id);
        let p = self
            .procs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id.0.as_ref())
            .ok_or_else(|| not_found(id))?;
        p.kill();
        if let Some(s) = snapshot {
            self.released
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id.0.to_string(), s);
        }
        Ok(())
    }

    /// Kill every running command (the session ended).
    pub fn kill_all(&self) {
        for p in self
            .procs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
        {
            p.kill();
        }
    }

    /// What the terminal shows now; for a released one, what it showed last.
    pub fn snapshot(&self, id: &TerminalId) -> Option<TerminalSnapshot> {
        let Ok(p) = self.get(id) else {
            return self
                .released
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(id.0.as_ref())
                .cloned();
        };
        let out = p.output.lock().unwrap_or_else(|e| e.into_inner());
        Some(TerminalSnapshot {
            command: p.command.clone(),
            output: out.text(),
            truncated: out.truncated,
            exit: p.exit_status(),
        })
    }

    /// Answer `request` if it is a `terminal/*` request; any other request is handed back.
    pub fn handle(&self, request: AgentRequest, default_cwd: &Path) -> Option<AgentRequest> {
        match request {
            AgentRequest::CreateTerminal(req, reply) => reply.respond(
                self.create(&req, default_cwd)
                    .map(CreateTerminalResponse::new),
            ),
            AgentRequest::TerminalOutput(req, reply) => {
                reply.respond(self.output(&req.terminal_id))
            }
            AgentRequest::WaitForTerminalExit(req, reply) => {
                self.wait_for_exit(&req.terminal_id, reply)
            }
            AgentRequest::KillTerminal(req, reply) => reply.respond(
                self.kill(&req.terminal_id)
                    .map(|_| KillTerminalResponse::new()),
            ),
            AgentRequest::ReleaseTerminal(req, reply) => reply.respond(
                self.release(&req.terminal_id)
                    .map(|_| ReleaseTerminalResponse::new()),
            ),
            other => return Some(other),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_byte_limit_is_clamped_to_the_host_max() {
        assert_eq!(retention_limit(Some(u64::MAX)), MAX_OUTPUT_LIMIT);
        assert_eq!(retention_limit(Some(1u64 << 40)), MAX_OUTPUT_LIMIT);
        assert_eq!(retention_limit(None), DEFAULT_OUTPUT_LIMIT);
        assert_eq!(retention_limit(Some(64)), 64);
        const {
            assert!(MAX_OUTPUT_LIMIT >= DEFAULT_OUTPUT_LIMIT);
        }
    }

    #[test]
    fn output_trims_in_batches_and_keeps_exact_tail() {
        let limit = 4096;
        let mut out = Output {
            bytes: Vec::new(),
            start: 0,
            limit,
            truncated: false,
        };
        let mut expected = Vec::new();
        for i in 0..200u32 {
            let chunk = format!("chunk-{i:04}-{}", "ab".repeat(1024));
            expected.extend_from_slice(chunk.as_bytes());
            out.push(chunk.as_bytes());
            if i == 2 {
                assert!(
                    out.start > 0,
                    "cursor advances instead of per-chunk memmove"
                );
            }
        }
        assert!(out.truncated);
        let text = out.text();
        assert!(text.len() <= limit, "retained {} <= {limit}", text.len());
        assert!(
            expected.ends_with(text.as_bytes()),
            "tail must be exact suffix"
        );
        assert!(
            out.bytes.len() <= limit + limit.max(TRIM_BATCH_BYTES) + 8192,
            "buffer memory stays bounded: {}",
            out.bytes.len()
        );
    }
}
