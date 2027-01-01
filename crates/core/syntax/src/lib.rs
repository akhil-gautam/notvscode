//! Syntax: language registry, incremental tree-sitter parsing driven by `nv_text` change sets,
//! and an own highlight-query runner over a byte range. No UI dependencies.
mod background;
mod brackets;
mod budget;
mod edit;
mod highlight;
mod injections;
mod language;
mod outline;
mod syntax;

pub use background::OutlineJob;
pub use background::{
    last_tree_drop_thread, parse_jobs_running, parse_peak_concurrency, parses_executed,
    reset_parse_peak, trees_dropped_off_thread,
};
pub use brackets::{BracketRegions, is_literal_kind};
pub use budget::{
    FRAME_CLOCKS, TREE_BUDGET, TREE_BYTES_PER_TEXT_BYTE, advance_visibility_epoch,
    allocate_frame_clock, frame_clock_taken, release_frame_clock, set_tree_budget,
    visibility_epoch,
};
pub use edit::input_edits;
pub use highlight::{HIGHLIGHT_NAMES, HighlightId, highlight_id_for_capture};
pub use injections::{
    INJECTION_BUDGET, MAX_CACHED_INJECTION_BYTES, MAX_CACHED_LAYERS, MAX_INJECTION_BYTES,
    MAX_INJECTION_DEPTH, MAX_INJECTIONS, fence_language, script_language,
};
pub use language::{
    HighlightQuery, InjectionQuery, Language, LanguageConfig, LanguageRegistry, reverse_patterns,
};
pub use outline::{
    FlatSymbol, Symbol, SymbolKind, document_symbols, flatten, symbol_at_indices,
    symbol_indices_at, symbol_path_at,
};
pub use syntax::{
    ASYNC_PARSE_TIMEOUT, DisabledReason, MAX_HIGHLIGHT_RANGE, MAX_LAYER_TIMEOUT_ATTEMPTS,
    MAX_PARSE_BYTES, PARSE_TIMEOUT, SYNC_PARSE_MAX_BYTES, SyntaxState,
};
