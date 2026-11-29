//! Codex over ACP. Each ACP session is one `codex app-server` process hosting one Codex
//! thread: prompts start turns, item notifications become `session/update`s, and Codex's
//! approval requests become `session/request_permission`. The session's approval and sandbox
//! settings start as the user's Codex configuration has them; the ACP modes override them.
//! Codex edits files itself; the agent host reviews them through git like any agent that does.
use crate::{
    launch::Launch,
    mcp_args::{
        CodexMcp, McpExec, McpSpecFile, codex_args_in, sweep_stale_configs, sweep_stale_configs_in,
    },
    server::{
        Bridged, Decision, Process, Processes, StderrTail, ask_permission, exit_status, notify,
        spawn_server, tail, to_value,
    },
};
use agent_client_protocol_schema::{
    ProtocolVersion,
    v1::{
        AgentCapabilities, ContentBlock, ContentChunk, Diff, EmbeddedResourceResource,
        Implementation, InitializeResponse, LoadSessionRequest, LoadSessionResponse,
        McpCapabilities, NewSessionRequest, NewSessionResponse, Plan, PlanEntry, PlanEntryPriority,
        PlanEntryStatus, PromptCapabilities, PromptRequest, PromptResponse, SessionConfigOption,
        SessionConfigOptionCategory, SessionConfigSelectOption, SessionMode, SessionModeState,
        SessionUpdate, SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
        SetSessionModeRequest, SetSessionModeResponse, StopReason, ToolCall, ToolCallContent,
        ToolCallLocation, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
        UsageUpdate,
    },
};
use nv_jsonrpc::{CallError, Incoming, Peer, Responder, RpcError};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{PipeReader, PipeWriter},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

/// How long `codex app-server` may take to start a thread (MCP servers start first).
pub const START_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Command output kept for a tool card.
const OUTPUT_LIMIT: usize = 256 * 1024;

/// Codex's approval presets, as ACP session modes: (id, name, approval policy, sandbox).
const MODES: [(&str, &str, &str, &str); 3] = [
    ("read-only", "Read Only", "on-request", "readOnly"),
    ("auto", "Auto", "on-request", "workspaceWrite"),
    ("full-access", "Full Access", "never", "dangerFullAccess"),
];

pub fn modes(current: &str) -> SessionModeState {
    let modes = MODES
        .iter()
        .map(|(id, name, ..)| SessionMode::new(*id, *name))
        .collect();
    SessionModeState::new(current.to_string(), modes)
}

/// The mode matching a thread's approval policy and sandbox, as Codex reports them.
pub fn mode_of(approval_policy: &Value, sandbox: &Value) -> &'static str {
    match (approval_policy.as_str(), sandbox["type"].as_str()) {
        (_, Some("readOnly")) => "read-only",
        (Some("never"), Some("dangerFullAccess")) => "full-access",
        _ => "auto",
    }
}

/// Start the bridge; hand the returned pipes to `Peer::from_streams`.
pub fn bridge(launch: Arc<dyn Launch>) -> std::io::Result<(PipeReader, PipeWriter)> {
    start(launch).map(|b| (b.reader, b.writer))
}

/// [`bridge`], with the Codex processes it starts, for the client to stop on quit.
pub fn start(launch: Arc<dyn Launch>) -> std::io::Result<Bridged> {
    start_in(launch, None)
}

/// [`start`], writing MCP specs in `exec`'s dir and running them with its shim when `Some`
/// (tests inject a tempdir, so they never write into `gate-home` or `~/Library`, and a shim
/// that is not the installed app); else the app's own ([`McpExec::app`]).
pub fn start_in(launch: Arc<dyn Launch>, exec: Option<McpExec>) -> std::io::Result<Bridged> {
    match &exec {
        Some(exec) => sweep_stale_configs_in(&exec.dir),
        None => sweep_stale_configs(),
    };
    let processes = Processes::default();
    let stop = Arc::new(processes.clone());
    let (reader, writer) = spawn_server("codex-bridge", move |peer, rx| {
        let bridge = Arc::new(Bridge {
            peer,
            launch,
            sessions: Mutex::new(HashMap::new()),
            processes,
            exec,
        });
        while let Ok(incoming) = rx.recv_blocking() {
            match incoming {
                Incoming::Request {
                    method,
                    params,
                    responder,
                } => bridge.clone().request(&method, params, responder),
                Incoming::Notification { method, params } if method == "session/cancel" => {
                    if let Some(s) = bridge.session(params["sessionId"].as_str().unwrap_or("")) {
                        s.interrupt();
                    }
                }
                Incoming::Notification { .. } | Incoming::Response { .. } => {}
                Incoming::Closed(_) => break,
            }
        }
        for s in bridge.sessions().values() {
            s.close();
        }
    })?;
    Ok(Bridged {
        reader,
        writer,
        stop,
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A request to Codex, waited for on this thread.
fn call(peer: &Peer, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
    let pending = peer.request(method, params);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(pending));
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(CallError::Rpc(e))) => Err(e.message),
        Ok(Err(CallError::Closed)) => Err("exited".to_string()),
        Err(_) => Err(format!("did not answer {method}")),
    }
}

fn params<T: serde::de::DeserializeOwned>(params: Value, method: &str) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::invalid_params(format!("{method}: {e}")))
}

struct Bridge {
    peer: Peer,
    launch: Arc<dyn Launch>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    processes: Processes,
    exec: Option<McpExec>,
}

impl Bridge {
    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        lock(&self.sessions)
    }

    fn session(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions().get(id).cloned()
    }

    /// The `-c` overrides for `servers`, and their spec files (logging what was left out; the
    /// panel has told the user, `nv_agent_host::mcp::filter_for_codex`).
    fn mcp(
        &self,
        servers: &[agent_client_protocol_schema::v1::McpServer],
    ) -> Result<CodexMcp, RpcError> {
        let mcp = codex_args_in(self.exec.as_ref(), servers)
            .map_err(|e| RpcError::internal(format!("cannot write MCP config: {e}")))?;
        for notice in &mcp.notices {
            tracing::warn!("{notice}");
        }
        Ok(mcp)
    }

    fn request(self: Arc<Self>, method: &str, params_value: Value, responder: Responder) {
        let unknown = || RpcError::invalid_params("unknown session");
        match method {
            "initialize" => {
                let caps = AgentCapabilities::new()
                    .load_session(true)
                    .prompt_capabilities(
                        PromptCapabilities::new().image(true).embedded_context(true),
                    )
                    .mcp_capabilities(McpCapabilities::new().http(true));
                responder.respond(Ok(to_value(
                    &InitializeResponse::new(ProtocolVersion::V1)
                        .agent_capabilities(caps)
                        .agent_info(Implementation::new("Codex", "")),
                )));
            }
            "session/new" => match params::<NewSessionRequest>(params_value, method) {
                Ok(req) => {
                    thread::spawn(move || {
                        let cwd = req.cwd.to_string_lossy().into_owned();
                        let result = self
                            .mcp(&req.mcp_servers)
                            .and_then(|mcp| {
                                self.start(&req.cwd, mcp, "thread/start", json!({"cwd": cwd}))
                            })
                            .map(|(s, modes, config)| {
                                to_value(
                                    &NewSessionResponse::new(s.id.clone())
                                        .modes(modes)
                                        .config_options(config),
                                )
                            });
                        responder.respond(result);
                    });
                }
                Err(e) => responder.respond(Err(e)),
            },
            "session/load" => match params::<LoadSessionRequest>(params_value, method) {
                Ok(req) => {
                    thread::spawn(move || {
                        let resume = json!({
                            "threadId": req.session_id.0.as_ref(),
                            "cwd": req.cwd.to_string_lossy(),
                            "excludeTurns": true,
                        });
                        let result = self
                            .mcp(&req.mcp_servers)
                            .and_then(|mcp| self.start(&req.cwd, mcp, "thread/resume", resume))
                            .map(|(_, modes, config)| {
                                to_value(
                                    &LoadSessionResponse::new()
                                        .modes(modes)
                                        .config_options(config),
                                )
                            });
                        responder.respond(result);
                    });
                }
                Err(e) => responder.respond(Err(e)),
            },
            "session/prompt" => match params::<PromptRequest>(params_value, method) {
                Ok(req) => match self.session(&req.session_id.0) {
                    Some(s) => s.prompt(&req.prompt, responder),
                    None => responder.respond(Err(unknown())),
                },
                Err(e) => responder.respond(Err(e)),
            },
            "session/set_mode" => match params::<SetSessionModeRequest>(params_value, method) {
                Ok(req) => match self.session(&req.session_id.0) {
                    Some(s) if MODES.iter().any(|m| m.0 == req.mode_id.0.as_ref()) => {
                        *lock(&s.mode) = Some(req.mode_id.0.to_string());
                        responder.respond(Ok(to_value(&SetSessionModeResponse::new())));
                    }
                    Some(_) => responder.respond(Err(RpcError::invalid_params("unknown mode"))),
                    None => responder.respond(Err(unknown())),
                },
                Err(e) => responder.respond(Err(e)),
            },
            "session/set_config_option" => {
                match params::<SetSessionConfigOptionRequest>(params_value.clone(), method) {
                    Ok(req) => match self.session(&req.session_id.0) {
                        Some(s) if req.config_id.0.as_ref() == "model" => {
                            let value = params_value["value"].as_str().unwrap_or("").to_string();
                            *lock(&s.model_override) = Some(value.clone());
                            let options = s.model_options(&value);
                            responder.respond(Ok(to_value(&SetSessionConfigOptionResponse::new(
                                options,
                            ))));
                        }
                        Some(_) => responder
                            .respond(Err(RpcError::invalid_params("unknown config option"))),
                        None => responder.respond(Err(unknown())),
                    },
                    Err(e) => responder.respond(Err(e)),
                }
            }
            other => responder.respond(Err(RpcError::method_not_found(other))),
        }
    }

    /// Start `codex app-server` in `cwd` with `mcp`'s servers, then open its thread with
    /// `method`. The spec files go with the process: when it fails to start, exits or is
    /// stopped.
    fn start(
        self: &Arc<Self>,
        cwd: &Path,
        mcp: CodexMcp,
        method: &str,
        thread_params: Value,
    ) -> Result<(Arc<Session>, SessionModeState, Vec<SessionConfigOption>), RpcError> {
        let specs = Arc::new(SpecFiles(Mutex::new(mcp.specs)));
        let transport = self
            .launch
            .launch(&mcp.args, cwd)
            .map_err(|e| RpcError::internal(format!("cannot start Codex: {e}")))?;
        let stderr = StderrTail::default();
        stderr.follow(transport.stderr);
        let child = Arc::new(Mutex::new(transport.child));
        let (codex, codex_rx) = Peer::from_streams(transport.reader, transport.writer);
        // Stopped with the app from launch on, not only once the start has succeeded.
        let starting: Arc<dyn Process> = Arc::new(Starting {
            child: child.clone(),
            codex: codex.clone(),
            specs: specs.clone(),
        });
        self.processes.add(Arc::downgrade(&starting));
        // Read Codex from the start: what it sends before answering (notifications) would
        // otherwise fill the peer's bounded event channel and hold back the responses the
        // start waits for. Until the session reads them, they queue here; once it has
        // started, the drain stops (after the next message) and the session reads Codex's
        // bounded channel itself.
        let (early_tx, codex_rx_early) = async_channel::unbounded();
        let started = Arc::new(AtomicBool::new(false));
        let (drained, done) = (codex_rx.clone(), started.clone());
        let _ = thread::Builder::new()
            .name("codex-drain".into())
            .spawn(move || {
                while let Ok(incoming) = drained.recv_blocking() {
                    if early_tx.send_blocking(incoming).is_err() || done.load(Ordering::SeqCst) {
                        break;
                    }
                }
            });
        let fail = |what: String| {
            // Kill and reap: nothing else will wait for this process.
            if let Some(c) = lock(&child).as_mut() {
                c.kill_and_wait();
            }
            stderr.settle(Duration::from_millis(500));
            RpcError::internal(failure(&stderr, &what))
        };
        let client_info = json!({"clientInfo": {"name": "notvscode", "title": "notvscode", "version": env!("CARGO_PKG_VERSION")}});
        if let Err(e) = call(&codex, "initialize", client_info, START_TIMEOUT) {
            return Err(fail(e));
        }
        codex.notify("initialized", Value::Null);
        let opened = match call(&codex, method, thread_params, START_TIMEOUT) {
            Ok(v) => v,
            Err(e) => return Err(fail(e)),
        };
        let Some(id) = opened["thread"]["id"].as_str().map(str::to_string) else {
            return Err(fail("no thread id".to_string()));
        };
        // The picker lists what the account can use; a failure leaves just the current model.
        let listed = call(&codex, "model/list", json!({}), REQUEST_TIMEOUT).unwrap_or_default();
        let current = opened["model"].as_str().unwrap_or("").to_string();
        let mut models: Vec<(String, String, Option<String>)> = listed["data"]
            .as_array()
            .map(|m| {
                m.iter()
                    .filter(|m| !m["hidden"].as_bool().unwrap_or(false))
                    .filter_map(|m| {
                        let id = m["model"].as_str().or(m["id"].as_str())?.to_string();
                        let name = m["displayName"].as_str().unwrap_or(&id).to_string();
                        Some((id, name, m["description"].as_str().map(str::to_string)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !current.is_empty() && !models.iter().any(|m| m.0 == current) {
            models.insert(0, (current.clone(), current.clone(), None));
        }
        let mode = mode_of(&opened["approvalPolicy"], &opened["sandbox"]);
        let session = Arc::new(Session {
            id: id.clone(),
            acp: self.peer.clone(),
            codex,
            child,
            stderr,
            alive: AtomicBool::new(true),
            turn: Mutex::new(Turn::default()),
            models,
            model_override: Mutex::new(None),
            mode: Mutex::new(None),
            items: Mutex::new(HashMap::new()),
            specs,
            reported_mcp_failures: Mutex::new(HashSet::new()),
        });
        self.sessions().insert(id, session.clone());
        let process: Arc<dyn Process> = session.clone();
        self.processes.add(Arc::downgrade(&process));
        started.store(true, Ordering::SeqCst);
        let reader = session.clone();
        let _ = thread::Builder::new()
            .name("codex-events".into())
            .spawn(move || reader.read(codex_rx_early, codex_rx));
        let options = session.model_options(&current);
        Ok((session, modes(mode), options))
    }
}

fn failure(stderr: &StderrTail, what: &str) -> String {
    let tail = stderr.lines(5);
    if tail.is_empty() {
        format!("Codex: {what}")
    } else {
        format!("Codex: {what}\n\n{tail}")
    }
}

#[derive(Default)]
struct Turn {
    responder: Option<Responder>,
    id: Option<String>,
    interrupted: bool,
    /// The last error Codex reported that it will not retry.
    error: Option<String>,
    /// Some text was shown this turn (later messages start a new paragraph).
    spoke: bool,
    /// Items whose text arrived as deltas.
    streamed: HashSet<String>,
}

/// A tool call shown to the client.
struct Item {
    fields: ToolCallUpdateFields,
    output: String,
}

struct Session {
    id: String,
    acp: Peer,
    codex: Peer,
    child: Arc<Mutex<Option<nv_process::GroupChild>>>,
    stderr: StderrTail,
    alive: AtomicBool,
    turn: Mutex<Turn>,
    models: Vec<(String, String, Option<String>)>,
    /// Set by the client; sent with the next turn.
    model_override: Mutex<Option<String>>,
    mode: Mutex<Option<String>>,
    items: Mutex<HashMap<String, Item>>,
    specs: Arc<SpecFiles>,
    /// MCP server names whose startup failure has already been surfaced to the user.
    reported_mcp_failures: Mutex<HashSet<String>>,
}

/// Must match `nv_acp::method::BRIDGE_NOTICE`.
const BRIDGE_NOTICE: &str = "notvscode/notice";

/// A Codex process's MCP spec files, removed (synchronously) once it stops or exits.
struct SpecFiles(Mutex<Vec<McpSpecFile>>);

impl SpecFiles {
    fn remove(&self) {
        lock(&self.0).clear();
    }
}

fn chunk(text: &str) -> ContentChunk {
    ContentChunk::new(ContentBlock::from(text.to_string()))
}

impl Session {
    fn update(&self, update: SessionUpdate) {
        notify(&self.acp, &self.id, update);
    }

    /// Surface an MCP server startup failure reported by Codex to the user (once per server).
    fn report_mcp_failure(&self, server: &str, error: Option<&str>) {
        if server.is_empty() || !lock(&self.reported_mcp_failures).insert(server.to_string()) {
            return;
        }
        let message = match error.map(str::trim).filter(|e| !e.is_empty()) {
            Some(err) => format!("MCP server '{server}' failed to start: {err}"),
            None => format!("MCP server '{server}' failed to start."),
        };
        tracing::warn!("{message}");
        self.acp
            .notify(BRIDGE_NOTICE, json!({ "message": message }));
    }

    fn say(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        lock(&self.turn).spoke = true;
        self.update(SessionUpdate::AgentMessageChunk(chunk(text)));
    }

    fn model_options(&self, current: &str) -> Vec<SessionConfigOption> {
        if self.models.is_empty() {
            return Vec::new();
        }
        let options: Vec<SessionConfigSelectOption> = self
            .models
            .iter()
            .map(|(value, name, description)| {
                SessionConfigSelectOption::new(value.clone(), name.clone())
                    .description(description.clone())
            })
            .collect();
        vec![
            SessionConfigOption::select("model", "Model", current.to_string(), options)
                .category(SessionConfigOptionCategory::Model),
        ]
    }

    fn end_turn(&self, result: Result<StopReason, RpcError>) {
        let responder = {
            let mut turn = lock(&self.turn);
            let r = turn.responder.take();
            *turn = Turn::default();
            r
        };
        if let Some(r) = responder {
            r.respond(result.map(|stop| to_value(&PromptResponse::new(stop))));
        }
    }

    fn prompt(self: &Arc<Self>, prompt: &[ContentBlock], responder: Responder) {
        if !self.alive.load(Ordering::SeqCst) {
            responder.respond(Err(RpcError::internal(failure(
                &self.stderr,
                "the process exited",
            ))));
            return;
        }
        {
            let mut turn = lock(&self.turn);
            if turn.responder.is_some() {
                drop(turn);
                responder.respond(Err(RpcError::internal("a turn is already running")));
                return;
            }
            *turn = Turn {
                responder: Some(responder),
                ..Turn::default()
            };
        }
        let mut params = json!({
            "threadId": self.id,
            "input": prompt.iter().filter_map(user_input).collect::<Vec<_>>(),
        });
        if let Some(model) = lock(&self.model_override).clone() {
            params["model"] = json!(model);
        }
        if let Some(mode) = lock(&self.mode).clone()
            && let Some((_, _, approval, sandbox)) = MODES.iter().find(|m| m.0 == mode)
        {
            params["approvalPolicy"] = json!(approval);
            params["sandboxPolicy"] = json!({"type": sandbox});
        }
        let s = self.clone();
        thread::spawn(
            move || match call(&s.codex, "turn/start", params, REQUEST_TIMEOUT) {
                Ok(started) => {
                    let interrupted = {
                        let mut turn = lock(&s.turn);
                        if turn.responder.is_none() {
                            return;
                        }
                        turn.id = started["turn"]["id"].as_str().map(str::to_string);
                        turn.interrupted
                    };
                    if interrupted {
                        s.send_interrupt();
                    }
                }
                Err(e) => s.end_turn(Err(RpcError::internal(e))),
            },
        );
    }

    fn interrupt(self: &Arc<Self>) {
        {
            let mut turn = lock(&self.turn);
            if turn.responder.is_none() {
                return;
            }
            turn.interrupted = true;
            // Not started yet: interrupted once `turn/start` answers.
            if turn.id.is_none() {
                return;
            }
        }
        self.send_interrupt();
    }

    fn send_interrupt(self: &Arc<Self>) {
        let Some(turn_id) = lock(&self.turn).id.clone() else {
            return;
        };
        let s = self.clone();
        thread::spawn(move || {
            let params = json!({"threadId": s.id, "turnId": turn_id});
            if let Err(e) = call(&s.codex, "turn/interrupt", params, REQUEST_TIMEOUT) {
                tracing::warn!("codex interrupt: {e}");
            }
        });
    }

    /// Close stdin (the app server exits on EOF), then kill it if it is still running soon after.
    fn close(self: &Arc<Self>) {
        self.specs.remove();
        self.codex.shutdown();
        let s = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            if let Some(c) = lock(&s.child).as_mut() {
                c.kill();
            }
        });
    }

    /// Handle what Codex sends: what the drain kept during the start (`early`, which closes
    /// when the drain stops), then the rest from Codex's own channel.
    fn read(
        self: Arc<Self>,
        early: async_channel::Receiver<Incoming>,
        rx: async_channel::Receiver<Incoming>,
    ) {
        let all = std::iter::from_fn(|| early.recv_blocking().ok())
            .chain(std::iter::from_fn(|| rx.recv_blocking().ok()));
        for incoming in all {
            match incoming {
                Incoming::Notification { method, params } => self.notification(&method, &params),
                Incoming::Request {
                    method,
                    params,
                    responder,
                } => {
                    let s = self.clone();
                    // The answer can take as long as the user needs; keep reading meanwhile.
                    thread::spawn(move || s.approval(&method, &params, responder));
                }
                Incoming::Response { .. } => {}
                Incoming::Closed(_) => break,
            }
        }
        self.alive.store(false, Ordering::SeqCst);
        self.specs.remove();
        self.stderr.settle(Duration::from_millis(500));
        let status = exit_status(&self.child);
        let what = match status.and_then(|s| s.code()) {
            Some(code) => format!("exited with code {code}"),
            None => "exited".to_string(),
        };
        self.end_turn(Err(RpcError::internal(failure(&self.stderr, &what))));
    }

    fn notification(&self, method: &str, p: &Value) {
        let text = |k: &str| p[k].as_str().unwrap_or("");
        match method {
            "item/agentMessage/delta" => {
                lock(&self.turn).streamed.insert(text("itemId").to_string());
                self.say(text("delta"));
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                lock(&self.turn).streamed.insert(text("itemId").to_string());
                if !text("delta").is_empty() {
                    self.update(SessionUpdate::AgentThoughtChunk(chunk(text("delta"))));
                }
            }
            "item/commandExecution/outputDelta" => {
                let id = text("itemId");
                let output = {
                    let mut items = lock(&self.items);
                    let Some(item) = items.get_mut(id) else {
                        return;
                    };
                    item.output.push_str(text("delta"));
                    let cut = item.output.len() - tail(&item.output, OUTPUT_LIMIT).len();
                    item.output.drain(..cut);
                    item.output.clone()
                };
                self.update(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    id.to_string(),
                    ToolCallUpdateFields::new().content(vec![output_content(&output)]),
                )));
            }
            "item/started" => self.item_started(&p["item"]),
            "item/completed" => self.item_completed(&p["item"]),
            "turn/plan/updated" => {
                if let Some(plan) = plan(&p["plan"]) {
                    self.update(SessionUpdate::Plan(plan));
                }
            }
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                if let (Some(used), Some(size)) = (
                    usage["last"]["totalTokens"].as_u64(),
                    usage["modelContextWindow"].as_u64(),
                ) {
                    self.update(SessionUpdate::UsageUpdate(UsageUpdate::new(used, size)));
                }
            }
            "mcpServer/startupStatus/updated" => {
                let failed = p["status"].as_str() == Some("failed")
                    || p["status"]["state"].as_str() == Some("failed");
                if failed {
                    let server = p["name"]
                        .as_str()
                        .or_else(|| p["server"].as_str())
                        .unwrap_or("");
                    let error = p["error"]
                        .as_str()
                        .or_else(|| p["status"]["error"].as_str());
                    self.report_mcp_failure(server, error);
                }
            }
            "codex/event/mcp_startup_update" => {
                let msg = &p["msg"];
                if msg["status"]["state"].as_str() == Some("failed") {
                    let server = msg["server"]
                        .as_str()
                        .or_else(|| msg["name"].as_str())
                        .unwrap_or("");
                    let error = msg["status"]["error"].as_str();
                    self.report_mcp_failure(server, error);
                }
            }
            "codex/event/mcp_startup_complete" => {
                if let Some(failed) = p["msg"]["failed"].as_array() {
                    for entry in failed {
                        let server = entry["name"]
                            .as_str()
                            .or_else(|| entry["server"].as_str())
                            .unwrap_or("");
                        let error = entry["error"].as_str();
                        self.report_mcp_failure(server, error);
                    }
                }
            }
            "error" if !p["willRetry"].as_bool().unwrap_or(false) => {
                if let Some(message) = p["error"]["message"].as_str() {
                    lock(&self.turn).error = Some(plain_error(message));
                }
            }
            "turn/completed" => {
                let turn = &p["turn"];
                let (interrupted, error) = {
                    let t = lock(&self.turn);
                    (t.interrupted, t.error.clone())
                };
                let result = match turn["status"].as_str() {
                    Some("interrupted") => Ok(StopReason::Cancelled),
                    _ if interrupted => Ok(StopReason::Cancelled),
                    Some("failed") => Err(RpcError::internal(
                        turn["error"]["message"]
                            .as_str()
                            .map(plain_error)
                            .or(error)
                            .unwrap_or_else(|| "Codex could not finish the turn".to_string()),
                    )),
                    _ => Ok(StopReason::EndTurn),
                };
                self.end_turn(result);
            }
            _ => {}
        }
    }

    fn item_started(&self, item: &Value) {
        let Some(id) = item["id"].as_str() else {
            return;
        };
        if item["type"] == "agentMessage" && lock(&self.turn).spoke {
            self.say("\n\n");
        }
        let Some((title, kind, fields)) = tool_fields(item) else {
            return;
        };
        lock(&self.items).insert(
            id.to_string(),
            Item {
                fields: fields.clone(),
                output: String::new(),
            },
        );
        let mut call = ToolCall::new(id.to_string(), title)
            .kind(kind)
            .status(ToolCallStatus::InProgress);
        if let Some(raw) = fields.raw_input {
            call = call.raw_input(raw);
        }
        if let Some(locations) = fields.locations {
            call = call.locations(locations);
        }
        if let Some(content) = fields.content {
            call = call.content(content);
        }
        self.update(SessionUpdate::ToolCall(call));
    }

    fn item_completed(&self, item: &Value) {
        let Some(id) = item["id"].as_str() else {
            return;
        };
        let streamed = lock(&self.turn).streamed.contains(id);
        match item["type"].as_str() {
            Some("agentMessage") if !streamed => {
                if let Some(text) = item["text"].as_str() {
                    self.say(text);
                }
            }
            Some("reasoning") if !streamed => {
                let summary = item["summary"]
                    .as_array()
                    .map(|s| {
                        s.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n\n")
                    })
                    .unwrap_or_default();
                if !summary.is_empty() {
                    self.update(SessionUpdate::AgentThoughtChunk(chunk(&summary)));
                }
            }
            _ => {
                if lock(&self.items).remove(id).is_none() {
                    return;
                }
                let failed = match item["status"].as_str() {
                    Some("failed" | "declined") => true,
                    _ => item["exitCode"].as_i64().is_some_and(|c| c != 0),
                };
                let mut fields = ToolCallUpdateFields::new().status(if failed {
                    ToolCallStatus::Failed
                } else {
                    ToolCallStatus::Completed
                });
                if let Some(output) = item["aggregatedOutput"].as_str() {
                    fields = fields.content(vec![output_content(tail(output, OUTPUT_LIMIT))]);
                }
                self.update(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    id.to_string(),
                    fields,
                )));
            }
        }
    }

    fn approval(&self, method: &str, p: &Value, responder: Responder) {
        // (tool call id, what to show, the answers for allow / always / reject / cancel)
        let (id, fields, answers) = match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                let id = p["itemId"].as_str().unwrap_or("").to_string();
                let known = lock(&self.items).get(&id).map(|i| i.fields.clone());
                let fields = known.unwrap_or_else(|| {
                    let command = p["command"].as_str().unwrap_or("command");
                    ToolCallUpdateFields::new()
                        .title(format!("`{command}`"))
                        .kind(ToolKind::Execute)
                });
                (
                    id,
                    fields,
                    ["accept", "acceptForSession", "decline", "cancel"],
                )
            }
            "execCommandApproval" | "applyPatchApproval" => {
                let id = p["callId"].as_str().unwrap_or("").to_string();
                let fields = match p["command"].as_array() {
                    Some(argv) => {
                        let argv: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
                        ToolCallUpdateFields::new()
                            .title(format!("`{}`", display_command(&argv.join(" "), None)))
                            .kind(ToolKind::Execute)
                    }
                    None => ToolCallUpdateFields::new()
                        .title("Edit files")
                        .kind(ToolKind::Edit),
                };
                (
                    id,
                    fields,
                    ["approved", "approved_for_session", "denied", "abort"],
                )
            }
            other => {
                responder.respond(Err(RpcError::method_not_found(other)));
                return;
            }
        };
        let decision = ask_permission(&self.acp, &self.id, ToolCallUpdate::new(id, fields));
        let answer = match decision {
            Decision::Allow => answers[0],
            Decision::AllowAlways => answers[1],
            Decision::Reject => answers[2],
            Decision::Cancelled => answers[3],
        };
        responder.respond(Ok(json!({"decision": answer})));
    }
}

/// Codex passes some API errors on as the response body; the message inside is what to show.
pub fn plain_error(message: &str) -> String {
    serde_json::from_str::<Value>(message)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| message.to_string())
}

fn output_content(output: &str) -> ToolCallContent {
    ToolCallContent::from(ContentBlock::from(format!(
        "```\n{}\n```",
        output.trim_end()
    )))
}

/// The command as the user would type it: Codex runs commands through `<shell> -lc '...'`.
pub fn display_command(command: &str, actions: Option<&Value>) -> String {
    if let Some(inner) = actions
        .and_then(Value::as_array)
        .filter(|a| a.len() == 1)
        .and_then(|a| a[0]["command"].as_str())
    {
        return inner.to_string();
    }
    for shell in ["/bin/zsh -lc ", "/bin/bash -lc ", "bash -lc ", "zsh -lc "] {
        if let Some(rest) = command.strip_prefix(shell) {
            return rest
                .strip_prefix('\'')
                .and_then(|r| r.strip_suffix('\''))
                .unwrap_or(rest)
                .to_string();
        }
    }
    command.to_string()
}

/// A Codex tool item as a tool call: (title, kind, fields to repeat in approvals).
fn tool_fields(item: &Value) -> Option<(String, ToolKind, ToolCallUpdateFields)> {
    let (title, kind, raw, locations, content) = match item["type"].as_str()? {
        "commandExecution" => {
            let actions = &item["commandActions"];
            let command = display_command(item["command"].as_str().unwrap_or(""), Some(actions));
            let kind = match actions[0]["type"].as_str() {
                Some("read") if actions.as_array().is_some_and(|a| a.len() == 1) => ToolKind::Read,
                Some("search" | "listFiles") => ToolKind::Search,
                _ => ToolKind::Execute,
            };
            let raw = json!({"command": command, "cwd": item["cwd"]});
            (format!("`{command}`"), kind, raw, Vec::new(), Vec::new())
        }
        "fileChange" => {
            let changes = item["changes"].as_array().cloned().unwrap_or_default();
            let paths: Vec<&str> = changes.iter().filter_map(|c| c["path"].as_str()).collect();
            let title = match paths[..] {
                [one] => format!("Edit {one}"),
                _ => format!("Edit {} files", paths.len()),
            };
            let content = changes
                .iter()
                .filter_map(|c| {
                    let path = c["path"].as_str()?;
                    let diff = c["diff"].as_str().unwrap_or("");
                    Some(match c["kind"]["type"].as_str() {
                        Some("add") => ToolCallContent::Diff(Diff::new(path, diff)),
                        _ => ToolCallContent::from(ContentBlock::from(format!(
                            "```diff\n{}\n```",
                            diff.trim_end()
                        ))),
                    })
                })
                .collect();
            let locations = paths.iter().map(|p| ToolCallLocation::new(*p)).collect();
            (
                title,
                ToolKind::Edit,
                json!({"changes": changes}),
                locations,
                content,
            )
        }
        "mcpToolCall" => {
            let title = format!(
                "{}: {}",
                item["server"].as_str().unwrap_or("mcp"),
                item["tool"].as_str().unwrap_or("tool")
            );
            (
                title,
                ToolKind::Other,
                item["arguments"].clone(),
                Vec::new(),
                Vec::new(),
            )
        }
        "webSearch" => {
            let query = item["query"].as_str().unwrap_or("");
            (
                format!("Search {query}"),
                ToolKind::Fetch,
                json!({"query": query}),
                Vec::new(),
                Vec::new(),
            )
        }
        _ => return None,
    };
    let fields = ToolCallUpdateFields::new()
        .title(title.clone())
        .kind(kind)
        .raw_input(raw)
        .locations(locations)
        .content(content);
    Some((title, kind, fields))
}

fn plan(steps: &Value) -> Option<Plan> {
    let entries = steps
        .as_array()?
        .iter()
        .filter_map(|s| {
            let status = match s["status"].as_str()? {
                "completed" => PlanEntryStatus::Completed,
                "inProgress" => PlanEntryStatus::InProgress,
                _ => PlanEntryStatus::Pending,
            };
            Some(PlanEntry::new(
                s["step"].as_str()?,
                PlanEntryPriority::Medium,
                status,
            ))
        })
        .collect();
    Some(Plan::new(entries))
}

/// A prompt block as Codex input; resources are inlined as text.
fn user_input(block: &ContentBlock) -> Option<Value> {
    Some(match block {
        ContentBlock::Text(t) if t.text.trim().is_empty() => return None,
        ContentBlock::Text(t) => json!({"type": "text", "text": t.text}),
        ContentBlock::Image(i) => json!({
            "type": "image",
            "url": format!("data:{};base64,{}", i.mime_type, i.data),
        }),
        ContentBlock::ResourceLink(l) => {
            json!({"type": "text", "text": format!("@{}", crate::file_uri_path(&l.uri))})
        }
        ContentBlock::Resource(r) => match &r.resource {
            EmbeddedResourceResource::TextResourceContents(t) => json!({
                "type": "text",
                "text": format!("<context ref=\"{}\">\n{}\n</context>", t.uri, t.text),
            }),
            _ => return None,
        },
        _ => return None,
    })
}

impl Process for Session {
    fn close_input(&self) -> bool {
        self.specs.remove();
        self.codex.shutdown();
        true
    }

    fn child(&self) -> &Mutex<Option<nv_process::GroupChild>> {
        &self.child
    }
}

/// A Codex being started, before its session exists: stopped with the app as one.
struct Starting {
    child: Arc<Mutex<Option<nv_process::GroupChild>>>,
    codex: Peer,
    specs: Arc<SpecFiles>,
}

impl Process for Starting {
    fn close_input(&self) -> bool {
        self.specs.remove();
        self.codex.shutdown();
        true
    }

    fn child(&self) -> &Mutex<Option<nv_process::GroupChild>> {
        &self.child
    }
}
