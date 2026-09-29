use std::ops::Range;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TextError {
    #[error("offset {0} is not on a valid boundary")]
    InvalidOffset(usize),
    #[error("range {0:?} is not valid")]
    InvalidRange(Range<usize>),
    #[error("length mismatch: expected {expected}, actual {actual}")]
    LengthMismatch { expected: usize, actual: usize },
}
