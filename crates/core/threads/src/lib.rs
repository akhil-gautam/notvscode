//! Canonical agent threads: the conversation model every agent backend (ACP, native adapters)
//! maps into, its on-disk store, and the transcript a thread hands to the next agent. No UI
//! dependencies.
pub mod acp;
pub mod handoff;
pub mod model;
pub mod store;

pub use model::{
    Entry, Location, NoticeLevel, Part, PlanItem, PlanStatus, Run, Stop, TITLE_MAX_CHARS, Thread,
    ThreadEvent, ToolCall, ToolCallPatch, ToolContent, ToolKind, ToolStatus, WorktreeInfo, now_ms,
    title_from,
};
pub use store::{
    FORMAT_VERSION, Header, StoreError, ThreadLog, ThreadStore, ThreadSummary, default_dir,
};
