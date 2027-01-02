//! VS Code's extension host, run beside the editor: starting it, its wire format, and calls in
//! both directions. What the calls mean is the editor's business; nothing here draws or reads a
//! setting. The host is VS Code's own program (MIT), so extensions see the real `vscode` API.
pub mod actors;
pub mod dto;
pub mod files;
pub mod frame;
pub mod host;
pub mod message;

pub use actors::{VERSION, host_actor, main_actor};
pub use host::{CallError, Event, Host, Launch, Request, Responder, StartError};
pub use message::{Arg, Message, Reply};
