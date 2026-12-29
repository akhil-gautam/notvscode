//! A scripted ACP v1 agent for tests and manual runs: it answers `initialize`, `session/new`,
//! `session/load` and `session/prompt`, and plays a [`Script`] of steps per prompt (streamed
//! text, tool calls, plans, file reads and writes through the client, permission requests,
//! terminals, sleeps, crashes). It honours `session/cancel`.
//!
//! In tests it runs in-process over pipes ([`in_process`]); the `nv-fake-agent` binary runs
//! the same agent over its stdio (`nv-fake-agent --script turns.json`).
use agent_client_protocol_schema::{
    ProtocolVersion,
    v1::{
        AgentCapabilities, AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate,
        ContentBlock, ContentChunk, CreateTerminalRequest, CreateTerminalResponse,
        CurrentModeUpdate, Diff, Implementation, InitializeResponse, LoadSessionRequest,
        LoadSessionResponse, McpCapabilities, NewSessionResponse, PermissionOption,
        PermissionOptionKind, Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus,
        PromptCapabilities, PromptRequest, PromptResponse, ReadTextFileRequest,
        ReadTextFileResponse, ReleaseTerminalRequest, RequestPermissionOutcome,
        RequestPermissionRequest, RequestPermissionResponse, SessionConfigOption,
        SessionConfigOptionCategory, SessionConfigSelectOption, SessionMode, SessionModeState,
        SessionNotification, SessionUpdate, SetSessionConfigOptionResponse, SetSessionModeResponse,
        StopReason, Terminal, TerminalOutputRequest, TerminalOutputResponse, ToolCall,
        ToolCallContent, ToolCallLocation, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
        ToolKind, UnstructuredCommandInput, WaitForTerminalExitRequest, WriteTextFileRequest,
    },
};
use futures::executor::block_on;
use nv_jsonrpc::{Incoming, Peer, Responder, RpcError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{PipeReader, PipeWriter, Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

/// What the agent does. JSON, e.g. `{"turns":[{"when":"hello","steps":[{"do":"text","text":"Hi"}]}]}`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Script {
    /// `agentInfo.name` in `initialize` (default "Fake Agent").
    pub name: Option<String>,
    /// Advertise `loadSession` (default true).
    pub load_session: Option<bool>,
    /// Answer `session/new` with this error instead of a session (auth failures).
    pub new_session_error: Option<ScriptError>,
    /// Turns, tried in order: the first whose `when` occurs in the prompt text plays.
    pub turns: Vec<Turn>,
    /// Session modes as `(id, name)`, the first current; `session/set_mode` switches.
    pub modes: Vec<(String, String)>,
    /// A `model` select option as `(id, name)`, the first current;
    /// `session/set_config_option` switches.
    pub models: Vec<(String, String)>,
    /// Advertise `promptCapabilities.image` (default false).
    pub image: bool,
    /// Advertise `mcpCapabilities.http` (default false).
    pub mcp_http: bool,
    /// Advertise `mcpCapabilities.sse` (default false).
    pub mcp_sse: bool,
    /// Where the agent writes down what the client sent it (tests; not part of the JSON).
    #[serde(skip)]
    pub record: Option<Recorder>,
}

/// A slash command the agent offers ([`Step::SlashCommands`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlashSpec {
    pub name: String,
    pub description: String,
    /// `input: { hint }` (unstructured input).
    pub hint: Option<String>,
}

/// What a fake agent was sent, for tests to read: every prompt's blocks and the params of
/// every `session/new` and `session/load`.
#[derive(Clone, Debug, Default)]
pub struct Recorded {
    pub prompts: Vec<Vec<ContentBlock>>,
    pub new_sessions: Vec<Value>,
    pub loads: Vec<Value>,
}

/// A shared [`Recorded`]: keep a clone, put one in [`Script::record`].
#[derive(Clone, Debug, Default)]
pub struct Recorder(Arc<Mutex<Recorded>>);

impl Recorder {
    pub fn get(&self) -> Recorded {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn with(&self, f: impl FnOnce(&mut Recorded)) {
        f(&mut self.0.lock().unwrap_or_else(|p| p.into_inner()));
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptError {
    pub code: i64,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    /// A substring of the prompt text; `None` matches any prompt.
    pub when: Option<String>,
    pub steps: Vec<Step>,
}

/// One scripted action. Text chunks are sent as-is, so a script controls streaming.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Step {
    Text {
        text: String,
    },
    Thought {
        text: String,
    },
    /// `tool_call`.
    Tool {
        id: String,
        title: String,
        #[serde(default)]
        kind: ToolKind,
        #[serde(default)]
        status: ToolCallStatus,
        #[serde(default)]
        locations: Vec<PathBuf>,
        #[serde(default)]
        raw_input: Option<Value>,
    },
    /// `tool_call_update`; every field optional.
    ToolUpdate {
        id: String,
        #[serde(default)]
        status: Option<ToolCallStatus>,
        #[serde(default)]
        title: Option<String>,
        /// A text content block.
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        diff: Option<ScriptDiff>,
        #[serde(default)]
        raw_input: Option<Value>,
    },
    Plan {
        /// `(content, status)` with status `pending`, `in_progress` or `completed`.
        entries: Vec<(String, PlanEntryStatus)>,
    },
    Commands {
        names: Vec<String>,
    },
    /// `available_commands_update` with descriptions and input hints.
    SlashCommands {
        commands: Vec<SlashSpec>,
    },
    /// `fs/read_text_file`; with `echo` the content (or the error) is sent back as text.
    Read {
        path: PathBuf,
        #[serde(default)]
        line: Option<u32>,
        #[serde(default)]
        limit: Option<u32>,
        #[serde(default)]
        echo: bool,
    },
    /// `fs/write_text_file`; an error is sent back as text.
    Write {
        path: PathBuf,
        content: String,
    },
    /// Write a file straight to disk, as agents with their own file tools (OpenCode) do.
    Disk {
        path: PathBuf,
        content: String,
    },
    /// `session/request_permission` for tool call `tool` with Allow / Always Allow / Reject,
    /// or with `options` (`[id, name, kind]`), after which the chosen id is said ("Allowed
    /// with <id>."). An allow kind lets the call run; anything else, including an id that
    /// was not offered, is a rejection: the tool call fails, "Permission denied." is sent and
    /// the turn ends. Cancelled: the turn ends `cancelled`.
    Permission {
        tool: String,
        title: String,
        #[serde(default)]
        options: Vec<(String, String, PermissionOptionKind)>,
        #[serde(default)]
        raw_input: Option<Value>,
        #[serde(default)]
        diff: Option<ScriptDiff>,
        #[serde(default)]
        follow_up_raw_input: Option<Value>,
    },
    /// `terminal/create` → `wait_for_exit` → `output` → `release`, as a tool call `id` with the
    /// terminal embedded; with `echo` the output is also sent as text.
    Terminal {
        id: String,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// The request's `cwd`.
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(default)]
        echo: bool,
    },
    /// Wait, ending the turn early if the client cancels.
    Sleep {
        ms: u64,
    },
    /// Write a line to stderr (the binary only).
    Stderr {
        text: String,
    },
    /// Exit with `code` (the binary) or close the connection (in-process).
    Crash {
        code: i32,
    },
    /// Answer the prompt with a JSON-RPC error.
    Fail {
        code: i64,
        message: String,
    },
    /// End the turn with this stop reason (the default at the end of every turn is `end_turn`).
    Stop {
        reason: StopReason,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptDiff {
    pub path: PathBuf,
    #[serde(default)]
    pub old_text: Option<String>,
    pub new_text: String,
}

/// How [`Step::Crash`] and [`Step::Stderr`] reach the outside world.
pub trait Host: Send + Sync + 'static {
    fn crash(&self, code: i32, peer: &Peer);
    fn stderr(&self, text: &str);
}

/// The binary's host: real exit and stderr.
pub struct ProcessHost;
impl Host for ProcessHost {
    fn crash(&self, code: i32, peer: &Peer) {
        // What the turn said before crashing reaches the client first.
        peer.flush(std::time::Duration::from_secs(2));
        std::process::exit(code);
    }
    fn stderr(&self, text: &str) {
        eprintln!("{text}");
    }
}

/// The in-process host: a crash closes the connection; stderr is dropped.
pub struct PipeHost;
impl Host for PipeHost {
    fn crash(&self, _code: i32, peer: &Peer) {
        peer.kill();
    }
    fn stderr(&self, _text: &str) {}
}

#[derive(Default)]
struct SessionState {
    /// `(user, agent)` text per turn, replayed by `session/load`.
    history: Vec<(String, String)>,
    cancelled: Arc<AtomicBool>,
}

struct Agent {
    script: Script,
    peer: Peer,
    host: Arc<dyn Host>,
    sessions: Mutex<HashMap<String, SessionState>>,
    next_session: AtomicUsize,
}

/// Serve `script` over a reader/writer pair until the input ends.
pub fn serve(
    script: Script,
    reader: impl Read + Send + 'static,
    writer: impl Write + Send + 'static,
    host: Arc<dyn Host>,
) {
    let (peer, rx) = Peer::from_streams(reader, writer);
    let agent = Arc::new(Agent {
        script,
        peer,
        host,
        sessions: Mutex::new(HashMap::new()),
        next_session: AtomicUsize::new(1),
    });
    while let Ok(incoming) = rx.recv_blocking() {
        match incoming {
            Incoming::Request {
                method,
                params,
                responder,
            } => agent.clone().request(&method, params, responder),
            Incoming::Notification { method, params } if method == "session/cancel" => {
                let id = params["sessionId"].as_str().unwrap_or_default().to_string();
                if let Some(s) = agent.sessions().get(&id) {
                    s.cancelled.store(true, Ordering::SeqCst);
                }
            }
            Incoming::Notification { .. } | Incoming::Response { .. } => {}
            Incoming::Closed(_) => break,
        }
    }
}

/// Run the agent on a thread over pipes. Returns the client's ends: read the agent's output
/// from the reader, write to its input with the writer (hand both to `Peer::from_streams`).
pub fn in_process(script: Script) -> (PipeReader, PipeWriter) {
    let (agent_in, client_out) = std::io::pipe().expect("pipe");
    let (client_in, agent_out) = std::io::pipe().expect("pipe");
    thread::Builder::new()
        .name("fake-agent".into())
        .spawn(move || serve(script, agent_in, agent_out, Arc::new(PipeHost)))
        .expect("spawn fake agent");
    (client_in, client_out)
}

fn to_value(v: &impl Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn prompt_text(prompt: &[ContentBlock]) -> String {
    prompt
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text(t) => Some(t.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Agent {
    fn model_options(&self, current: &str) -> Vec<SessionConfigOption> {
        let options: Vec<SessionConfigSelectOption> = self
            .script
            .models
            .iter()
            .map(|(id, name)| SessionConfigSelectOption::new(id.clone(), name.clone()))
            .collect();
        vec![
            SessionConfigOption::select("model", "Model", current.to_string(), options)
                .category(SessionConfigOptionCategory::Model),
        ]
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, SessionState>> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn request(self: Arc<Self>, method: &str, params: Value, responder: Responder) {
        match method {
            "initialize" => {
                let info = Implementation::new(
                    self.script
                        .name
                        .clone()
                        .unwrap_or_else(|| "Fake Agent".into()),
                    env!("CARGO_PKG_VERSION"),
                );
                let caps = AgentCapabilities::new()
                    .load_session(self.script.load_session.unwrap_or(true))
                    .prompt_capabilities(
                        PromptCapabilities::new()
                            .embedded_context(true)
                            .image(self.script.image),
                    )
                    .mcp_capabilities(
                        McpCapabilities::new()
                            .http(self.script.mcp_http)
                            .sse(self.script.mcp_sse),
                    );
                responder.respond(Ok(to_value(
                    &InitializeResponse::new(ProtocolVersion::V1)
                        .agent_capabilities(caps)
                        .agent_info(info),
                )));
            }
            "session/new" => {
                if let Some(r) = &self.script.record {
                    r.with(|r| r.new_sessions.push(params.clone()));
                }
                if let Some(e) = &self.script.new_session_error {
                    responder.respond(Err(RpcError::new(e.code, e.message.clone())));
                    return;
                }
                let id = format!("fake-{}", self.next_session.fetch_add(1, Ordering::SeqCst));
                self.sessions().insert(id.clone(), SessionState::default());
                let mut response = NewSessionResponse::new(id);
                if let Some((current, _)) = self.script.modes.first() {
                    let modes = self.script.modes.iter();
                    response = response.modes(SessionModeState::new(
                        current.clone(),
                        modes
                            .map(|(id, name)| SessionMode::new(id.clone(), name.clone()))
                            .collect(),
                    ));
                }
                if let Some((current, _)) = self.script.models.first() {
                    response = response.config_options(self.model_options(current));
                }
                responder.respond(Ok(to_value(&response)));
            }
            "session/set_mode" => {
                let (Some(session), Some(mode)) =
                    (params["sessionId"].as_str(), params["modeId"].as_str())
                else {
                    responder.respond(Err(RpcError::invalid_params("session/set_mode")));
                    return;
                };
                if !self.script.modes.iter().any(|(id, _)| id == mode) {
                    responder.respond(Err(RpcError::invalid_params(format!(
                        "unknown mode {mode}"
                    ))));
                    return;
                }
                responder.respond(Ok(to_value(&SetSessionModeResponse::new())));
                self.update(
                    session,
                    SessionUpdate::CurrentModeUpdate(CurrentModeUpdate::new(mode.to_string())),
                );
            }
            "session/set_config_option" => {
                let value = params["value"].as_str().unwrap_or_default();
                if params["configId"] != "model"
                    || !self.script.models.iter().any(|(id, _)| id == value)
                {
                    responder.respond(Err(RpcError::invalid_params("session/set_config_option")));
                    return;
                }
                responder.respond(Ok(to_value(&SetSessionConfigOptionResponse::new(
                    self.model_options(value),
                ))));
            }
            "session/load" => {
                if let Some(r) = &self.script.record {
                    r.with(|r| r.loads.push(params.clone()));
                }
                let Ok(req) = serde_json::from_value::<LoadSessionRequest>(params) else {
                    responder.respond(Err(RpcError::invalid_params("session/load")));
                    return;
                };
                let id = req.session_id.0.to_string();
                let history = self
                    .sessions()
                    .entry(id.clone())
                    .or_default()
                    .history
                    .clone();
                for (user, agent) in history {
                    self.update(&id, SessionUpdate::UserMessageChunk(chunk(&user)));
                    self.update(&id, SessionUpdate::AgentMessageChunk(chunk(&agent)));
                }
                responder.respond(Ok(to_value(&LoadSessionResponse::new())));
            }
            "session/prompt" => {
                let Ok(req) = serde_json::from_value::<PromptRequest>(params) else {
                    responder.respond(Err(RpcError::invalid_params("session/prompt")));
                    return;
                };
                // Clear a stale cancel here, in wire order: a cancel sent right behind the
                // prompt must still stop the turn.
                self.sessions()
                    .entry(req.session_id.0.to_string())
                    .or_default()
                    .cancelled
                    .store(false, Ordering::SeqCst);
                // Turns run on their own thread so cancel notifications and responses to the
                // agent's own requests keep flowing.
                thread::spawn(move || self.turn(req, responder));
            }
            other => responder.respond(Err(RpcError::method_not_found(other))),
        }
    }

    fn update(&self, session: &str, update: SessionUpdate) {
        self.peer.notify(
            "session/update",
            to_value(&SessionNotification::new(session.to_string(), update)),
        );
    }

    fn call<R: for<'de> Deserialize<'de>>(&self, method: &str, params: Value) -> Result<R, String> {
        let value = block_on(self.peer.request(method, params)).map_err(|e| e.to_string())?;
        serde_json::from_value(value).map_err(|e| e.to_string())
    }

    fn turn(&self, req: PromptRequest, responder: Responder) {
        let session = req.session_id.0.to_string();
        if let Some(r) = &self.script.record {
            r.with(|r| r.prompts.push(req.prompt.clone()));
        }
        let text = prompt_text(&req.prompt);
        let cancelled = self
            .sessions()
            .entry(session.clone())
            .or_default()
            .cancelled
            .clone();
        let default_turn = Turn {
            when: None,
            steps: vec![Step::Text {
                text: format!("You said: {text}"),
            }],
        };
        let turn = self
            .script
            .turns
            .iter()
            .find(|t| t.when.as_ref().is_none_or(|w| text.contains(w.as_str())))
            .unwrap_or(&default_turn)
            .clone();
        let mut said = String::new();
        let mut stop = StopReason::EndTurn;
        let mut result = Ok(());
        for step in turn.steps {
            if cancelled.load(Ordering::SeqCst) {
                stop = StopReason::Cancelled;
                break;
            }
            match self.step(&session, step, &cancelled, &mut said) {
                Flow::Continue => {}
                Flow::End(reason) => {
                    stop = reason;
                    break;
                }
                Flow::Fail(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        if cancelled.load(Ordering::SeqCst) {
            stop = StopReason::Cancelled;
        }
        self.sessions()
            .entry(session)
            .or_default()
            .history
            .push((text, said));
        match result {
            Ok(()) => responder.respond(Ok(to_value(&PromptResponse::new(stop)))),
            Err(e) => responder.respond(Err(e)),
        }
    }

    fn text(&self, session: &str, text: &str, said: &mut String) {
        said.push_str(text);
        self.update(session, SessionUpdate::AgentMessageChunk(chunk(text)));
    }

    fn tool_update(&self, session: &str, id: &str, fields: ToolCallUpdateFields) {
        self.update(
            session,
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(id.to_string(), fields)),
        );
    }

    fn step(&self, session: &str, step: Step, cancelled: &AtomicBool, said: &mut String) -> Flow {
        match step {
            Step::Text { text } => self.text(session, &text, said),
            Step::Thought { text } => {
                self.update(session, SessionUpdate::AgentThoughtChunk(chunk(&text)))
            }
            Step::Tool {
                id,
                title,
                kind,
                status,
                locations,
                raw_input,
            } => self.update(
                session,
                SessionUpdate::ToolCall(
                    ToolCall::new(id, title)
                        .kind(kind)
                        .status(status)
                        .locations(locations.into_iter().map(ToolCallLocation::new).collect())
                        .raw_input(raw_input),
                ),
            ),
            Step::ToolUpdate {
                id,
                status,
                title,
                text,
                diff,
                raw_input,
            } => {
                let mut content = Vec::new();
                if let Some(t) = text {
                    content.push(ToolCallContent::Content(
                        agent_client_protocol_schema::v1::Content::new(ContentBlock::from(t)),
                    ));
                }
                if let Some(d) = diff {
                    content.push(ToolCallContent::Diff(
                        Diff::new(d.path, d.new_text).old_text(d.old_text),
                    ));
                }
                let mut fields = ToolCallUpdateFields::new().status(status).title(title);
                if !content.is_empty() {
                    fields = fields.content(content);
                }
                if let Some(raw_input) = raw_input {
                    fields = fields.raw_input(raw_input);
                }
                self.tool_update(session, &id, fields);
            }
            Step::Plan { entries } => self.update(
                session,
                SessionUpdate::Plan(Plan::new(
                    entries
                        .into_iter()
                        .map(|(c, s)| PlanEntry::new(c, PlanEntryPriority::Medium, s))
                        .collect(),
                )),
            ),
            Step::Commands { names } => self.update(
                session,
                SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(
                    names
                        .into_iter()
                        .map(|n| AvailableCommand::new(n.clone(), format!("Run {n}")))
                        .collect(),
                )),
            ),
            Step::SlashCommands { commands } => self.update(
                session,
                SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(
                    commands
                        .into_iter()
                        .map(|c| {
                            AvailableCommand::new(c.name, c.description).input(c.hint.map(|h| {
                                AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(
                                    h,
                                ))
                            }))
                        })
                        .collect(),
                )),
            ),
            Step::Read {
                path,
                line,
                limit,
                echo,
            } => {
                let req = ReadTextFileRequest::new(session.to_string(), path)
                    .line(line)
                    .limit(limit);
                let got: Result<ReadTextFileResponse, String> =
                    self.call("fs/read_text_file", to_value(&req));
                if echo {
                    let text = match got {
                        Ok(r) => r.content,
                        Err(e) => format!("read failed: {e}"),
                    };
                    self.text(session, &text, said);
                }
            }
            Step::Write { path, content } => {
                let req = WriteTextFileRequest::new(session.to_string(), path, content);
                let got: Result<Value, String> = self.call("fs/write_text_file", to_value(&req));
                if let Err(e) = got {
                    self.text(session, &format!("write failed: {e}"), said);
                }
            }
            Step::Disk { path, content } => {
                if let Err(e) = std::fs::write(&path, content) {
                    self.text(session, &format!("write failed: {e}"), said);
                }
            }
            Step::Permission {
                tool,
                title,
                options: custom,
                raw_input,
                diff,
                follow_up_raw_input,
            } => {
                let options: Vec<PermissionOption> = if custom.is_empty() {
                    vec![
                        PermissionOption::new("allow", "Allow", PermissionOptionKind::AllowOnce),
                        PermissionOption::new(
                            "always",
                            "Always Allow",
                            PermissionOptionKind::AllowAlways,
                        ),
                        PermissionOption::new("reject", "Reject", PermissionOptionKind::RejectOnce),
                    ]
                } else {
                    custom
                        .iter()
                        .map(|(id, name, kind)| PermissionOption::new(id.clone(), name, *kind))
                        .collect()
                };
                let mut fields = ToolCallUpdateFields::new().title(title);
                if let Some(raw_input) = raw_input {
                    fields = fields.raw_input(raw_input);
                }
                if let Some(d) = diff {
                    fields = fields.content(vec![ToolCallContent::Diff(
                        Diff::new(d.path, d.new_text).old_text(d.old_text),
                    )]);
                }
                let req = RequestPermissionRequest::new(
                    session.to_string(),
                    ToolCallUpdate::new(tool.clone(), fields),
                    options.clone(),
                );
                if let Some(raw_input) = follow_up_raw_input {
                    let peer = self.peer.clone();
                    let session = session.to_string();
                    let tool_id = tool.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        peer.notify(
                            "session/update",
                            to_value(&SessionNotification::new(
                                session,
                                SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                                    tool_id,
                                    ToolCallUpdateFields::new().raw_input(raw_input),
                                )),
                            )),
                        );
                    });
                }
                let got: Result<RequestPermissionResponse, String> =
                    self.call("session/request_permission", to_value(&req));
                // Fail closed: only an allow option this agent offered lets the call run.
                let allowed = |id: &str| {
                    options.iter().any(|o| {
                        o.option_id.0.as_ref() == id
                            && matches!(
                                o.kind,
                                PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
                            )
                    })
                };
                match got.map(|r| r.outcome) {
                    Ok(RequestPermissionOutcome::Selected(s))
                        if allowed(s.option_id.0.as_ref()) =>
                    {
                        if !custom.is_empty() {
                            let said_id = format!("Allowed with {}.", s.option_id.0);
                            self.text(session, &said_id, said);
                        }
                        self.tool_update(
                            session,
                            &tool,
                            ToolCallUpdateFields::new().status(ToolCallStatus::InProgress),
                        );
                    }
                    Ok(RequestPermissionOutcome::Cancelled) => {
                        return Flow::End(StopReason::Cancelled);
                    }
                    _ => {
                        self.tool_update(
                            session,
                            &tool,
                            ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
                        );
                        self.text(session, "Permission denied.", said);
                        return Flow::End(StopReason::EndTurn);
                    }
                }
            }
            Step::Terminal {
                id,
                command,
                args,
                cwd,
                echo,
            } => {
                let created: Result<CreateTerminalResponse, String> = self.call(
                    "terminal/create",
                    to_value(
                        &CreateTerminalRequest::new(session.to_string(), command.clone())
                            .args(args)
                            .cwd(cwd),
                    ),
                );
                let terminal = match created {
                    Ok(r) => r.terminal_id,
                    Err(e) => {
                        self.text(session, &format!("terminal failed: {e}"), said);
                        return Flow::Continue;
                    }
                };
                self.update(
                    session,
                    SessionUpdate::ToolCall(
                        ToolCall::new(id.clone(), command)
                            .kind(ToolKind::Execute)
                            .status(ToolCallStatus::InProgress)
                            .content(vec![ToolCallContent::Terminal(Terminal::new(
                                terminal.clone(),
                            ))]),
                    ),
                );
                let _: Result<Value, String> = self.call(
                    "terminal/wait_for_exit",
                    to_value(&WaitForTerminalExitRequest::new(
                        session.to_string(),
                        terminal.clone(),
                    )),
                );
                let output: Result<TerminalOutputResponse, String> = self.call(
                    "terminal/output",
                    to_value(&TerminalOutputRequest::new(
                        session.to_string(),
                        terminal.clone(),
                    )),
                );
                let _: Result<Value, String> = self.call(
                    "terminal/release",
                    to_value(&ReleaseTerminalRequest::new(session.to_string(), terminal)),
                );
                let ok = output
                    .as_ref()
                    .ok()
                    .and_then(|o| o.exit_status.as_ref())
                    .is_some_and(|s| s.exit_code == Some(0));
                self.tool_update(
                    session,
                    &id,
                    ToolCallUpdateFields::new().status(if ok {
                        ToolCallStatus::Completed
                    } else {
                        ToolCallStatus::Failed
                    }),
                );
                if echo {
                    let text = output.map(|o| o.output).unwrap_or_else(|e| e);
                    self.text(session, &text, said);
                }
            }
            Step::Sleep { ms } => {
                let mut left = ms;
                while left > 0 {
                    if cancelled.load(Ordering::SeqCst) {
                        return Flow::End(StopReason::Cancelled);
                    }
                    let d = left.min(10);
                    thread::sleep(Duration::from_millis(d));
                    left -= d;
                }
            }
            Step::Stderr { text } => self.host.stderr(&text),
            Step::Crash { code } => {
                self.host.crash(code, &self.peer);
                return Flow::End(StopReason::EndTurn);
            }
            Step::Fail { code, message } => return Flow::Fail(RpcError::new(code, message)),
            Step::Stop { reason } => return Flow::End(reason),
        }
        Flow::Continue
    }
}

enum Flow {
    Continue,
    End(StopReason),
    Fail(RpcError),
}

fn chunk(text: &str) -> ContentChunk {
    ContentChunk::new(ContentBlock::from(text.to_string()))
}

/// A demo script for manual runs of the app: streams a reply, reads the file named in the
/// prompt (if any), shows a plan and a tool call, and asks for permission before "editing".
pub fn demo_script() -> Script {
    serde_json::from_value(json!({
        "name": "Fake Agent",
        "turns": [
            {"when": "permission", "steps": [
                {"do": "tool", "id": "t1", "title": "Edit README.md", "kind": "edit"},
                {"do": "permission", "tool": "t1", "title": "Edit README.md"},
                {"do": "tool_update", "id": "t1", "status": "completed"},
                {"do": "text", "text": "Done."}
            ]},
            {"steps": [
                {"do": "thought", "text": "Thinking about it."},
                {"do": "plan", "entries": [["Read the request", "completed"], ["Answer", "in_progress"]]},
                {"do": "text", "text": "Hello! "},
                {"do": "sleep", "ms": 200},
                {"do": "text", "text": "This is the **fake agent**."}
            ]}
        ]
    }))
    .expect("demo script is valid")
}
