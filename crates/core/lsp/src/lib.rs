//! Language intelligence over the Language Server Protocol: positions in UTF-16, document
//! URIs, incremental text sync. No UI dependencies; the shell drives it.
pub mod position;
pub mod sync;
pub mod uri;

pub use lsp_types as lsp;
pub use position::{to_byte_range, to_offset, to_position, to_range};
pub use sync::content_changes;
pub use uri::{path_to_uri, uri_to_path};
