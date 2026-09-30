//! The chat view's model, without UI: agent markdown as blocks ([`markdown`]), a thread as the
//! items VS Code's chat list shows ([`transcript`]) and the working set's summary
//! ([`working_set`]). The agent panel renders these.
pub mod markdown;
pub mod transcript;
pub mod working_set;
