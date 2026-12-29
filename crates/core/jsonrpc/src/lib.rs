//! JSON-RPC 2.0 over newline-delimited streams, for agents spoken to over their stdio (ACP,
//! Codex's app server). No UI dependencies and no async runtime: the peer runs on its own
//! threads and hands incoming messages to an `async_channel` any executor can drain.
pub mod message;
pub mod peer;

pub use message::{Message, ParseError, RequestId, RpcError};
pub use peer::{
    CONNECTION_CLOSED, CallError, CloseInfo, EVENTS_CAPACITY, ExitInfo, Incoming, LineRead,
    MAX_LINE_BYTES, MAX_OUTBOUND_QUEUE_BYTES, Peer, PendingResponse, Responder, SHUTDOWN_GRACE,
    STDERR_TAIL_BYTES, Stop, read_line, stop_all,
};
