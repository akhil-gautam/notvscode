//! Syntax: language registry, incremental tree-sitter parsing driven by `nv_text` change sets,
//! and an own highlight-query runner over a byte range. No UI dependencies.
mod background;
mod brackets;
mod edit;
mod highlight;
mod language;
mod outline;
mod syntax;

pub use background::parse_jobs_running;
pub use brackets::BracketRegions;
pub use edit::input_edits;
pub use highlight::{HIGHLIGHT_NAMES, HighlightId, highlight_id_for_capture};
pub use language::{HighlightQuery, Language, LanguageConfig, LanguageRegistry};
pub use outline::{
    FlatSymbol, Symbol, SymbolKind, document_symbols, flatten, symbol_at_indices,
    symbol_indices_at, symbol_path_at,
};
pub use syntax::{
    ASYNC_PARSE_TIMEOUT, DisabledReason, MAX_HIGHLIGHT_RANGE, MAX_PARSE_BYTES, PARSE_TIMEOUT,
    SYNC_PARSE_MAX_BYTES, SyntaxState,
};
