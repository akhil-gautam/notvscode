use crate::delegate::{HostDelegate, match_line_endings, read_lines};
use nv_acp::{
    AcpClient, AgentInfo, AgentRequest, ClientEvent, Reply, Terminals, classify, decode,
    schema::v1::{
        ContentBlock, InitializeResponse, LoadSessionResponse, McpServer, NewSessionResponse,
        PermissionOptionKind, PromptResponse, ReadTextFileResponse, RequestPermissionOutcome,
        RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
        SessionConfigId, SessionConfigOption, SessionConfigValueId, SessionId, SessionModeId,
        SessionModeState, SessionUpdate, SetSessionConfigOptionResponse, WriteTextFileResponse,
    },
    text_block,
};
use nv_adapters::ProcessLaunch;
use nv_agents::{AgentSpec, Protocol};
use nv_git::{ChangeKind, Checkpoint, Repo};
use nv_jsonrpc::{CONNECTION_CLOSED, CloseInfo, Incoming, Peer, RequestId, RpcError};
use nv_review::{ReviewSet, edits_between};
use nv_threads::{NoticeLevel, Stop, Thread, ThreadEvent, ThreadLog, ThreadStore, now_ms};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    thread,
};

fn thread_claims() -> &'static Mutex<HashMap<(PathBuf, String), u64>> {
    static CLAIMS: OnceLock<Mutex<HashMap<(PathBuf, String), u64>>> = OnceLock::new();
    CLAIMS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn kept_reviews() -> &'static Mutex<HashMap<(PathBuf, String), usize>> {
    static KEPT: OnceLock<Mutex<HashMap<(PathBuf, String), usize>>> = OnceLock::new();
    KEPT.get_or_init(|| Mutex::new(HashMap::new()))
}

fn thread_claim_key(dir: &Path, id: &str) -> (PathBuf, String) {
    // Same identity whether or not `dir` itself exists yet (first connect creates it).
    let dir =
        std::fs::canonicalize(dir).unwrap_or_else(|_| match (dir.parent(), dir.file_name()) {
            (Some(parent), Some(name)) => std::fs::canonicalize(parent)
                .unwrap_or_else(|_| parent.to_path_buf())
                .join(name),
            _ => dir.to_path_buf(),
        });
    (dir, id.to_string())
}

/// A process-wide claim that one live session owns a thread's log (`<store dir>/<id>.jsonl`).
/// Dropping the value (or releasing it from the session when the session closes) removes the
/// claim, so a window closing or a failed connect never leaves it behind.
pub struct ThreadClaim {
    key: (PathBuf, String),
    token: u64,
}

impl ThreadClaim {
    pub fn acquire(dir: &Path, id: &str) -> Option<ThreadClaim> {
        static NEXT_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let key = thread_claim_key(dir, id);
        let token = NEXT_TOKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut held = thread_claims()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if held.contains_key(&key) {
            return None;
        }
        held.insert(key.clone(), token);
        Some(ThreadClaim { key, token })
    }

    pub fn is_claimed(dir: &Path, id: &str) -> bool {
        let key = thread_claim_key(dir, id);
        thread_claims()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&key)
    }

    /// True when the claim on `dir`/`id` is held by someone other than the callers whose
    /// claim tokens are in `own_tokens` (a panel's own sessions' claims).
    pub fn is_claimed_by_other(dir: &Path, id: &str, own_tokens: &[u64]) -> bool {
        let key = thread_claim_key(dir, id);
        thread_claims()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .is_some_and(|token| !own_tokens.contains(token))
    }

    fn token(&self) -> u64 {
        self.token
    }
}

impl Drop for ThreadClaim {
    fn drop(&mut self) {
        let mut held = thread_claims()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if held.get(&self.key) == Some(&self.token) {
            held.remove(&self.key);
        }
    }
}

/// Process-wide guard that a thread with edits still to review is kept open (its session
/// shut down, so it holds no [`ThreadClaim`]) in a window. Deleting or merging its worktree
/// elsewhere would pull the tree out from under its Keep / Undo.
pub struct ReviewGuard {
    key: (PathBuf, String),
}

impl ReviewGuard {
    pub fn acquire(dir: &Path, id: &str) -> ReviewGuard {
        let key = thread_claim_key(dir, id);
        *kept_reviews()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.clone())
            .or_insert(0) += 1;
        ReviewGuard { key }
    }

    pub fn is_kept(dir: &Path, id: &str) -> bool {
        kept_reviews()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&thread_claim_key(dir, id))
            .is_some_and(|n| *n > 0)
    }
}

impl Drop for ReviewGuard {
    fn drop(&mut self) {
        let mut held = kept_reviews()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = held.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                held.remove(&self.key);
            }
        }
    }
}

/// ACP's `auth_required` error: the agent's CLI is not signed in.
const AUTH_REQUIRED: i64 = -32000;
/// Largest file `fs/read_text_file` reads (10 MiB, well inside the wire's line cap).
pub const MAX_READ_TEXT_BYTES: u64 = 10 * 1024 * 1024;

fn read_capped_regular(path: &Path, max_bytes: u64) -> Result<String, String> {
    use std::io::Read;
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "{}: file is too large to read ({} bytes; limit {max_bytes} bytes)",
            path.display(),
            meta.len()
        ));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let open_meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !open_meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    let mut buf = String::new();
    file.take(max_bytes + 1)
        .read_to_string(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            "{}: file is too large to read (limit {max_bytes} bytes)",
            path.display()
        ));
    }
    Ok(buf)
}
/// Stderr lines quoted when an agent dies.
const STDERR_LINES: usize = 5;

/// Which agent a session runs, as the thread records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRef {
    pub id: String,
    pub name: String,
    /// The command a user runs to sign in (named in the sign-in notice).
    pub command: String,
}

impl AgentRef {
    pub fn of(spec: &AgentSpec) -> AgentRef {
        AgentRef {
            id: spec.id.clone(),
            name: spec.name.clone(),
            command: spec.command.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Starting the agent and its session.
    Starting,
    Ready,
    /// A turn is running.
    Prompting,
    /// Cancel was sent; waiting for the agent to end the turn.
    Cancelling,
    /// The agent is gone; start a new session to continue the thread.
    Closed,
}

/// The context window, from `usage_update`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub used: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionOptionInfo {
    pub id: String,
    pub name: String,
    pub kind: PermissionOptionKind,
}

/// A tool call waiting for the user's decision.
#[derive(Debug)]
pub struct PermissionPrompt {
    pub tool_call_id: String,
    pub title: String,
    pub kind: nv_threads::ToolKind,
    pub raw_input: Option<serde_json::Value>,
    pub content: Vec<nv_threads::ToolContent>,
    pub locations: Vec<nv_threads::Location>,
    revision: u64,
    pub options: Vec<PermissionOptionInfo>,
    reply: Reply<RequestPermissionResponse>,
}

/// The buttons VS Code shows on a tool confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionChoice {
    AllowOnce,
    AllowAlways,
    Reject,
}

impl PermissionPrompt {
    /// Bumped whenever the pending call's shown data changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The blocks a confirmation card draws for this call.
    pub fn sections(&self) -> Vec<crate::permission::PermissionSection> {
        crate::permission::permission_sections(
            &self.title,
            self.kind,
            self.raw_input.as_ref(),
            &self.content,
            &self.locations,
        )
    }

    /// The agent's option for `choice`. A fallback is only ever narrower than the choice:
    /// Always Allow may become a one-time allow, but Allow never becomes a standing
    /// permission the user did not grant.
    pub fn option_for(&self, choice: PermissionChoice) -> Option<&PermissionOptionInfo> {
        use PermissionOptionKind as K;
        let order: &[K] = match choice {
            PermissionChoice::AllowOnce => &[K::AllowOnce],
            PermissionChoice::AllowAlways => &[K::AllowAlways, K::AllowOnce],
            PermissionChoice::Reject => &[K::RejectOnce, K::RejectAlways],
        };
        order
            .iter()
            .find_map(|k| self.options.iter().find(|o| o.kind == *k))
    }
}

/// What the owner may want to react to after [`AgentSession::handle`] (it re-renders anyway).
#[derive(Clone, Debug, PartialEq)]
pub enum HostEvent {
    PermissionRequested {
        tool_call_id: String,
    },
    /// Files the agent changed on disk itself: reload them in open editors.
    FilesChanged(Vec<PathBuf>),
    TurnEnded(Stop),
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptError {
    /// A turn is already running.
    Busy,
    /// The agent is gone.
    Closed,
    Empty,
    /// The message and its attachments would be larger than the agent's connection takes
    /// (about this many MB): refused rather than dropped on the way.
    TooLarge(usize),
    /// A message of attachments only, none of which could be sent (why, for each).
    Refused(Vec<String>),
}

impl std::fmt::Display for PromptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PromptError::Busy => f.write_str("a request is already running"),
            PromptError::Closed => f.write_str("the agent has stopped"),
            PromptError::Empty => f.write_str("the message is empty"),
            PromptError::TooLarge(mb) => write!(
                f,
                "it is too large to send ({mb} MB; the limit is {} MB)",
                crate::attach::MAX_PROMPT_BYTES / (1024 * 1024)
            ),
            PromptError::Refused(why) => {
                let why: Vec<&str> = why.iter().map(|w| w.trim_end_matches('.')).collect();
                write!(
                    f,
                    "none of its attachments could be sent ({})",
                    why.join("; ")
                )
            }
        }
    }
}

/// One item on a session's input channel.
#[derive(Debug)]
pub struct Input(InputKind);

#[derive(Debug)]
enum InputKind {
    Agent(Incoming),
    Checkpoint {
        turn: u64,
        result: Result<Checkpoint, String>,
    },
    TurnDiff {
        files: Vec<FileChange>,
        /// Changed paths git cannot give the contents of (a nested repository).
        skipped: Vec<PathBuf>,
    },
}

#[derive(Debug)]
enum Pending {
    Initialize,
    NewSession,
    LoadSession,
    Prompt,
    SetMode(SessionModeId),
    SetConfig,
}

/// A user-facing sentence for an agent that went away.
pub fn exit_message(name: &str, info: &CloseInfo) -> String {
    let how = match &info.exit {
        Some(e) if e.success() => "exited".to_string(),
        Some(e) => match (e.code, e.signal) {
            (Some(code), _) => format!("exited with code {code}"),
            (None, Some(signal)) => format!("was stopped by signal {signal}"),
            (None, None) => "exited".to_string(),
        },
        None => "closed the connection".to_string(),
    };
    let lines: Vec<&str> = info
        .stderr_tail
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(STDERR_LINES)..].join("\n");
    if tail.is_empty() {
        format!("{name} {how}.")
    } else {
        format!("{name} {how}.\n\n{tail}")
    }
}

pub struct AgentSession {
    agent: AgentRef,
    client: AcpClient,
    cwd: PathBuf,
    /// The folder the session was opened for (canonical): [`AgentSession::cwd`] unless the
    /// thread works in a worktree of the repository holding it.
    folder: PathBuf,
    /// The window's workspace folders, when the shell says ([`AgentSession::set_workspace`]).
    workspace: Option<Vec<PathBuf>>,
    /// MCP servers passed to the next `session/new` or `session/load`.
    mcp_servers: Vec<McpServer>,
    /// Unfiltered MCP definitions queued before `initialize` reports `mcp_capabilities`.
    mcp_defs: Vec<crate::mcp::McpDef>,
    /// Whether this session talks to Codex (which takes no MCP HTTP headers).
    is_codex: bool,
    thread: Thread,
    store: Option<ThreadStore>,
    log: Option<ThreadLog>,
    claim: Option<ThreadClaim>,
    status: Status,
    info: Option<AgentInfo>,
    session_id: Option<SessionId>,
    resume: Option<SessionId>,
    /// `session/load` is replaying history the thread already has.
    replaying: bool,
    modes: Option<SessionModeState>,
    config_options: Vec<SessionConfigOption>,
    /// The agent's slash commands (its last `available_commands_update`).
    slash_commands: Vec<crate::commands::SlashCommand>,
    usage: Option<Usage>,
    pending: HashMap<RequestId, Pending>,
    queued: Option<Vec<ContentBlock>>,
    /// The queued message's attachments while the agent has not said what it takes (it is
    /// still starting): turned into blocks when the message is sent.
    queued_attachments: Vec<nv_chat::attachment::Attachment>,
    /// Their selections' text as it was when the message was sent.
    queued_snapshot: crate::attach::Snapshot,
    /// The queued message has text (else it is its attachments only).
    queued_has_text: bool,
    /// The earlier runs' transcript, sent ahead of this run's first message.
    handoff: Option<String>,
    awaiting_checkpoint: bool,
    permissions: Vec<PermissionPrompt>,
    terminals: Terminals,
    review: ReviewSet,
    repo: Option<Repo>,
    turn: u64,
    before: Option<Checkpoint>,
    /// Turn diffs started and not yet delivered as input.
    diffs_pending: usize,
    /// The agent may only answer: see [`AgentSession::set_text_only`].
    text_only: bool,
    inputs: async_channel::Sender<Input>,
}

impl AgentSession {
    /// Start `spec`'s binary in `cwd` and open a session for `thread`. ACP agents speak to the
    /// host directly; Claude Code and Codex go through their bridges (`nv_adapters`).
    pub fn spawn(
        spec: &AgentSpec,
        binary: &Path,
        path_var: &str,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> std::io::Result<(AgentSession, async_channel::Receiver<Input>)> {
        // The test fuse (P7-SAFE-1): no installed agent starts from a test.
        if nv_agents::refuses_real_agent(binary) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "{} is outside the temp dirs (NV_TEST_NO_REAL_AGENTS)",
                    binary.display()
                ),
            ));
        }
        let launch = || {
            Arc::new(ProcessLaunch {
                binary: binary.to_path_buf(),
                args: spec.args.clone(),
                env: spec.env.clone(),
                path_var: path_var.to_string(),
            })
        };
        let (peer, rx) = match spec.protocol {
            Protocol::Acp => Peer::spawn(spec.command(binary, &cwd, path_var))?,
            // The bridge owns the CLI's process: the peer stops it through the bridge.
            Protocol::ClaudeStreamJson => {
                let b = nv_adapters::claude::start(launch())?;
                Peer::from_streams_stopping(b.reader, b.writer, b.stop)
            }
            Protocol::CodexAppServer => {
                let b = nv_adapters::codex::start(launch())?;
                Peer::from_streams_stopping(b.reader, b.writer, b.stop)
            }
        };
        let (mut session, inputs) =
            AgentSession::connect(AgentRef::of(spec), peer, rx, cwd, thread, store);
        session.is_codex = spec.protocol == Protocol::CodexAppServer;
        // The agent's terminal commands see the PATH the agent itself was started with.
        session.terminals = Terminals::with_path(path_var);
        Ok((session, inputs))
    }

    /// Drive an agent already connected as `peer`. Starts `initialize` right away. If the
    /// thread's current run is this agent's and has a session, that session is resumed
    /// (`session/load`) when the agent supports it; otherwise this agent's run starts.
    pub fn connect(
        agent: AgentRef,
        peer: Peer,
        peer_rx: async_channel::Receiver<Incoming>,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> (AgentSession, async_channel::Receiver<Input>) {
        // Bounded like the peer's own channel, so a flood waits in the agent's pipe.
        let (tx, rx) = async_channel::bounded(nv_jsonrpc::EVENTS_CAPACITY);
        let forward = tx.clone();
        let _ = thread::Builder::new()
            .name("agent-input".into())
            .spawn(move || {
                while let Ok(incoming) = peer_rx.recv_blocking() {
                    if forward
                        .send_blocking(Input(InputKind::Agent(incoming)))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        // A thread with its own worktree works there, unless the worktree was deleted.
        let worktree = thread.worktree.as_ref().map(|w| w.path.clone());
        let lost = worktree.as_ref().filter(|p| !p.is_dir()).cloned();
        // Canonical, so the agent's paths and git's agree (macOS: /var is /private/var).
        let folder = std::fs::canonicalize(&cwd).unwrap_or_else(|_| cwd.clone());
        // The worktree is of the whole repository: for a folder inside it, the same folder
        // of the worktree.
        let cwd = match worktree.filter(|p| p.is_dir()) {
            Some(wt) => {
                let inside = Repo::discover(&folder)
                    .and_then(|r| {
                        let root = std::fs::canonicalize(r.root())
                            .unwrap_or_else(|_| r.root().to_path_buf());
                        folder.strip_prefix(&root).ok().map(Path::to_path_buf)
                    })
                    .map(|rel| wt.join(rel))
                    .filter(|p| p.is_dir());
                std::fs::canonicalize(inside.as_ref().unwrap_or(&wt)).unwrap_or(wt)
            }
            None => folder.clone(),
        };
        let resume = thread
            .current_agent()
            .filter(|run| run.agent_id == agent.id)
            .and_then(|run| run.session_id.clone())
            .map(SessionId::new);
        let repo = Repo::discover(&cwd);
        let claim = store
            .as_ref()
            .and_then(|s| ThreadClaim::acquire(s.dir(), &thread.id));
        let mut session = AgentSession {
            client: AcpClient::new(peer),
            agent,
            cwd,
            folder,
            workspace: None,
            mcp_servers: Vec::new(),
            mcp_defs: Vec::new(),
            is_codex: false,
            thread,
            store,
            log: None,
            claim,
            status: Status::Starting,
            info: None,
            session_id: None,
            resume,
            replaying: false,
            modes: None,
            config_options: Vec::new(),
            slash_commands: Vec::new(),
            usage: None,
            pending: HashMap::new(),
            queued: None,
            queued_attachments: Vec::new(),
            queued_snapshot: crate::attach::Snapshot::default(),
            queued_has_text: false,
            handoff: None,
            awaiting_checkpoint: false,
            diffs_pending: 0,
            text_only: false,
            permissions: Vec::new(),
            terminals: Terminals::new(),
            review: ReviewSet::default(),
            repo,
            turn: 0,
            before: None,
            inputs: tx,
        };
        session.open_log();
        if let Some(lost) = lost {
            session.notice(
                NoticeLevel::Warning,
                format!(
                    "The thread's worktree {} is gone; working in {}.",
                    lost.display(),
                    session.cwd.display()
                ),
            );
        }
        if session.resume.is_none() {
            session.start_new_run();
        }
        let id = session.client.initialize();
        session.pending.insert(id, Pending::Initialize);
        (session, rx)
    }

    // ---- state ----------------------------------------------------------------------------

    pub fn agent(&self) -> &AgentRef {
        &self.agent
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn thread(&self) -> &Thread {
        &self.thread
    }
    /// The thread, to continue it with another agent. The agent is stopped.
    pub fn into_thread(self) -> Thread {
        self.thread.clone()
    }
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }
    pub fn agent_info(&self) -> Option<&AgentInfo> {
        self.info.as_ref()
    }
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_ref().map(|s| s.0.as_ref())
    }
    pub fn modes(&self) -> Option<&SessionModeState> {
        self.modes.as_ref()
    }
    pub fn config_options(&self) -> &[SessionConfigOption] {
        &self.config_options
    }
    pub fn usage(&self) -> Option<Usage> {
        self.usage
    }
    /// The agent's slash commands, sorted by name (empty until it says).
    pub fn slash_commands(&self) -> &[crate::commands::SlashCommand] {
        &self.slash_commands
    }
    pub fn permissions(&self) -> &[PermissionPrompt] {
        &self.permissions
    }
    pub fn terminals(&self) -> &Terminals {
        &self.terminals
    }
    pub fn review(&self) -> &ReviewSet {
        &self.review
    }
    pub fn review_mut(&mut self) -> &mut ReviewSet {
        &mut self.review
    }
    /// Install the live-thread claim made by the caller before connecting.
    pub fn set_claim(&mut self, claim: Option<ThreadClaim>) {
        self.claim = claim;
    }
    /// Token of this session's live-thread claim, if it holds one.
    pub fn claim_token(&self) -> Option<u64> {
        self.claim.as_ref().map(ThreadClaim::token)
    }
    /// A turn's changes on disk are still being collected (off the UI thread, after the turn
    /// ended): the working set does not have them yet.
    pub fn turn_diff_pending(&self) -> bool {
        self.diffs_pending > 0
    }
    /// True from the user's message until the agent ends the turn.
    pub fn is_busy(&self) -> bool {
        self.thread.in_turn()
    }

    // ---- user actions ---------------------------------------------------------------------

    /// Send the user's message. It is recorded at once; it reaches the agent when its session
    /// is ready and, in a git repository, after the working tree is checkpointed.
    pub fn prompt(&mut self, text: &str) -> Result<(), PromptError> {
        self.prompt_prepared(text, crate::attach::Prepared::default())
            .map(|_| ())
    }

    /// The folders an attachment may come from: the session's directory and folder, the
    /// workspace folders, and the thread's worktree.
    pub fn attachment_roots(&self) -> Vec<PathBuf> {
        [self.cwd.clone(), self.folder.clone()]
            .into_iter()
            .chain(self.workspace.iter().flatten().cloned())
            .chain(self.thread.worktree.as_ref().map(|w| w.path.clone()))
            .collect()
    }

    /// [`AgentSession::prompt`] with attachments: their blocks follow the text. Files are
    /// read here (bounded: [`crate::attach::MAX_TOTAL_BYTES`] of text, one size check per
    /// file). What was not sent is said in the thread (warning notices) and returned. While
    /// the agent is still starting, what it takes is not known yet: the attachments are
    /// turned into blocks when the message goes out.
    pub fn prompt_with(
        &mut self,
        text: &str,
        attachments: &[nv_chat::attachment::Attachment],
    ) -> Result<Vec<String>, PromptError> {
        self.prompt_with_files(text, attachments, &crate::attach::Disk)
    }

    /// [`AgentSession::prompt_with`], reading the attachments through `files` (a selection's
    /// text is the open document's, unsaved changes included, as the user sees it). A
    /// message that waits for the agent to start keeps its selections as read now.
    pub fn prompt_with_files(
        &mut self,
        text: &str,
        attachments: &[nv_chat::attachment::Attachment],
        files: &dyn crate::attach::Files,
    ) -> Result<Vec<String>, PromptError> {
        if self.info.is_none() {
            let labels = attachments
                .iter()
                .map(nv_chat::attachment::Attachment::label)
                .collect();
            let deferred = crate::attach::Prepared {
                labels,
                ..crate::attach::Prepared::default()
            };
            let snapshot =
                crate::attach::Snapshot::take(attachments, &self.attachment_roots(), files);
            let sent = self.prompt_inner(text, deferred, attachments.to_vec());
            if sent.is_ok() {
                self.queued_snapshot = snapshot;
            }
            return sent;
        }
        let prepared = self.prepare_attachments(attachments, files);
        self.prompt_prepared(text, prepared)
    }

    fn prepare_attachments(
        &self,
        attachments: &[nv_chat::attachment::Attachment],
        files: &dyn crate::attach::Files,
    ) -> crate::attach::Prepared {
        crate::attach::prepare(
            attachments,
            crate::attach::Caps::of(self.info.as_ref()),
            &self.agent.name,
            &self.attachment_roots(),
            files,
        )
    }

    /// Send the text and the prepared attachments ([`crate::attach::prepare`], which may run
    /// off this thread). Returns the attachment notices.
    pub fn prompt_prepared(
        &mut self,
        text: &str,
        prepared: crate::attach::Prepared,
    ) -> Result<Vec<String>, PromptError> {
        self.prompt_inner(text, prepared, Vec::new())
    }

    fn prompt_inner(
        &mut self,
        text: &str,
        prepared: crate::attach::Prepared,
        deferred: Vec<nv_chat::attachment::Attachment>,
    ) -> Result<Vec<String>, PromptError> {
        if text.trim().is_empty() && prepared.labels.is_empty() {
            return Err(PromptError::Empty);
        }
        if self.status == Status::Closed {
            return Err(PromptError::Closed);
        }
        if self.is_busy() {
            return Err(PromptError::Busy);
        }
        let has_text = !text.trim().is_empty();
        if !has_text && deferred.is_empty() && prepared.blocks.is_empty() {
            return Err(PromptError::Refused(prepared.notices));
        }
        // The transcript goes with every message until a turn has used it (a first turn that
        // fails, say on sign-in, leaves it for the retry).
        let mut blocks: Vec<ContentBlock> =
            self.handoff.clone().map(text_block).into_iter().collect();
        if has_text {
            blocks.push(text_block(text));
        }
        blocks.extend(prepared.blocks);
        let size = crate::attach::approximate_size(&blocks);
        if size > crate::attach::MAX_PROMPT_BYTES {
            return Err(PromptError::TooLarge(size.div_ceil(1024 * 1024)));
        }
        self.record(ThreadEvent::UserMessage {
            text: text.to_string(),
            at: now_ms(),
        });
        if !prepared.labels.is_empty() {
            self.record(ThreadEvent::Attachments {
                labels: prepared.labels,
            });
        }
        self.attachment_notices(&prepared.notices);
        self.queued = Some(blocks);
        self.queued_has_text = has_text;
        self.queued_attachments = deferred;
        self.turn += 1;
        self.before = None;
        if let Some(repo) = self.repo.clone() {
            self.awaiting_checkpoint = true;
            let (tx, turn) = (self.inputs.clone(), self.turn);
            let _ = thread::Builder::new()
                .name("checkpoint".into())
                .spawn(move || {
                    let result = repo.checkpoint().map_err(|e| e.to_string());
                    let _ = tx.send_blocking(Input(InputKind::Checkpoint { turn, result }));
                });
        }
        self.send_queued(None);
        Ok(prepared.notices)
    }

    /// What was left out of a message's attachments, as warnings in the thread.
    fn attachment_notices(&mut self, notices: &[String]) {
        for text in notices {
            self.record(ThreadEvent::Notice {
                level: NoticeLevel::Warning,
                text: text.clone(),
                at: now_ms(),
            });
        }
    }

    /// `workbench.action.chat.cancel`: stop the turn. Pending permission prompts are answered
    /// `cancelled`, as ACP requires.
    pub fn cancel(&mut self) {
        for p in self.permissions.drain(..) {
            p.reply.ok(RequestPermissionResponse::new(
                RequestPermissionOutcome::Cancelled,
            ));
        }
        if self.queued.take().is_some() {
            self.queued_attachments.clear();
            self.queued_snapshot = crate::attach::Snapshot::default();
            self.awaiting_checkpoint = false;
            self.end_turn(Stop::Cancelled);
            return;
        }
        if self.status == Status::Prompting
            && let Some(id) = &self.session_id
        {
            self.client.cancel(id);
            self.status = Status::Cancelling;
        }
    }

    /// Answer the permission prompt for `tool_call_id`. False if there is none, or if the
    /// agent offers no allow of that scope (the prompt then stays for the user to pick one
    /// of the agent's own options, [`AgentSession::answer_permission_option`]).
    pub fn answer_permission(&mut self, tool_call_id: &str, choice: PermissionChoice) -> bool {
        self.answer_permission_at(tool_call_id, choice, None)
    }

    fn answer_permission_at(
        &mut self,
        tool_call_id: &str,
        choice: PermissionChoice,
        revision: Option<u64>,
    ) -> bool {
        let Some(i) = self.permissions.iter().position(|p| {
            p.tool_call_id == tool_call_id && revision.is_none_or(|r| p.revision == r)
        }) else {
            return false;
        };
        let outcome = match self.permissions[i].option_for(choice) {
            Some(o) => {
                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(o.id.clone()))
            }
            // Nothing to reject with: cancelling the call rejects it too.
            None if choice == PermissionChoice::Reject => RequestPermissionOutcome::Cancelled,
            // No allow of that scope on offer: the prompt waits for the user's own pick.
            None => return false,
        };
        let p = self.permissions.remove(i);
        p.reply.ok(RequestPermissionResponse::new(outcome));
        true
    }

    /// Answer `choice` for `tool_call_id` only if the prompt still shows `revision`.
    pub fn answer_permission_shown(
        &mut self,
        tool_call_id: &str,
        choice: PermissionChoice,
        revision: u64,
    ) -> bool {
        self.answer_permission_at(tool_call_id, choice, Some(revision))
    }

    /// Answer the prompt for `tool_call_id` with the agent's own option `option_id` (one of
    /// its [`PermissionPrompt::options`]). False if there is no such prompt or option.
    pub fn answer_permission_option(&mut self, tool_call_id: &str, option_id: &str) -> bool {
        self.answer_permission_option_at(tool_call_id, option_id, None)
    }

    /// Answer with `option_id` only if the prompt still shows `revision` of the call's data.
    pub fn answer_permission_option_shown(
        &mut self,
        tool_call_id: &str,
        option_id: &str,
        revision: u64,
    ) -> bool {
        self.answer_permission_option_at(tool_call_id, option_id, Some(revision))
    }

    fn answer_permission_option_at(
        &mut self,
        tool_call_id: &str,
        option_id: &str,
        revision: Option<u64>,
    ) -> bool {
        let Some(i) = self.permissions.iter().position(|p| {
            p.tool_call_id == tool_call_id
                && p.options.iter().any(|o| o.id == option_id)
                && revision.is_none_or(|r| p.revision == r)
        }) else {
            return false;
        };
        let p = self.permissions.remove(i);
        p.reply.ok(RequestPermissionResponse::new(
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                option_id.to_string(),
            )),
        ));
        true
    }

    pub fn set_mode(&mut self, mode: &str) {
        if let Some(session) = &self.session_id {
            let mode = SessionModeId::new(mode);
            let id = self.client.set_mode(session, &mode);
            self.pending.insert(id, Pending::SetMode(mode));
        }
    }

    pub fn set_config_option(&mut self, config: &str, value: &str) {
        if let Some(session) = &self.session_id {
            let id = self.client.set_config_option(
                session,
                &SessionConfigId::new(config),
                &SessionConfigValueId::new(value),
            );
            self.pending.insert(id, Pending::SetConfig);
        }
    }

    /// Stop the agent (closing the panel, switching agents). Its exit arrives as input. A
    /// running turn ends as cancelled first (and is saved so), so the thread never stays
    /// "in a turn" nothing will finish.
    pub fn shutdown(&mut self) {
        if self.is_busy() {
            for p in self.permissions.drain(..) {
                p.reply.ok(RequestPermissionResponse::new(
                    RequestPermissionOutcome::Cancelled,
                ));
            }
            if let Some(id) = &self.session_id
                && matches!(self.status, Status::Prompting | Status::Cancelling)
            {
                self.client.cancel(id);
            }
            self.queued = None;
            self.awaiting_checkpoint = false;
            self.end_turn(Stop::Cancelled);
        }
        // Nothing more is sent, and a late answer to what was is not waited for.
        self.status = Status::Closed;
        self.claim = None;
        self.pending.clear();
        self.terminals.kill_all();
        self.client.peer().shutdown();
    }

    /// [`AgentSession::shutdown`] for when the app quits: the turn ends and is saved, the
    /// terminals are killed, and the agent (a bridged CLI included) gets `grace` to exit on
    /// EOF before its process group is killed, all before this returns.
    pub fn shutdown_now(&mut self, grace: std::time::Duration) {
        let deadline = std::time::Instant::now() + grace;
        self.shutdown();
        self.stop_by(deadline);
    }

    /// After [`AgentSession::shutdown`], which told the agent to exit: wait until `deadline`
    /// for it, then kill it and what it started. Sessions quitting together share one
    /// deadline.
    pub fn stop_by(&mut self, deadline: std::time::Instant) {
        self.client.peer().stop_by(deadline);
    }

    /// Every request of the agent for a file, a command or a permission is refused from now
    /// on: for a question whose answer is text, with nobody there to ask.
    pub fn set_text_only(&mut self) {
        self.text_only = true;
    }

    /// The text of the agent's answer so far, its thoughts and tool calls left out.
    pub fn answer_text(&self) -> String {
        let Some(nv_threads::Entry::Agent { parts, .. }) = self
            .thread
            .entries
            .iter()
            .rfind(|e| matches!(e, nv_threads::Entry::Agent { .. }))
        else {
            return String::new();
        };
        parts
            .iter()
            .filter_map(|p| match p {
                nv_threads::Part::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The window's workspace folders (`None`: unknown, the default). The agent's file and
    /// terminal requests may reach into them besides the session's own directory, and with a
    /// list given, a session whose folder is in none of them (no folder open: the agent works
    /// in `$HOME`) takes no per-turn checkpoint, which would hash every file of the
    /// repository holding it.
    pub fn set_workspace(&mut self, roots: Option<Vec<PathBuf>>) {
        let roots = roots.map(|r| {
            r.into_iter()
                .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
                .collect::<Vec<_>>()
        });
        if let Some(roots) = &roots
            && !roots.iter().any(|r| self.folder.starts_with(r))
        {
            self.repo = None;
        }
        self.workspace = roots;
    }

    /// Set the ACP MCP servers to send on the next `session/new` or `session/load`.
    pub fn set_mcp_servers(&mut self, servers: Vec<McpServer>) {
        self.mcp_servers = servers;
    }

    /// Set parsed MCP definitions to filter against the agent's `mcp_capabilities` once
    /// `initialize` completes, then send on `session/new` or `session/load`.
    pub fn set_mcp_defs(&mut self, defs: Vec<crate::mcp::McpDef>) {
        self.mcp_defs = defs;
    }

    /// `path`, resolved, if it lies inside the session's directory, its folder or a workspace
    /// folder; else an error for the agent. Relative paths, `..` and symlinks leading out are
    /// not inside.
    fn inside_workspace(&self, path: &Path) -> Result<PathBuf, RpcError> {
        if !path.is_absolute() {
            return Err(RpcError::invalid_params(format!(
                "{} is not an absolute path",
                path.display()
            )));
        }
        let resolved = resolve(path).ok_or_else(|| {
            RpcError::invalid_params(format!("{} has too many symbolic links", path.display()))
        })?;
        let inside = [&self.cwd, &self.folder]
            .into_iter()
            .chain(self.workspace.iter().flatten())
            .any(|root| resolved.starts_with(root));
        if inside {
            Ok(resolved)
        } else {
            Err(RpcError::invalid_params(format!(
                "{} is outside the workspace",
                path.display()
            )))
        }
    }

    /// The agent's process id (`None` for an agent bridged in process or connected over
    /// streams).
    pub fn pid(&self) -> Option<u32> {
        self.client.peer().pid()
    }

    // ---- input ----------------------------------------------------------------------------

    pub fn handle(&mut self, input: Input, docs: &mut dyn HostDelegate) -> Vec<HostEvent> {
        let mut out = Vec::new();
        match input.0 {
            InputKind::Agent(incoming) => {
                if let Some(event) = classify(incoming) {
                    self.agent_event(event, docs, &mut out);
                }
            }
            InputKind::Checkpoint { turn, result } => {
                if turn == self.turn && self.awaiting_checkpoint {
                    self.awaiting_checkpoint = false;
                    match result {
                        Ok(cp) => self.before = Some(cp),
                        Err(e) => tracing::warn!("checkpoint failed: {e}"),
                    }
                    self.send_queued(Some(&mut out));
                }
            }
            InputKind::TurnDiff { files, skipped } => {
                self.diffs_pending = self.diffs_pending.saturating_sub(1);
                if !skipped.is_empty() {
                    let paths: Vec<_> = skipped.iter().map(|p| p.display().to_string()).collect();
                    self.notice(
                        NoticeLevel::Warning,
                        format!(
                            "Changes to {} cannot be reviewed or undone here.",
                            paths.join(", ")
                        ),
                    );
                }
                let mut changed = Vec::new();
                for (path, before, after) in files {
                    self.review.record_bytes(path.clone(), before, after);
                    changed.push(path);
                }
                if !changed.is_empty() {
                    out.push(HostEvent::FilesChanged(changed));
                }
            }
        }
        out
    }

    fn agent_event(
        &mut self,
        event: ClientEvent,
        docs: &mut dyn HostDelegate,
        out: &mut Vec<HostEvent>,
    ) {
        match event {
            ClientEvent::Update(n) => self.update(n.update),
            ClientEvent::Notice { message } => self.notice(NoticeLevel::Warning, message),
            ClientEvent::Request(req) => self.request(req, docs, out),
            ClientEvent::Response { id, result } => self.response(id, result, out),
            ClientEvent::Closed(info) => {
                self.status = Status::Closed;
                self.claim = None;
                self.terminals.kill_all();
                self.permissions.clear();
                self.queued = None;
                let message = exit_message(&self.agent.name, &info);
                if self.is_busy() {
                    // What the agent changed on disk before it died still joins the review.
                    self.collect_turn_diff();
                    let stop = Stop::Error { message };
                    self.end_turn(stop.clone());
                    out.push(HostEvent::TurnEnded(stop));
                } else if info.exit.as_ref().is_none_or(|e| !e.success()) {
                    self.notice(NoticeLevel::Error, message);
                }
                out.push(HostEvent::Closed);
            }
        }
    }

    fn update(&mut self, update: SessionUpdate) {
        // The agent's commands are its state, not history: kept while a load replays too.
        if let SessionUpdate::AvailableCommandsUpdate(u) = &update {
            self.slash_commands = crate::commands::from_update(u);
        }
        if self.replaying {
            return;
        }
        match &update {
            SessionUpdate::CurrentModeUpdate(u) => {
                if let Some(m) = &mut self.modes {
                    m.current_mode_id = u.current_mode_id.clone();
                }
            }
            SessionUpdate::ConfigOptionUpdate(u) => self.config_options = u.config_options.clone(),
            SessionUpdate::UsageUpdate(u) => {
                self.usage = Some(Usage {
                    used: u.used,
                    size: u.size,
                })
            }
            _ => {
                if let Some(event) = nv_threads::acp::event(&update) {
                    self.record(event);
                }
            }
        }
    }

    fn request(
        &mut self,
        req: AgentRequest,
        docs: &mut dyn HostDelegate,
        out: &mut Vec<HostEvent>,
    ) {
        if self.text_only {
            return refuse(req);
        }
        let req = match req {
            AgentRequest::CreateTerminal(r, reply) => {
                let dir = match &r.cwd {
                    Some(p) if p.is_absolute() => p.clone(),
                    Some(p) => self.cwd.join(p),
                    None => self.cwd.clone(),
                };
                if let Err(e) = self.inside_workspace(&dir) {
                    reply.respond(Err(e));
                    return;
                }
                AgentRequest::CreateTerminal(r, reply)
            }
            other => other,
        };
        let Some(req) = self.terminals.handle(req, &self.cwd) else {
            return;
        };
        match req {
            AgentRequest::ReadTextFile(r, reply) => {
                if let Err(e) = self.inside_workspace(&r.path) {
                    reply.respond(Err(e));
                    return;
                }
                let text = match docs.open_text(&r.path) {
                    Some(t) if t.len() as u64 > MAX_READ_TEXT_BYTES => Err(format!(
                        "{}: file is too large to read ({} bytes; limit {MAX_READ_TEXT_BYTES} bytes)",
                        r.path.display(),
                        t.len()
                    )),
                    Some(t) => Ok(t),
                    None => read_capped_regular(&r.path, MAX_READ_TEXT_BYTES),
                };
                let text = text.map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e));
                reply.respond(
                    text.map(|t| ReadTextFileResponse::new(read_lines(&t, r.line, r.limit))),
                );
            }
            AgentRequest::WriteTextFile(r, reply) => {
                if let Err(e) = self.inside_workspace(&r.path) {
                    reply.respond(Err(e));
                    return;
                }
                reply.respond(
                    self.write_file(&r.path, &r.content, docs)
                        .map(|()| WriteTextFileResponse::new()),
                );
            }
            AgentRequest::RequestPermission(r, reply) => self.permission(*r, reply, out),
            // Terminal requests were handled above.
            other => tracing::warn!("unhandled agent request {other:?}"),
        }
    }

    /// `fs/write_text_file`: an open document takes the change as one undo step and is saved;
    /// any other file is written on disk. Either way the change joins the review.
    fn write_file(
        &mut self,
        path: &Path,
        content: &str,
        docs: &mut dyn HostDelegate,
    ) -> Result<(), RpcError> {
        let fail = |e: String| RpcError::internal(format!("{}: {e}", path.display()));
        let (before, after) = match docs.open_text(path) {
            Some(open) => {
                let after = match_line_endings(&open, content);
                docs.edit_open(path, &edits_between(&open, &after))
                    .map_err(fail)?;
                (Some(open), after)
            }
            None => {
                // Only a file that is not there is new; one that cannot be read, or is not
                // text, is left alone rather than overwritten with no way back.
                let before = match std::fs::read(path) {
                    Ok(bytes) => Some(String::from_utf8(bytes).map_err(|_| {
                        fail("not UTF-8 text; refusing to overwrite it".to_string())
                    })?),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(fail(e.to_string())),
                };
                let after = match &before {
                    Some(b) => match_line_endings(b, content),
                    None => content.to_string(),
                };
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| fail(e.to_string()))?;
                }
                nv_fs::write_atomic(path, after.as_bytes()).map_err(|e| fail(e.to_string()))?;
                (before, after)
            }
        };
        self.review.record(canonical(path), before, Some(after));
        Ok(())
    }

    fn permission(
        &mut self,
        r: RequestPermissionRequest,
        reply: Reply<RequestPermissionResponse>,
        out: &mut Vec<HostEvent>,
    ) {
        let id = r.tool_call.tool_call_id.0.to_string();
        // Show the call being asked about, even if the agent never announced it.
        self.record(ThreadEvent::ToolCallUpdate(nv_threads::acp::tool_patch(
            &r.tool_call,
        )));
        let title = r
            .tool_call
            .fields
            .title
            .clone()
            .or_else(|| self.thread.tool_call(&id).map(|t| t.title.clone()))
            .unwrap_or_default();
        let call = self.thread.tool_call(&id);
        self.permissions.push(PermissionPrompt {
            tool_call_id: id.clone(),
            title,
            kind: call.map(|t| t.kind).unwrap_or(nv_threads::ToolKind::Other),
            raw_input: call.and_then(|t| t.raw_input.clone()),
            content: call.map(|t| t.content.clone()).unwrap_or_default(),
            locations: call.map(|t| t.locations.clone()).unwrap_or_default(),
            revision: 0,
            options: r
                .options
                .iter()
                .map(|o| PermissionOptionInfo {
                    id: o.option_id.0.to_string(),
                    name: o.name.clone(),
                    kind: o.kind,
                })
                .collect(),
            reply,
        });
        out.push(HostEvent::PermissionRequested { tool_call_id: id });
    }

    fn response(
        &mut self,
        id: RequestId,
        result: Result<serde_json::Value, RpcError>,
        out: &mut Vec<HostEvent>,
    ) {
        let Some(pending) = self.pending.remove(&id) else {
            tracing::debug!(%id, "response to no request");
            return;
        };
        match pending {
            Pending::Initialize => match result.and_then(decode::<InitializeResponse>) {
                Ok(r) => {
                    let info = AgentInfo::from_response(&r);
                    let can_load = info.load_session;
                    let (mcp_http, mcp_sse) = (info.mcp_http, info.mcp_sse);
                    self.info = Some(info);
                    let defs = std::mem::take(&mut self.mcp_defs);
                    if !defs.is_empty() {
                        let defs = if self.is_codex {
                            let (filtered, codex_notices) = crate::mcp::filter_for_codex(&defs);
                            for notice in codex_notices {
                                self.notice(NoticeLevel::Warning, notice);
                            }
                            filtered
                        } else {
                            defs
                        };
                        let (converted, notices) =
                            crate::mcp::to_acp(&defs, &self.agent.name, mcp_http, mcp_sse);
                        for notice in notices {
                            self.notice(NoticeLevel::Warning, notice);
                        }
                        self.mcp_servers.extend(converted);
                    }
                    let mcp = self.mcp_servers.clone();
                    match self.resume.clone() {
                        Some(session) if can_load => {
                            self.replaying = true;
                            let id = self.client.load_session_with(&session, &self.cwd, mcp);
                            self.pending.insert(id, Pending::LoadSession);
                        }
                        other => {
                            // An agent that cannot resume starts a new run of the thread.
                            if other.is_some() {
                                self.resume = None;
                                self.start_new_run();
                            }
                            let id = self.client.new_session_with(&self.cwd, mcp);
                            self.pending.insert(id, Pending::NewSession);
                        }
                    }
                }
                Err(e) => self.fail_start(&e, out),
            },
            Pending::NewSession => match result.and_then(decode::<NewSessionResponse>) {
                Ok(r) => {
                    self.modes = r.modes;
                    self.config_options = r.config_options.unwrap_or_default();
                    self.bind(r.session_id, out);
                }
                Err(e) => self.fail_start(&e, out),
            },
            Pending::LoadSession => {
                self.replaying = false;
                match result.and_then(decode::<LoadSessionResponse>) {
                    Ok(r) => {
                        self.modes = r.modes;
                        self.config_options = r.config_options.unwrap_or_default();
                        if let Some(s) = self.resume.take() {
                            self.session_id = Some(s);
                        }
                        self.status = Status::Ready;
                        self.send_queued(Some(out));
                    }
                    Err(e) => {
                        tracing::info!("session/load failed: {e}");
                        self.resume = None;
                        self.start_new_run();
                        self.notice(
                            NoticeLevel::Info,
                            format!(
                                "{} could not resume the session; started a new one.",
                                self.agent.name
                            ),
                        );
                        let id = self
                            .client
                            .new_session_with(&self.cwd, self.mcp_servers.clone());
                        self.pending.insert(id, Pending::NewSession);
                    }
                }
            }
            // The agent died mid-turn: its exit, which follows, ends the turn with the reason.
            Pending::Prompt if matches!(&result, Err(e) if e.code == CONNECTION_CLOSED) => {}
            Pending::Prompt => {
                let stop = match result.and_then(decode::<PromptResponse>) {
                    Ok(r) => {
                        self.handoff = None;
                        nv_threads::acp::stop(r.stop_reason)
                    }
                    Err(e) => Stop::Error { message: e.message },
                };
                self.status = Status::Ready;
                for p in self.permissions.drain(..) {
                    p.reply.ok(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Cancelled,
                    ));
                }
                self.end_turn(stop.clone());
                self.collect_turn_diff();
                out.push(HostEvent::TurnEnded(stop));
            }
            Pending::SetMode(mode) => match result {
                Ok(_) => {
                    if let Some(m) = &mut self.modes {
                        m.current_mode_id = mode;
                    }
                }
                Err(e) => self.notice(NoticeLevel::Warning, e.message),
            },
            Pending::SetConfig => match result.and_then(decode::<SetSessionConfigOptionResponse>) {
                Ok(r) => self.config_options = r.config_options,
                Err(e) => self.notice(NoticeLevel::Warning, e.message),
            },
        }
    }

    /// This agent takes over the thread; it is told what happened before it (portable
    /// threads).
    fn start_new_run(&mut self) {
        self.record(ThreadEvent::RunStarted {
            agent_id: self.agent.id.clone(),
            agent_name: self.agent.name.clone(),
            at: now_ms(),
        });
        self.handoff = nv_threads::handoff::for_current_run(&self.thread);
        // A message the user sent while the agent was starting has not gone out yet: it
        // joined this run (Thread::apply), and takes the transcript with it.
        if let (Some(blocks), Some(handoff)) = (&mut self.queued, &self.handoff) {
            blocks.insert(0, text_block(handoff.clone()));
        }
    }

    fn bind(&mut self, session: SessionId, out: &mut Vec<HostEvent>) {
        self.record(ThreadEvent::SessionBound {
            session_id: session.0.to_string(),
        });
        self.session_id = Some(session);
        self.status = Status::Ready;
        self.send_queued(Some(out));
    }

    /// The agent could not start a session: say why (sign-in problems in the words of the
    /// agent's CLI) and stop it.
    fn fail_start(&mut self, e: &RpcError, out: &mut Vec<HostEvent>) {
        let message = if e.code == AUTH_REQUIRED {
            format!(
                "{} could not sign in: {}\n\nRun `{}` in a terminal to sign in, then try again.",
                self.agent.name, e.message, self.agent.command
            )
        } else {
            format!(
                "{} could not start a session: {}",
                self.agent.name, e.message
            )
        };
        self.status = Status::Closed;
        self.claim = None;
        if self.queued.take().is_some() {
            self.end_turn(Stop::Error { message });
        } else {
            self.notice(NoticeLevel::Error, message);
        }
        self.client.peer().shutdown();
        out.push(HostEvent::Closed);
    }

    fn send_queued(&mut self, out: Option<&mut Vec<HostEvent>>) {
        if self.status != Status::Ready || self.awaiting_checkpoint {
            return;
        }
        let (Some(session), Some(mut blocks)) = (self.session_id.clone(), self.queued.take())
        else {
            return;
        };
        let snapshot = std::mem::take(&mut self.queued_snapshot);
        if !self.queued_attachments.is_empty() {
            let attachments = std::mem::take(&mut self.queued_attachments);
            let prepared = self.prepare_attachments(&attachments, &snapshot);
            self.attachment_notices(&prepared.notices);
            let refused = !self.queued_has_text && prepared.blocks.is_empty();
            blocks.extend(prepared.blocks);
            let size = crate::attach::approximate_size(&blocks);
            let refusal = if refused {
                Some(PromptError::Refused(prepared.notices))
            } else {
                (size > crate::attach::MAX_PROMPT_BYTES)
                    .then(|| PromptError::TooLarge(size.div_ceil(1024 * 1024)))
            };
            if let Some(e) = refusal {
                let message = format!("The message was not sent: {e}.");
                self.before = None;
                self.record(ThreadEvent::Notice {
                    level: NoticeLevel::Error,
                    text: message.clone(),
                    at: now_ms(),
                });
                self.end_turn(Stop::Error {
                    message: message.clone(),
                });
                if let Some(out) = out {
                    out.push(HostEvent::TurnEnded(Stop::Error { message }));
                }
                return;
            }
        }
        let id = self.client.prompt(&session, blocks);
        self.pending.insert(id, Pending::Prompt);
        self.status = Status::Prompting;
    }

    /// After a turn in a git repository: what the agent changed on disk since the turn's
    /// checkpoint, computed off this thread and delivered as input.
    fn collect_turn_diff(&mut self) {
        let (Some(repo), Some(before)) = (self.repo.clone(), self.before.take()) else {
            return;
        };
        let tx = self.inputs.clone();
        self.diffs_pending += 1;
        let spawned = thread::Builder::new()
            .name("turn-diff".into())
            .spawn(move || {
                // Always delivered, empty when the diff failed, so the count settles.
                let (files, skipped) = turn_diff(&repo, &before).unwrap_or_else(|e| {
                    tracing::warn!("turn diff failed: {e}");
                    (Vec::new(), Vec::new())
                });
                let _ = tx.send_blocking(Input(InputKind::TurnDiff { files, skipped }));
            });
        if spawned.is_err() {
            self.diffs_pending -= 1;
        }
    }

    fn end_turn(&mut self, stop: Stop) {
        self.record(ThreadEvent::TurnEnded { stop, at: now_ms() });
        // Compact the log at turn boundaries: streamed chunks become one line per part.
        if let Some(store) = &self.store {
            match store.rewrite(&self.thread) {
                Ok(()) => self.log = store.open(&self.thread.id).ok(),
                Err(e) => tracing::warn!("cannot compact thread log: {e}"),
            }
        }
    }

    fn notice(&mut self, level: NoticeLevel, text: String) {
        self.record(ThreadEvent::Notice {
            level,
            text,
            at: now_ms(),
        });
    }

    fn open_log(&mut self) {
        let Some(store) = &self.store else {
            return;
        };
        // Rewrite rather than append: the caller may have changed the thread (a worktree)
        // since it was last saved.
        match store.create(&self.thread) {
            Ok(log) => self.log = Some(log),
            Err(e) => tracing::warn!("thread {} will not be saved: {e}", self.thread.id),
        }
    }

    fn record(&mut self, event: ThreadEvent) {
        self.thread.apply(&event);
        let changed_id = match &event {
            ThreadEvent::ToolCall(tc) => Some(tc.id.as_str()),
            ThreadEvent::ToolCallUpdate(patch) => Some(patch.id.as_str()),
            _ => None,
        };
        if let Some(id) = changed_id
            && self.permissions.iter().any(|p| p.tool_call_id == id)
            && let Some(call) = self.thread.tool_call(id).cloned()
        {
            for p in self.permissions.iter_mut().filter(|p| p.tool_call_id == id) {
                if p.kind != call.kind
                    || p.raw_input != call.raw_input
                    || p.content != call.content
                    || p.locations != call.locations
                    || p.title != call.title
                {
                    p.kind = call.kind;
                    p.raw_input = call.raw_input.clone();
                    p.content = call.content.clone();
                    p.locations = call.locations.clone();
                    p.title = call.title.clone();
                    p.revision = p.revision.wrapping_add(1);
                }
            }
        }
        if let Some(log) = &mut self.log
            && let Err(e) = log.append(&event)
        {
            tracing::warn!("cannot append to thread log: {e}");
            self.log = None;
        }
    }
}

/// However a session ends (closed, replaced, unwound by a panic), its agent and the commands
/// it started stop with it.
/// Says no to `req` in the agent's own terms, so that it goes on with its answer.
fn refuse(req: AgentRequest) {
    let no = || RpcError::new(RpcError::INVALID_PARAMS, "Only a text answer is wanted.");
    match req {
        AgentRequest::RequestPermission(r, reply) => {
            use PermissionOptionKind as K;
            let pick = [K::RejectOnce, K::RejectAlways]
                .iter()
                .find_map(|k| r.options.iter().find(|o| o.kind == *k));
            reply.ok(RequestPermissionResponse::new(match pick {
                Some(o) => RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                    o.option_id.clone(),
                )),
                None => RequestPermissionOutcome::Cancelled,
            }))
        }
        AgentRequest::ReadTextFile(_, reply) => reply.err(no()),
        AgentRequest::WriteTextFile(_, reply) => reply.err(no()),
        AgentRequest::CreateTerminal(_, reply) => reply.err(no()),
        // The rest is about a terminal, and there is none: dropping it answers with an error.
        _ => {}
    }
}

impl Drop for AgentSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A path's pieces, for [`resolve`] to take one at a time.
enum Piece {
    Root,
    Parent,
    Name(std::ffi::OsString),
}

fn pieces(path: &Path) -> Vec<Piece> {
    use std::path::Component;
    path.components()
        .filter_map(|c| match c {
            Component::Prefix(_) | Component::RootDir => Some(Piece::Root),
            Component::CurDir => None,
            Component::ParentDir => Some(Piece::Parent),
            Component::Normal(name) => Some(Piece::Name(name.to_owned())),
        })
        .collect()
}

/// The most symlinks [`resolve`] follows, as the kernel's limit.
const MAX_LINKS: usize = 40;

/// `path` with `..` and symlinks resolved, one component at a time: a link is read and its
/// target walked in its place, whether or not the target exists (a dangling link names the
/// place a write would create). `None` for more links than [`MAX_LINKS`], a loop.
fn resolve(path: &Path) -> Option<PathBuf> {
    let mut todo: std::collections::VecDeque<Piece> = pieces(path).into();
    let mut resolved = PathBuf::new();
    let mut links = 0;
    while let Some(piece) = todo.pop_front() {
        match piece {
            Piece::Root => resolved = PathBuf::from("/"),
            Piece::Parent => {
                resolved.pop();
            }
            Piece::Name(name) => {
                resolved.push(name);
                match std::fs::symlink_metadata(&resolved) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        links += 1;
                        if links > MAX_LINKS {
                            return None;
                        }
                        let target = std::fs::read_link(&resolved).ok()?;
                        resolved.pop();
                        for piece in pieces(&target).into_iter().rev() {
                            todo.push_front(piece);
                        }
                    }
                    // What is there, as the file system spells it (case).
                    Ok(_) => {
                        if let Ok(real) = std::fs::canonicalize(&resolved) {
                            resolved = real;
                        }
                    }
                    Err(_) => {}
                }
            }
        }
    }
    Some(resolved)
}

/// `path` with its directory resolved, so review entries from `fs/write_text_file` and from
/// git (which reports the canonical root) meet.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    match (
        path.parent().and_then(|d| std::fs::canonicalize(d).ok()),
        path.file_name(),
    ) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

/// A file's exact bytes before and after a turn (`None`: no file on that side).
type FileChange = (PathBuf, Option<Vec<u8>>, Option<Vec<u8>>);

/// The turn's changed files, and the changed paths whose contents git cannot give (a nested
/// repository is a gitlink, not a blob): one of those never costs the rest their review.
fn turn_diff(
    repo: &Repo,
    before: &Checkpoint,
) -> Result<(Vec<FileChange>, Vec<PathBuf>), nv_git::GitError> {
    let after = repo.checkpoint()?;
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for c in repo.changes(&before.0, &after.0)? {
        let side = |tree: &str, absent: bool| match absent {
            true => Ok(None),
            false => repo.read(tree, &c.path),
        };
        let path = repo.root().join(&c.path);
        match (
            side(&before.0, c.kind == ChangeKind::Added),
            side(&after.0, c.kind == ChangeKind::Deleted),
        ) {
            (Ok(old), Ok(new)) => files.push((path, old, new)),
            (Err(e), _) | (_, Err(e)) => {
                tracing::warn!("{}: not reviewable: {e}", path.display());
                skipped.push(path);
            }
        }
    }
    Ok((files, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn read_capped_regular_refuses_fifos_directories_and_big_files() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("fifo");
        let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: valid NUL-terminated path; creates one FIFO inside the test temp dir.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let err = read_capped_regular(&fifo, 1024).expect_err("FIFO refused");
        assert!(err.contains("not a regular file"), "{err}");

        let dir_err = read_capped_regular(dir.path(), 1024).expect_err("dir refused");
        assert!(dir_err.contains("not a regular file"), "{dir_err}");

        let file = dir.path().join("small.txt");
        std::fs::write(&file, b"hello world\n").unwrap();
        assert_eq!(read_capped_regular(&file, 64).unwrap(), "hello world\n");
        let big_err = read_capped_regular(&file, 5).expect_err("over cap");
        assert!(
            big_err.contains("too large") || big_err.contains("limit"),
            "{big_err}"
        );
    }
}
