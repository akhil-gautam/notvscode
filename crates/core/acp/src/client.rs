//! The client side of ACP v1 over a [`Peer`]: requests to the agent, and the agent's
//! notifications and requests classified into typed [`ClientEvent`]s.
//!
//! Requests are sent with [`Peer::send_request`], so their responses arrive as
//! [`ClientEvent::Response`] in wire order with everything else; one state machine driven by
//! the event channel sees an agent's `session/update`s before the `session/prompt` response
//! that ends the turn.
use crate::schema::{
    ProtocolVersion,
    v1::{
        AuthMethod, CancelNotification, ClientCapabilities, ContentBlock, CreateTerminalRequest,
        CreateTerminalResponse, FileSystemCapabilities, Implementation, InitializeRequest,
        InitializeResponse, KillTerminalRequest, KillTerminalResponse, LoadSessionRequest,
        McpServer, NewSessionRequest, PromptRequest, ReadTextFileRequest, ReadTextFileResponse,
        ReleaseTerminalRequest, ReleaseTerminalResponse, RequestPermissionRequest,
        RequestPermissionResponse, SessionConfigId, SessionConfigOptionValue, SessionConfigValueId,
        SessionId, SessionModeId, SessionNotification, SetSessionConfigOptionRequest,
        SetSessionModeRequest, TerminalOutputRequest, TerminalOutputResponse, TextContent,
        WaitForTerminalExitRequest, WaitForTerminalExitResponse, WriteTextFileRequest,
        WriteTextFileResponse,
    },
};
use nv_jsonrpc::{CloseInfo, Incoming, Peer, RequestId, Responder, RpcError};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{marker::PhantomData, path::Path};

/// ACP v1 method names (the schema crate keeps its own constants private).
pub mod method {
    pub const INITIALIZE: &str = "initialize";
    pub const SESSION_NEW: &str = "session/new";
    pub const SESSION_LOAD: &str = "session/load";
    pub const SESSION_PROMPT: &str = "session/prompt";
    pub const SESSION_CANCEL: &str = "session/cancel";
    pub const SESSION_SET_MODE: &str = "session/set_mode";
    pub const SESSION_SET_CONFIG_OPTION: &str = "session/set_config_option";
    pub const SESSION_UPDATE: &str = "session/update";
    pub const SESSION_REQUEST_PERMISSION: &str = "session/request_permission";
    pub const FS_READ_TEXT_FILE: &str = "fs/read_text_file";
    pub const FS_WRITE_TEXT_FILE: &str = "fs/write_text_file";
    pub const TERMINAL_CREATE: &str = "terminal/create";
    pub const TERMINAL_OUTPUT: &str = "terminal/output";
    pub const TERMINAL_WAIT_FOR_EXIT: &str = "terminal/wait_for_exit";
    pub const TERMINAL_KILL: &str = "terminal/kill";
    pub const TERMINAL_RELEASE: &str = "terminal/release";
    /// Bridge-to-host warning notice (notvscode extension, e.g. Codex MCP server start error).
    pub const BRIDGE_NOTICE: &str = "notvscode/notice";
}

/// What notvscode tells agents it can do: read and write files (through open buffers) and
/// run terminal commands.
pub fn client_capabilities() -> ClientCapabilities {
    ClientCapabilities::new()
        .fs(FileSystemCapabilities::new()
            .read_text_file(true)
            .write_text_file(true))
        .terminal(true)
}

pub fn initialize_request() -> InitializeRequest {
    InitializeRequest::new(ProtocolVersion::V1)
        .client_capabilities(client_capabilities())
        .client_info(Implementation::new("notvscode", env!("CARGO_PKG_VERSION")).title("notvscode"))
}

/// A text content block, the common case of a prompt.
pub fn text_block(text: impl Into<String>) -> ContentBlock {
    ContentBlock::Text(TextContent::new(text))
}

/// One way to log in that an agent advertises (`authMethods`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthMethodInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// What an agent said about itself in `initialize`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInfo {
    pub protocol_version: u16,
    pub name: Option<String>,
    pub title: Option<String>,
    pub version: Option<String>,
    pub load_session: bool,
    pub prompt_image: bool,
    pub prompt_embedded_context: bool,
    pub mcp_http: bool,
    pub mcp_sse: bool,
    pub auth_methods: Vec<AuthMethodInfo>,
}

impl AgentInfo {
    pub fn from_response(r: &InitializeResponse) -> Self {
        let caps = &r.agent_capabilities;
        Self {
            protocol_version: r.protocol_version.as_u16(),
            name: r.agent_info.as_ref().map(|i| i.name.clone()),
            title: r.agent_info.as_ref().and_then(|i| i.title.clone()),
            version: r.agent_info.as_ref().map(|i| i.version.clone()),
            load_session: caps.load_session,
            prompt_image: caps.prompt_capabilities.image,
            prompt_embedded_context: caps.prompt_capabilities.embedded_context,
            mcp_http: caps.mcp_capabilities.http,
            mcp_sse: caps.mcp_capabilities.sse,
            auth_methods: r
                .auth_methods
                .iter()
                .map(|m: &AuthMethod| AuthMethodInfo {
                    id: m.id().to_string(),
                    name: m.name().to_string(),
                    description: m.description().map(str::to_string),
                })
                .collect(),
        }
    }
}

/// Decode a JSON value into a schema type; failures read as JSON-RPC "invalid params".
pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, RpcError> {
    serde_json::from_value(value).map_err(|e| RpcError::invalid_params(e.to_string()))
}

fn encode(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Requests from notvscode to one agent.
#[derive(Clone)]
pub struct AcpClient {
    peer: Peer,
}

impl AcpClient {
    pub fn new(peer: Peer) -> Self {
        Self { peer }
    }

    pub fn peer(&self) -> &Peer {
        &self.peer
    }

    pub fn initialize(&self) -> RequestId {
        self.peer
            .send_request(method::INITIALIZE, encode(&initialize_request()))
    }

    pub fn new_session(&self, cwd: &Path) -> RequestId {
        self.new_session_with(cwd, Vec::new())
    }

    pub fn new_session_with(&self, cwd: &Path, mcp: Vec<McpServer>) -> RequestId {
        self.peer.send_request(
            method::SESSION_NEW,
            encode(&NewSessionRequest::new(cwd).mcp_servers(mcp)),
        )
    }

    /// Resume a session the agent stored; it replays the conversation as `session/update`s
    /// before answering.
    pub fn load_session(&self, session: &SessionId, cwd: &Path) -> RequestId {
        self.load_session_with(session, cwd, Vec::new())
    }

    pub fn load_session_with(
        &self,
        session: &SessionId,
        cwd: &Path,
        mcp: Vec<McpServer>,
    ) -> RequestId {
        self.peer.send_request(
            method::SESSION_LOAD,
            encode(&LoadSessionRequest::new(session.clone(), cwd).mcp_servers(mcp)),
        )
    }

    pub fn prompt(&self, session: &SessionId, prompt: Vec<ContentBlock>) -> RequestId {
        self.peer.send_request(
            method::SESSION_PROMPT,
            encode(&PromptRequest::new(session.clone(), prompt)),
        )
    }

    /// `session/cancel`: the agent stops the turn and answers the prompt with `cancelled`.
    pub fn cancel(&self, session: &SessionId) {
        self.peer.notify(
            method::SESSION_CANCEL,
            encode(&CancelNotification::new(session.clone())),
        );
    }

    pub fn set_mode(&self, session: &SessionId, mode: &SessionModeId) -> RequestId {
        self.peer.send_request(
            method::SESSION_SET_MODE,
            encode(&SetSessionModeRequest::new(session.clone(), mode.clone())),
        )
    }

    pub fn set_config_option(
        &self,
        session: &SessionId,
        config: &SessionConfigId,
        value: &SessionConfigValueId,
    ) -> RequestId {
        self.peer.send_request(
            method::SESSION_SET_CONFIG_OPTION,
            encode(&SetSessionConfigOptionRequest::new(
                session.clone(),
                config.clone(),
                SessionConfigOptionValue::value_id(value.clone()),
            )),
        )
    }
}

/// The typed answer to one agent → client request. Dropping it unanswered answers with an
/// internal error (see [`Responder`]).
#[derive(Debug)]
pub struct Reply<T> {
    responder: Responder,
    _t: PhantomData<fn(T)>,
}

impl<T: Serialize> Reply<T> {
    fn new(responder: Responder) -> Self {
        Self {
            responder,
            _t: PhantomData,
        }
    }
    pub fn ok(self, value: T) {
        self.responder.respond(Ok(encode(&value)));
    }
    pub fn err(self, error: RpcError) {
        self.responder.respond(Err(error));
    }
    pub fn respond(self, result: Result<T, RpcError>) {
        match result {
            Ok(v) => self.ok(v),
            Err(e) => self.err(e),
        }
    }
}

/// A request from the agent that the client must answer.
#[derive(Debug)]
pub enum AgentRequest {
    ReadTextFile(ReadTextFileRequest, Reply<ReadTextFileResponse>),
    WriteTextFile(WriteTextFileRequest, Reply<WriteTextFileResponse>),
    RequestPermission(
        Box<RequestPermissionRequest>,
        Reply<RequestPermissionResponse>,
    ),
    CreateTerminal(CreateTerminalRequest, Reply<CreateTerminalResponse>),
    TerminalOutput(TerminalOutputRequest, Reply<TerminalOutputResponse>),
    WaitForTerminalExit(
        WaitForTerminalExitRequest,
        Reply<WaitForTerminalExitResponse>,
    ),
    KillTerminal(KillTerminalRequest, Reply<KillTerminalResponse>),
    ReleaseTerminal(ReleaseTerminalRequest, Reply<ReleaseTerminalResponse>),
}

impl AgentRequest {
    pub fn session_id(&self) -> &SessionId {
        match self {
            AgentRequest::ReadTextFile(r, _) => &r.session_id,
            AgentRequest::WriteTextFile(r, _) => &r.session_id,
            AgentRequest::RequestPermission(r, _) => &r.session_id,
            AgentRequest::CreateTerminal(r, _) => &r.session_id,
            AgentRequest::TerminalOutput(r, _) => &r.session_id,
            AgentRequest::WaitForTerminalExit(r, _) => &r.session_id,
            AgentRequest::KillTerminal(r, _) => &r.session_id,
            AgentRequest::ReleaseTerminal(r, _) => &r.session_id,
        }
    }
}

/// Everything an agent sends, typed.
#[derive(Debug)]
pub enum ClientEvent {
    Update(Box<SessionNotification>),
    /// A warning notice emitted by a bridge (e.g. a Codex MCP server startup failure).
    Notice {
        message: String,
    },
    Request(AgentRequest),
    /// The response to one of [`AcpClient`]'s requests, by id; decode it with [`decode`].
    Response {
        id: RequestId,
        result: Result<Value, RpcError>,
    },
    Closed(CloseInfo),
}

fn request<P: DeserializeOwned, R: Serialize>(
    params: Value,
    responder: Responder,
    wrap: impl FnOnce(P, Reply<R>) -> AgentRequest,
) -> Option<ClientEvent> {
    match decode::<P>(params) {
        Ok(p) => Some(ClientEvent::Request(wrap(p, Reply::new(responder)))),
        Err(err) => {
            tracing::warn!(%err, "malformed agent request");
            responder.respond(Err(err));
            None
        }
    }
}

/// Maximum character length of a `notvscode/notice` message before truncation with `...`,
/// matching VS Code 1.143.0 `NotificationViewItem.MAX_MESSAGE_LENGTH` (`workbench.desktop.main.js`
/// offset 6121501 / `normalizeLinkedText` offset 6122401).
pub const MAX_BRIDGE_NOTICE_CHARS: usize = 1000;

fn bound_notice(message: &str) -> String {
    let mut chars = message.chars();
    let bounded: String = chars.by_ref().take(MAX_BRIDGE_NOTICE_CHARS).collect();
    if chars.next().is_some() {
        format!("{bounded}...")
    } else {
        bounded
    }
}

/// Type one incoming message. Returns `None` for what needs no handling: requests for methods
/// notvscode does not implement (answered `-32601` here), malformed requests (answered
/// `-32602`), `session/update`s of a kind this build does not know, and other notifications
/// (logged).
pub fn classify(incoming: Incoming) -> Option<ClientEvent> {
    match incoming {
        Incoming::Notification { method, params } if method == method::SESSION_UPDATE => {
            match decode::<SessionNotification>(params.clone()) {
                Ok(n) => Some(ClientEvent::Update(Box::new(n))),
                Err(err) => {
                    let kind = params["update"]["sessionUpdate"].as_str().unwrap_or("?");
                    tracing::debug!(kind, %err, "skipping a session/update this build does not know");
                    None
                }
            }
        }
        Incoming::Notification { method, params } if method == method::BRIDGE_NOTICE => {
            params["message"]
                .as_str()
                .filter(|m| !m.is_empty())
                .map(|m| ClientEvent::Notice {
                    message: bound_notice(m),
                })
        }
        Incoming::Notification { method, .. } => {
            tracing::debug!(method, "ignoring notification");
            None
        }
        Incoming::Request {
            method,
            params,
            responder,
        } => match method.as_str() {
            method::FS_READ_TEXT_FILE => request(params, responder, AgentRequest::ReadTextFile),
            method::FS_WRITE_TEXT_FILE => request(params, responder, AgentRequest::WriteTextFile),
            method::SESSION_REQUEST_PERMISSION => {
                request(params, responder, |p: RequestPermissionRequest, r| {
                    AgentRequest::RequestPermission(Box::new(p), r)
                })
            }
            method::TERMINAL_CREATE => request(params, responder, AgentRequest::CreateTerminal),
            method::TERMINAL_OUTPUT => request(params, responder, AgentRequest::TerminalOutput),
            method::TERMINAL_WAIT_FOR_EXIT => {
                request(params, responder, AgentRequest::WaitForTerminalExit)
            }
            method::TERMINAL_KILL => request(params, responder, AgentRequest::KillTerminal),
            method::TERMINAL_RELEASE => request(params, responder, AgentRequest::ReleaseTerminal),
            other => {
                tracing::debug!(method = other, "answering an unknown agent request");
                responder.respond(Err(RpcError::method_not_found(other)));
                None
            }
        },
        Incoming::Response { id, result } => Some(ClientEvent::Response { id, result }),
        Incoming::Closed(info) => Some(ClientEvent::Closed(info)),
    }
}
