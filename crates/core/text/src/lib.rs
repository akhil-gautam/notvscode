//! Text core: rope buffer, change sets, selections, transactions, undo history, markers.
//! No UI dependencies. Byte offsets are the canonical position type.
mod changeset;
mod error;
mod rope;

pub use changeset::{Assoc, ChangeSet, Op};
pub use error::TextError;
pub use rope::{Bias, Rope, RopeBuilder};
