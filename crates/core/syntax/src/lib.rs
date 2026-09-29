//! Syntax: language registry, incremental tree-sitter parsing driven by `nv_text` change sets,
//! and an own highlight-query runner over a byte range. No UI dependencies.
mod highlight;
mod language;

pub use highlight::{HIGHLIGHT_NAMES, HighlightId, highlight_id_for_capture};
pub use language::{HighlightQuery, Language, LanguageConfig, LanguageRegistry};
