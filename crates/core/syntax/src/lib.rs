//! Syntax: language registry, incremental tree-sitter parsing driven by `nv_text` change sets,
//! and an own highlight-query runner over a byte range. No UI dependencies.
mod edit;
mod highlight;
mod language;
mod syntax;

pub use edit::input_edits;
pub use highlight::{HIGHLIGHT_NAMES, HighlightId, highlight_id_for_capture};
pub use language::{HighlightQuery, Language, LanguageConfig, LanguageRegistry};
pub use syntax::{
    DisabledReason, MAX_HIGHLIGHT_RANGE, MAX_PARSE_BYTES, PARSE_TIMEOUT, SyntaxState,
};
