//! The chat view's model, without UI: agent markdown as blocks ([`markdown`]), a thread as the
//! items VS Code's chat list shows ([`transcript`]), the working set's summary
//! ([`working_set`]) and the multi-line input's editing ([`input`]). The agent panel renders
//! these.
pub mod input;
pub mod markdown;
pub mod transcript;
pub mod working_set;
