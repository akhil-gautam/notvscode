//! The chat view's model, without UI: agent markdown as blocks ([`markdown`]), a thread as the
//! items VS Code's chat list shows ([`transcript`]), the working set's summary
//! ([`working_set`]), the multi-line input's editing ([`input`]), the next message's
//! attachments ([`attachment`]) and the `#` / `@` mention under the cursor ([`mention`]). The
//! agent panel renders these.
pub mod attachment;
pub mod input;
pub mod markdown;
pub mod mention;
pub mod transcript;
pub mod working_set;
