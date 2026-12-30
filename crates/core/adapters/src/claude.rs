//! Claude Code over ACP. Each ACP session is one `claude -p` process in stream-json mode:
//! prompts go to its stdin as user messages, its stdout (partial messages included) becomes
//! `session/update`s, and its permission prompts (`--permission-prompt-tool stdio`, the
//! `can_use_tool` control request) become `session/request_permission`. Claude Code edits
//! files itself; the agent host reviews them through git like any agent that does.
use crate::{
    launch::{Launch, Transport},
    mcp_args::{
        McpConfigFile, sweep_stale_configs, sweep_stale_configs_in, write_claude_config,
        write_claude_config_in,
    },
    server::{
        Bridged, Decision, Process, Processes, StderrTail, ask_permission, exit_status, notify,
        spawn_server, to_value,
    },
};
use agent_client_protocol_schema::{
    ProtocolVersion,
    v1::{
        AgentCapabilities, AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate,
        ContentBlock, ContentChunk, Diff, EmbeddedResourceResource, Implementation,
        InitializeResponse, LoadSessionRequest, LoadSessionResponse, McpCapabilities,
        NewSessionRequest, NewSessionResponse, Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus,
        PromptCapabilities, PromptRequest, PromptResponse, SessionConfigOption,
        SessionConfigOptionCategory, SessionConfigSelectOption, SessionMode, SessionModeState,
        SessionUpdate, SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
        SetSessionModeRequest, SetSessionModeResponse, StopReason, ToolCall, ToolCallContent,
        ToolCallLocation, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
        UnstructuredCommandInput, UsageUpdate,
    },
};
use nv_jsonrpc::{Incoming, LineRead, Peer, Responder, RpcError};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufReader, PipeReader, PipeWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

/// How long Claude Code may take to start (hooks and MCP servers run first).
pub const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a control request (mode, model, interrupt) may take.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(20);

/// The arguments that put `claude` in the mode this bridge drives.
pub fn base_args() -> Vec<String> {
    [
        "-p",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Claude Code's permission modes, as ACP session modes.
pub fn modes(current: &str) -> SessionModeState {
    let modes = [
        ("default", "Always Ask"),
        ("acceptEdits", "Accept Edits"),
        ("plan", "Plan Mode"),
        ("bypassPermissions", "Bypass Permissions"),
    ]
    .iter()
    .map(|(id, name)| SessionMode::new(*id, *name))
    .collect();
    SessionModeState::new(current.to_string(), modes)
}

/// Start the bridge; hand the returned pipes to `Peer::from_streams`.
pub fn bridge(launch: Arc<dyn Launch>) -> std::io::Result<(PipeReader, PipeWriter)> {
    start(launch).map(|b| (b.reader, b.writer))
}

/// [`bridge`], with the Claude Code processes it starts, for the client to stop on quit.
pub fn start(launch: Arc<dyn Launch>) -> std::io::Result<Bridged> {
    start_in(launch, None)
}

/// [`start`], storing `--mcp-config` files in `config_dir` when `Some` (tests inject a
/// tempdir so they never write into `gate-home` or `~/Library`).
pub fn start_in(launch: Arc<dyn Launch>, config_dir: Option<PathBuf>) -> std::io::Result<Bridged> {
    match &config_dir {
        Some(dir) => {
            sweep_stale_configs_in(dir);
        }
        None => {
            sweep_stale_configs();
        }
    }
    let processes = Processes::default();
    let stop = Arc::new(processes.clone());
    let (reader, writer) = spawn_server("claude-bridge", move |peer, rx| {
        let bridge = Arc::new(Bridge {
            peer,
            launch,
            sessions: Mutex::new(HashMap::new()),
            processes,
            config_dir,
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

struct Bridge {
    peer: Peer,
    launch: Arc<dyn Launch>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    processes: Processes,
    config_dir: Option<PathBuf>,
}

fn params<T: serde::de::DeserializeOwned>(params: Value, method: &str) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::invalid_params(format!("{method}: {e}")))
}

impl Bridge {
    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn session(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions().get(id).cloned()
    }

    fn write_mcp_config(
        &self,
        servers: &[agent_client_protocol_schema::v1::McpServer],
    ) -> std::io::Result<Option<McpConfigFile>> {
        match &self.config_dir {
            Some(dir) => write_claude_config_in(dir, servers),
            None => write_claude_config(servers),
        }
    }

    fn request(self: Arc<Self>, method: &str, params_value: Value, responder: Responder) {
        match method {
            "initialize" => {
                let caps = AgentCapabilities::new()
                    .load_session(true)
                    .prompt_capabilities(
                        PromptCapabilities::new().image(true).embedded_context(true),
                    )
                    .mcp_capabilities(McpCapabilities::new().http(true).sse(true));
                responder.respond(Ok(to_value(
                    &InitializeResponse::new(ProtocolVersion::V1)
                        .agent_capabilities(caps)
                        .agent_info(Implementation::new("Claude Code", "")),
                )));
            }
            "session/new" => match params::<NewSessionRequest>(params_value, method) {
                Ok(req) => {
                    let id = uuid::Uuid::new_v4().to_string();
                    let mut args = vec!["--session-id".to_string(), id.clone()];
                    thread::spawn(move || {
                        let mcp_file = match self.write_mcp_config(&req.mcp_servers) {
                            Ok(f) => f,
                            Err(e) => {
                                responder.respond(Err(RpcError::internal(format!(
                                    "cannot write MCP config: {e}"
                                ))));
                                return;
                            }
                        };
                        if let Some(f) = &mcp_file {
                            match f.claude_args() {
                                Ok(extra) => args.extend(extra),
                                Err(e) => {
                                    responder.respond(Err(RpcError::internal(format!(
                                        "cannot pass --mcp-config to Claude Code: {e}"
                                    ))));
                                    return;
                                }
                            }
                        }
                        let result =
                            self.start(&id, &args, &req.cwd, mcp_file)
                                .map(|(modes, config)| {
                                    to_value(
                                        &NewSessionResponse::new(id.clone())
                                            .modes(modes)
                                            .config_options(config),
                                    )
                                });
                        responder.respond(result);
                        self.send_commands(&id);
                    });
                }
                Err(e) => responder.respond(Err(e)),
            },
            "session/load" => match params::<LoadSessionRequest>(params_value, method) {
                Ok(req) => {
                    let id = req.session_id.0.to_string();
                    let mut args = vec!["--resume".to_string(), id.clone()];
                    thread::spawn(move || {
                        let mcp_file = match self.write_mcp_config(&req.mcp_servers) {
                            Ok(f) => f,
                            Err(e) => {
                                responder.respond(Err(RpcError::internal(format!(
                                    "cannot write MCP config: {e}"
                                ))));
                                return;
                            }
                        };
                        if let Some(f) = &mcp_file {
                            match f.claude_args() {
                                Ok(extra) => args.extend(extra),
                                Err(e) => {
                                    responder.respond(Err(RpcError::internal(format!(
                                        "cannot pass --mcp-config to Claude Code: {e}"
                                    ))));
                                    return;
                                }
                            }
                        }
                        let result =
                            self.start(&id, &args, &req.cwd, mcp_file)
                                .map(|(modes, config)| {
                                    to_value(
                                        &LoadSessionResponse::new()
                                            .modes(modes)
                                            .config_options(config),
                                    )
                                });
                        responder.respond(result);
                        self.send_commands(&id);
                    });
                }
                Err(e) => responder.respond(Err(e)),
            },
            "session/prompt" => match params::<PromptRequest>(params_value, method) {
                Ok(req) => match self.session(&req.session_id.0) {
                    Some(s) => s.prompt(&req.prompt, responder),
                    None => responder.respond(Err(RpcError::invalid_params("unknown session"))),
                },
                Err(e) => responder.respond(Err(e)),
            },
            "session/set_mode" => match params::<SetSessionModeRequest>(params_value, method) {
                Ok(req) => match self.session(&req.session_id.0) {
                    Some(s) => {
                        thread::spawn(move || {
                            let r = s.control(json!({
                                "subtype": "set_permission_mode",
                                "mode": req.mode_id.0.as_ref(),
                            }));
                            responder.respond(r.map(|_| to_value(&SetSessionModeResponse::new())));
                        });
                    }
                    None => responder.respond(Err(RpcError::invalid_params("unknown session"))),
                },
                Err(e) => responder.respond(Err(e)),
            },
            "session/set_config_option" => {
                match params::<SetSessionConfigOptionRequest>(params_value.clone(), method) {
                    Ok(req) => match self.session(&req.session_id.0) {
                        Some(s) if req.config_id.0.as_ref() == "model" => {
                            let value = params_value["value"].as_str().unwrap_or("").to_string();
                            thread::spawn(move || {
                                let r = s.control(json!({"subtype": "set_model", "model": value}));
                                let options = s.set_current_model(&value);
                                responder.respond(r.map(|_| {
                                    to_value(&SetSessionConfigOptionResponse::new(options))
                                }));
                            });
                        }
                        Some(_) => responder
                            .respond(Err(RpcError::invalid_params("unknown config option"))),
                        None => responder.respond(Err(RpcError::invalid_params("unknown session"))),
                    },
                    Err(e) => responder.respond(Err(e)),
                }
            }
            other => responder.respond(Err(RpcError::method_not_found(other))),
        }
    }

    /// Start `claude` for session `id` and wait for its `initialize` answer.
    fn start(
        self: &Arc<Self>,
        id: &str,
        args: &[String],
        cwd: &Path,
        mcp_config: Option<McpConfigFile>,
    ) -> Result<(SessionModeState, Vec<SessionConfigOption>), RpcError> {
        let mut all = base_args();
        all.extend_from_slice(args);
        let transport = self
            .launch
            .launch(&all, cwd)
            .map_err(|e| RpcError::internal(format!("cannot start Claude Code: {e}")))?;
        let session = Session::new(id, self.peer.clone(), transport, mcp_config);
        let process: Arc<dyn Process> = session.clone();
        self.processes.add(Arc::downgrade(&process));
        // Loading a session that is already open replaces it: the old process is closed, not
        // orphaned.
        if let Some(old) = self.sessions().insert(id.to_string(), session.clone()) {
            old.close();
        }
        let init = session
            .control_with_timeout(json!({"subtype": "initialize"}), START_TIMEOUT)
            .map_err(|e| {
                session.remove_mcp_config();
                session.kill();
                self.sessions().remove(id);
                RpcError::internal(session.failure(&e))
            })?;
        let mode = init["current_permission_mode"]
            .as_str()
            .unwrap_or("default")
            .to_string();
        let models: Vec<(String, String, Option<String>)> = init["models"]
            .as_array()
            .map(|m| {
                m.iter()
                    .filter_map(|m| {
                        Some((
                            m["value"].as_str()?.to_string(),
                            m["displayName"].as_str().unwrap_or("").to_string(),
                            m["description"].as_str().map(str::to_string),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let commands: Vec<AvailableCommand> = init["commands"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter_map(|c| {
                        // `argumentHint` ("<instructions>") is ACP's unstructured input hint
                        // (pre-audit T16-03).
                        let hint = c["argumentHint"]
                            .as_str()
                            .filter(|h| !h.trim().is_empty())
                            .map(|h| {
                                AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(
                                    h,
                                ))
                            });
                        Some(
                            AvailableCommand::new(
                                c["name"].as_str()?,
                                c["description"].as_str().unwrap_or(""),
                            )
                            .input(hint),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        *session.commands.lock().unwrap_or_else(|p| p.into_inner()) = commands;
        *session.models.lock().unwrap_or_else(|p| p.into_inner()) = models;
        let current = session
            .models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .first()
            .map(|m| m.0.clone())
            .unwrap_or_default();
        Ok((modes(&mode), session.set_current_model(&current)))
    }

    fn send_commands(&self, id: &str) {
        if let Some(s) = self.session(id) {
            let commands = s.commands.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if !commands.is_empty() {
                notify(
                    &self.peer,
                    id,
                    SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(commands)),
                );
            }
        }
    }
}

/// One `claude` process.
struct Session {
    id: String,
    peer: Peer,
    stdin: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Option<nv_process::GroupChild>>,
    stderr: StderrTail,
    turn: Mutex<Option<Responder>>,
    interrupted: AtomicBool,
    alive: AtomicBool,
    /// Replaced by a reload of the same session: what it still says goes nowhere.
    closed: AtomicBool,
    controls: Mutex<HashMap<String, mpsc::Sender<Result<Value, String>>>>,
    next_control: AtomicU64,
    /// Tool calls announced to the client, by tool use id: (tool name, input).
    tools: Mutex<HashMap<String, (String, Value)>>,
    commands: Mutex<Vec<AvailableCommand>>,
    models: Mutex<Vec<(String, String, Option<String>)>>,
    mcp_config: Mutex<Option<McpConfigFile>>,
}

fn chunk(text: &str) -> ContentChunk {
    ContentChunk::new(ContentBlock::from(text.to_string()))
}

impl Session {
    fn new(
        id: &str,
        peer: Peer,
        transport: Transport,
        mcp_config: Option<McpConfigFile>,
    ) -> Arc<Session> {
        let session = Arc::new(Session {
            id: id.to_string(),
            peer,
            stdin: Mutex::new(transport.writer),
            child: Mutex::new(transport.child),
            stderr: StderrTail::default(),
            turn: Mutex::new(None),
            interrupted: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            controls: Mutex::new(HashMap::new()),
            next_control: AtomicU64::new(0),
            tools: Mutex::new(HashMap::new()),
            commands: Mutex::new(Vec::new()),
            models: Mutex::new(Vec::new()),
            mcp_config: Mutex::new(mcp_config),
        });
        session.stderr.follow(transport.stderr);
        let reader = session.clone();
        let stdout = transport.reader;
        let _ = thread::Builder::new()
            .name("claude-stdout".into())
            .spawn(move || reader.read(stdout));
        session
    }

    /// Explicitly unlink the `0600` `--mcp-config` file now without waiting for the last
    /// `Arc<Session>` (2 s kill timer / stdout reader) to drop.
    fn remove_mcp_config(&self) {
        self.mcp_config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
    }

    fn write(&self, message: &Value) -> Result<(), String> {
        let mut line = message.to_string();
        line.push('\n');
        let mut stdin = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.flush())
            .map_err(|e| e.to_string())
    }

    fn control(&self, request: Value) -> Result<Value, RpcError> {
        self.control_with_timeout(request, CONTROL_TIMEOUT)
            .map_err(RpcError::internal)
    }

    fn control_with_timeout(&self, request: Value, timeout: Duration) -> Result<Value, String> {
        let id = format!("nv-{}", self.next_control.fetch_add(1, Ordering::SeqCst));
        let (tx, rx) = mpsc::channel();
        self.controls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id.clone(), tx);
        if let Err(e) =
            self.write(&json!({"type": "control_request", "request_id": id, "request": request}))
        {
            // It has exited, or is about to: the reader reports how once stdout closes.
            return rx.recv_timeout(Duration::from_secs(2)).unwrap_or(Err(e));
        }
        let answer = rx.recv_timeout(timeout);
        if answer.is_err() {
            // Nothing will read a late answer.
            self.controls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&id);
        }
        answer.map_err(|_| "Claude Code did not answer".to_string())?
    }

    /// Why the process failed, with the end of its stderr.
    fn failure(&self, what: &str) -> String {
        let tail = self.stderr.lines(5);
        if tail.is_empty() {
            format!("Claude Code: {what}")
        } else {
            format!("Claude Code: {what}\n\n{tail}")
        }
    }

    fn set_current_model(&self, current: &str) -> Vec<SessionConfigOption> {
        let models = self.models.lock().unwrap_or_else(|p| p.into_inner());
        if models.is_empty() {
            return Vec::new();
        }
        let options: Vec<SessionConfigSelectOption> = models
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

    fn prompt(&self, prompt: &[ContentBlock], responder: Responder) {
        if !self.alive.load(Ordering::SeqCst) {
            responder.respond(Err(RpcError::internal(self.failure("the process exited"))));
            return;
        }
        {
            let mut turn = self.turn.lock().unwrap_or_else(|p| p.into_inner());
            if turn.is_some() {
                drop(turn);
                responder.respond(Err(RpcError::internal("a turn is already running")));
                return;
            }
            *turn = Some(responder);
        }
        self.interrupted.store(false, Ordering::SeqCst);
        let content: Vec<Value> = prompt.iter().filter_map(user_content).collect();
        let message = json!({
            "type": "user",
            "message": {"role": "user", "content": content},
            "parent_tool_use_id": null,
            "session_id": self.id,
        });
        // A failed write means it has exited; the reader ends the turn unless it already ran.
        if let Err(e) = self.write(&message)
            && !self.alive.load(Ordering::SeqCst)
            && let Some(r) = self.turn.lock().unwrap_or_else(|p| p.into_inner()).take()
        {
            r.respond(Err(RpcError::internal(self.failure(&e))));
        }
    }

    fn interrupt(self: &Arc<Self>) {
        if self
            .turn
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_none()
        {
            return;
        }
        self.interrupted.store(true, Ordering::SeqCst);
        let s = self.clone();
        thread::spawn(move || {
            if let Err(e) = s.control(json!({"subtype": "interrupt"})) {
                tracing::warn!("claude interrupt: {e}");
            }
        });
    }

    /// Close stdin (Claude Code exits on EOF), then kill its process group if it is still
    /// running soon after. The kill is scheduled first: a write blocked on a wedged Claude holds
    /// the stdin lock.
    fn close(self: &Arc<Self>) {
        // Its session id is the replacement's now: it sends nothing more under it, and a turn
        // it was running ends here.
        self.closed.store(true, Ordering::SeqCst);
        self.remove_mcp_config();
        self.end_turn(Ok(StopReason::Cancelled));
        let s = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(2));
            s.kill();
        });
        *self.stdin.lock().unwrap_or_else(|p| p.into_inner()) = Box::new(std::io::sink());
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

    fn update(&self, update: SessionUpdate) {
        notify(&self.peer, &self.id, update);
    }

    fn end_turn(&self, result: Result<StopReason, RpcError>) {
        if let Some(r) = self.turn.lock().unwrap_or_else(|p| p.into_inner()).take() {
            r.respond(result.map(|stop| to_value(&PromptResponse::new(stop))));
        }
    }

    fn read(self: Arc<Self>, stdout: Box<dyn std::io::Read + Send>) {
        // Read as nv_jsonrpc reads an agent: a line that is not UTF-8 is decoded lossily and
        // one over the cap is skipped, neither taken for Claude exiting.
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        loop {
            let too_long = || {
                tracing::warn!(
                    "claude: skipping a line longer than {} bytes",
                    nv_jsonrpc::MAX_LINE_BYTES
                )
            };
            match nv_jsonrpc::read_line(&mut reader, &mut buf, too_long) {
                Ok(LineRead::Line) => {}
                Ok(LineRead::TooLong) => continue,
                Ok(LineRead::Eof) | Err(_) => break,
            }
            let line = String::from_utf8_lossy(&buf);
            match serde_json::from_str::<Value>(&line) {
                Ok(message) => self.message(&message),
                Err(_) => {
                    tracing::debug!("claude: skipping {} bytes that are not JSON", line.len())
                }
            }
        }
        self.alive.store(false, Ordering::SeqCst);
        self.remove_mcp_config();
        self.stderr.settle(Duration::from_millis(500));
        let status = exit_status(&self.child);
        let what = match status.and_then(|s| s.code()) {
            Some(code) => format!("exited with code {code}"),
            None => "exited".to_string(),
        };
        for (_, tx) in self
            .controls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
        {
            let _ = tx.send(Err(what.clone()));
        }
        self.end_turn(Err(RpcError::internal(self.failure(&what))));
    }

    fn message(self: &Arc<Self>, m: &Value) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        // Subagents' messages carry the tool use that started them; only the main thread of
        // the conversation is shown.
        let nested = !m["parent_tool_use_id"].is_null();
        match m["type"].as_str() {
            Some("stream_event") if !nested => self.stream_event(&m["event"]),
            Some("assistant") if !nested => self.assistant(&m["message"]),
            Some("user") if !nested => self.tool_results(&m["message"]),
            Some("control_request") => self.control_request(m),
            Some("control_response") => {
                let r = &m["response"];
                let id = r["request_id"].as_str().unwrap_or("");
                if let Some(tx) = self
                    .controls
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(id)
                {
                    let result = if r["subtype"] == "success" {
                        Ok(r["response"].clone())
                    } else {
                        Err(r["error"]
                            .as_str()
                            .unwrap_or("control request failed")
                            .to_string())
                    };
                    let _ = tx.send(result);
                }
            }
            Some("result") => self.result(m),
            _ => {}
        }
    }

    fn stream_event(&self, e: &Value) {
        match e["type"].as_str() {
            Some("content_block_delta") => {
                let d = &e["delta"];
                match d["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                            self.update(SessionUpdate::AgentMessageChunk(chunk(t)));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(t) = d["thinking"].as_str().filter(|t| !t.is_empty()) {
                            self.update(SessionUpdate::AgentThoughtChunk(chunk(t)));
                        }
                    }
                    _ => {}
                }
            }
            Some("content_block_start") if e["content_block"]["type"] == "tool_use" => {
                let b = &e["content_block"];
                let (Some(id), Some(name)) = (b["id"].as_str(), b["name"].as_str()) else {
                    return;
                };
                self.tools
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(id.to_string(), (name.to_string(), Value::Null));
                self.update(SessionUpdate::ToolCall(
                    ToolCall::new(id.to_string(), name.to_string())
                        .kind(tool_kind(name))
                        .status(ToolCallStatus::Pending),
                ));
            }
            _ => {}
        }
    }

    /// A complete assistant message: the tool calls' inputs are known now.
    fn assistant(&self, message: &Value) {
        let Some(content) = message["content"].as_array() else {
            return;
        };
        for block in content.iter().filter(|b| b["type"] == "tool_use") {
            let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
                continue;
            };
            let input = &block["input"];
            let announced = self
                .tools
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id.to_string(), (name.to_string(), input.clone()))
                .is_some();
            let fields = tool_fields(name, input);
            if announced {
                self.update(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    id.to_string(),
                    fields,
                )));
            } else {
                self.update(SessionUpdate::ToolCall(
                    ToolCall::new(id.to_string(), tool_title(name, input))
                        .kind(tool_kind(name))
                        .status(ToolCallStatus::Pending)
                        .raw_input(input.clone())
                        .locations(tool_locations(input))
                        .content(tool_content(name, input)),
                ));
            }
            if name == "TodoWrite"
                && let Some(plan) = todo_plan(input)
            {
                self.update(SessionUpdate::Plan(plan));
            }
        }
    }

    fn tool_results(&self, message: &Value) {
        let Some(content) = message["content"].as_array() else {
            return;
        };
        for block in content.iter().filter(|b| b["type"] == "tool_result") {
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            let failed = block["is_error"].as_bool().unwrap_or(false);
            let text = match &block["content"] {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            let name = self
                .tools
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(id)
                .map(|(n, i)| (n.clone(), i.clone()));
            let mut fields = ToolCallUpdateFields::new().status(if failed {
                ToolCallStatus::Failed
            } else {
                ToolCallStatus::Completed
            });
            // Edits keep their diff; other tools show what they returned.
            let keeps_diff = name
                .as_ref()
                .is_some_and(|(n, _)| matches!(n.as_str(), "Write" | "Edit" | "MultiEdit"));
            if (!keeps_diff || failed) && !text.is_empty() {
                fields = fields.content(vec![ToolCallContent::from(ContentBlock::from(text))]);
            }
            self.update(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                id.to_string(),
                fields,
            )));
        }
    }

    fn control_request(self: &Arc<Self>, m: &Value) {
        let request_id = m["request_id"].as_str().unwrap_or("").to_string();
        let req = &m["request"];
        if req["subtype"] != "can_use_tool" {
            let _ = self.write(&json!({
                "type": "control_response",
                "response": {"subtype": "error", "request_id": request_id, "error": "not supported by notvscode"},
            }));
            return;
        }
        let name = req["tool_name"].as_str().unwrap_or("tool").to_string();
        let input = req["input"].clone();
        let suggestions = req["permission_suggestions"].clone();
        let tool_use_id = req["tool_use_id"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| request_id.clone());
        let s = self.clone();
        // The answer can take as long as the user needs; keep reading meanwhile.
        thread::spawn(move || {
            let fields = tool_fields(&name, &input);
            let decision = ask_permission(&s.peer, &s.id, ToolCallUpdate::new(tool_use_id, fields));
            let response = match decision {
                Decision::Allow => json!({"behavior": "allow", "updatedInput": input}),
                Decision::AllowAlways => {
                    let mut r = json!({"behavior": "allow", "updatedInput": input});
                    if suggestions.is_array() {
                        r["updatedPermissions"] = suggestions;
                    }
                    r
                }
                Decision::Reject | Decision::Cancelled => {
                    json!({"behavior": "deny", "message": "The user rejected this action."})
                }
            };
            let _ = s.write(&json!({
                "type": "control_response",
                "response": {"subtype": "success", "request_id": request_id, "response": response},
            }));
        });
    }

    fn result(&self, m: &Value) {
        if let Some(usage) = usage(m) {
            self.update(SessionUpdate::UsageUpdate(usage));
        }
        let interrupted = self.interrupted.swap(false, Ordering::SeqCst);
        let subtype = m["subtype"].as_str().unwrap_or("");
        let result = if interrupted {
            Ok(StopReason::Cancelled)
        } else if subtype == "success" && !m["is_error"].as_bool().unwrap_or(false) {
            Ok(StopReason::EndTurn)
        } else if subtype == "error_max_turns" {
            Ok(StopReason::MaxTurnRequests)
        } else {
            let text = m["result"]
                .as_str()
                .map(str::to_string)
                .or_else(|| {
                    m["errors"].as_array().map(|e| {
                        e.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                })
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| subtype.to_string());
            Err(RpcError::internal(text))
        };
        self.end_turn(result);
    }
}

/// The context window after a turn, from the result's per-model usage.
fn usage(m: &Value) -> Option<UsageUpdate> {
    let (_, model) = m["modelUsage"].as_object()?.iter().next()?;
    let size = model["contextWindow"].as_u64()?;
    let u = &m["usage"];
    let used = [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "output_tokens",
    ]
    .iter()
    .filter_map(|k| u[*k].as_u64())
    .sum();
    Some(UsageUpdate::new(used, size))
}

/// A prompt block as Claude message content; resources are inlined as text.
fn user_content(block: &ContentBlock) -> Option<Value> {
    Some(match block {
        ContentBlock::Text(t) if t.text.trim().is_empty() => return None,
        ContentBlock::Text(t) => json!({"type": "text", "text": t.text}),
        ContentBlock::Image(i) => json!({
            "type": "image",
            "source": {"type": "base64", "media_type": i.mime_type, "data": i.data},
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

pub fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Read" | "NotebookRead" => ToolKind::Read,
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Bash" | "BashOutput" | "KillShell" | "KillBash" => ToolKind::Execute,
        "Grep" | "Glob" | "LS" => ToolKind::Search,
        "WebFetch" | "WebSearch" => ToolKind::Fetch,
        "Task" | "TodoWrite" | "ExitPlanMode" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

fn path_of(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|k| input[*k].as_str())
}

pub fn tool_title(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str();
    let with = |verb: &str, arg: Option<&str>| match arg {
        Some(a) => format!("{verb} {a}"),
        None => name.to_string(),
    };
    match name {
        "Read" => with("Read", path_of(input)),
        "Write" => with("Write", path_of(input)),
        "Edit" | "MultiEdit" | "NotebookEdit" => with("Edit", path_of(input)),
        "Bash" => s("command")
            .map(|c| format!("`{c}`"))
            .or_else(|| s("description").map(str::to_string))
            .unwrap_or_else(|| name.to_string()),
        "Grep" => with("grep", s("pattern")),
        "Glob" => with("Find", s("pattern")),
        "WebFetch" => with("Fetch", s("url")),
        "WebSearch" => with("Search", s("query")),
        "Task" => s("description").unwrap_or(name).to_string(),
        "TodoWrite" => "Update plan".to_string(),
        _ => name.to_string(),
    }
}

fn tool_locations(input: &Value) -> Vec<ToolCallLocation> {
    path_of(input)
        .map(|p| vec![ToolCallLocation::new(p)])
        .unwrap_or_default()
}

fn tool_content(name: &str, input: &Value) -> Vec<ToolCallContent> {
    let Some(path) = path_of(input) else {
        return Vec::new();
    };
    let s = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
    match name {
        "Write" => s(input, "content")
            .map(|c| vec![ToolCallContent::Diff(Diff::new(path, c))])
            .unwrap_or_default(),
        "Edit" => match (s(input, "old_string"), s(input, "new_string")) {
            (Some(old), Some(new)) => {
                vec![ToolCallContent::Diff(Diff::new(path, new).old_text(old))]
            }
            _ => Vec::new(),
        },
        "MultiEdit" => input["edits"]
            .as_array()
            .map(|edits| {
                edits
                    .iter()
                    .filter_map(|e| {
                        Some(ToolCallContent::Diff(
                            Diff::new(path, s(e, "new_string")?).old_text(s(e, "old_string")),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn tool_fields(name: &str, input: &Value) -> ToolCallUpdateFields {
    ToolCallUpdateFields::new()
        .title(tool_title(name, input))
        .kind(tool_kind(name))
        .raw_input(input.clone())
        .locations(tool_locations(input))
        .content(tool_content(name, input))
}

/// `TodoWrite`'s list as the agent's plan.
fn todo_plan(input: &Value) -> Option<Plan> {
    let entries = input["todos"]
        .as_array()?
        .iter()
        .filter_map(|t| {
            let status = match t["status"].as_str()? {
                "completed" => PlanEntryStatus::Completed,
                "in_progress" => PlanEntryStatus::InProgress,
                _ => PlanEntryStatus::Pending,
            };
            Some(PlanEntry::new(
                t["content"].as_str()?,
                PlanEntryPriority::Medium,
                status,
            ))
        })
        .collect();
    Some(Plan::new(entries))
}

impl Process for Session {
    /// Never waits: a write blocked on a Claude that stopped reading holds the stdin lock
    /// (this runs on the UI thread). A short write is waited out by the caller's retries; the
    /// kill at the deadline breaks a blocked one.
    fn close_input(&self) -> bool {
        // Unlink the 0600 secrets file synchronously on app quit, even if stdin is wedged or
        // the process exits before Arc<Session> drops.
        self.remove_mcp_config();
        let mut stdin = match self.stdin.try_lock() {
            Ok(stdin) => stdin,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        };
        *stdin = Box::new(std::io::sink());
        true
    }

    fn child(&self) -> &Mutex<Option<nv_process::GroupChild>> {
        &self.child
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stdin whose write panics, which poisons the lock it is written under.
    struct PanicsOnWrite;

    impl Write for PanicsOnWrite {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            panic!("a writer died holding stdin");
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn session() -> Arc<Session> {
        let (reader, _out) = std::io::pipe().unwrap();
        let (_in, writer) = std::io::pipe().unwrap();
        let (peer, _rx) = Peer::from_streams(reader, writer);
        Session::new(
            "s",
            peer,
            Transport {
                reader: Box::new(std::io::empty()),
                writer: Box::new(PanicsOnWrite),
                stderr: None,
                child: None,
            },
            None,
        )
    }

    #[test]
    fn close_input_reports_a_stdin_held_by_a_write_and_closes_it_once_released() {
        let session = session();
        let held = session.stdin.lock().unwrap();
        assert!(!session.close_input(), "closed under a write in progress");
        drop(held);
        assert!(session.close_input());
        // Closed: writes go nowhere, so they no longer reach the panicking writer.
        assert!(session.write(&json!({})).is_ok());
    }

    #[test]
    fn close_input_closes_a_stdin_whose_writer_panicked() {
        let session = session();
        let s = session.clone();
        assert!(thread::spawn(move || s.write(&json!({}))).join().is_err());
        assert!(session.stdin.is_poisoned());
        assert!(session.close_input());
        assert!(session.write(&json!({})).is_ok());
    }
}
