//! Language intelligence over the Language Server Protocol: positions in UTF-16, document
//! URIs, incremental text sync, the client that runs one server, the table of servers, and
//! the hub that runs them for a window's documents. No UI dependencies; the shell drives it.
pub mod client;
pub mod code_action;
pub mod code_lens;
pub mod completion;
pub mod debounce;
pub mod diagnostics;
pub mod document_link;
pub mod document_symbol;
pub mod dynamic;
pub mod edit;
pub mod folding;
pub mod format;
pub mod framing;
pub mod fuzzy;
pub mod hub;
pub mod inlay_hint;
pub mod launch;
pub mod locations;
pub mod markdown;
pub mod on_type;
pub mod outline;
mod pending;
pub mod position;
pub mod registry;
pub mod selection_range;
pub mod semantic_tokens;
pub mod shell_env;
pub mod sync;
pub mod uri;
pub mod watch;

pub use client::{
    ExitInfo, LanguageServer, LogLine, QUIT_WAIT, Reply, RequestError, STOP_TIMEOUT, ServerEvent,
    ServerId, ServerRequest, StartOptions, wait_for_stops,
};
pub use completion::{CompletionModel, Match, Suggestion};
pub use diagnostics::{
    Counts, DiagnosticStore, MAX_MARKERS_PER_FILE, Marker, MarkerNav, Related, Selected, Severity,
    SortOrder, pack_number,
};
pub use edit::{
    Change, DocumentEdits, EditError, FileOp, apply_text_edits, check_text_edits, text_edits,
    workspace_edit_changes, workspace_edit_documents, workspace_edit_files,
};
pub use fuzzy::{FuzzyOptions, FuzzyScore};
pub use hub::{
    Document, HubConfig, HubEvent, IDLE_TIMEOUT, LspHub, MAX_RESTARTS, MAX_SYNC_BYTES,
    RESTART_WINDOW, RootTrust, ServerLog, ServerRef,
};
pub use launch::{Launcher, ProcessLauncher, ServerCommand, Transport};
pub use locations::{Reference, ReferencesModel};
pub use lsp_types as lsp;
pub use position::{to_byte_range, to_offset, to_position, to_range};
pub use registry::{Registry, SearchPath, ServerSpec};
pub use sync::content_changes;
pub use uri::{path_to_uri, uri_to_path};
pub use watch::{EventQueue, FileChangeKind, Watchers, did_change_watched_files, in_dot_git};
