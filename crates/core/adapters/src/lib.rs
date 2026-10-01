//! Native adapters: agents whose CLIs do not speak ACP themselves, bridged to it in process.
//! Each bridge is an ACP agent on one side (the pipes it returns, for `Peer::from_streams`)
//! and drives the agent's own machine interface on the other: Claude Code's stream-json
//! print mode ([`claude`]) and `codex app-server` ([`codex`]). The agent host then treats
//! every agent alike. The CLIs run unmodified, signed in as the user; nothing here sees a
//! credential.
pub mod claude;
pub mod codex;
mod launch;
mod server;

pub use launch::{Launch, ProcessLaunch, Transport};
pub use server::Bridged;
