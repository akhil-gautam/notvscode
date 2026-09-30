//! Language intelligence over the Language Server Protocol: positions in UTF-16, document
//! URIs, incremental text sync, and the client that runs one server. No UI dependencies; the
//! shell drives it.
pub mod client;
pub mod launch;
pub mod position;
pub mod sync;
pub mod uri;

pub use client::{
    ExitInfo, LanguageServer, Reply, RequestError, ServerEvent, ServerId, ServerRequest,
    StartOptions,
};
pub use launch::{Launcher, ProcessLauncher, ServerCommand, Transport};
pub use lsp_types as lsp;
pub use position::{to_byte_range, to_offset, to_position, to_range};
pub use sync::content_changes;
pub use uri::{path_to_uri, uri_to_path};
