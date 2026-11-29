//! Native adapters: agents whose CLIs do not speak ACP themselves, bridged to it in process.
//! Each bridge is an ACP agent on one side (the pipes it returns, for `Peer::from_streams`)
//! and drives the agent's own machine interface on the other: Claude Code's stream-json
//! print mode ([`claude`]) and `codex app-server` ([`codex`]). The agent host then treats
//! every agent alike. The CLIs run unmodified, signed in as the user; nothing here sees a
//! credential.
pub mod claude;
pub mod codex;
mod launch;
pub mod mcp_args;
pub mod mcp_exec;
mod server;

pub use launch::{Launch, ProcessLaunch, Transport};
pub use server::Bridged;

/// The path a `file://` uri names, percent-decoded (the host encodes spaces and the like,
/// pre-audit T14-02); any other uri as it is.
pub fn file_uri_path(uri: &str) -> String {
    let Some(rest) = uri.strip_prefix("file://") else {
        return uri.to_string();
    };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
