//! Text core: rope buffer, change sets, selections, transactions, undo history, markers.
//! No UI dependencies. Byte offsets are the canonical position type.
mod error;
mod rope;

pub use error::TextError;
pub use rope::{Bias, Rope, RopeBuilder};
