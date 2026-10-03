//! Text core: rope buffer, change sets, selections, transactions, undo history, markers.
//! No UI dependencies. Byte offsets are the canonical position type.
mod buffer;
mod changeset;
mod error;
mod history;
mod marker;
mod rope;
mod selection;
mod shared;

pub use buffer::{
    Buffer, Change, LOG_WARN_LEN, LineEnding, ReaderId, TextEdit, UNDO_GROUP_INTERVAL,
};
pub use changeset::{Assoc, ChangeSet, Op};
pub use error::TextError;
pub use history::{History, Transaction, UndoGroup};
pub use marker::{Marker, MarkerId, MarkerSet};
pub use rope::{Bias, ByteChunks, Point, Rope, RopeBuilder};
pub use selection::{Affinity, SelRange, Selections};
pub use shared::SharedBuffer;
