//! Agent Client Protocol v1, client side: notvscode talks to coding agents (Gemini CLI,
//! OpenCode, …) over their stdio. Wire types come from `agent-client-protocol-schema`
//! (re-exported as [`schema`]); the connection is an [`nv_jsonrpc::Peer`]. No UI dependencies.
pub mod client;
pub mod terminals;

pub use agent_client_protocol_schema as schema;
pub use client::{
    AcpClient, AgentInfo, AgentRequest, AuthMethodInfo, ClientEvent, Reply, classify,
    client_capabilities, decode, initialize_request, method, text_block,
};
pub use terminals::{
    DEFAULT_OUTPUT_LIMIT, MAX_LIVE_TERMINALS, MAX_OUTPUT_LIMIT, TerminalSnapshot, Terminals,
};
