//! VS Code-compatible keymap: key chords, `when` clauses, context keys, resolution.
pub mod context;
pub mod key;
pub mod when;

pub use context::{ContextKeys, Value};
pub use key::{KeyChord, KeyParseError, parse_key_sequence};
pub use when::{WhenExpr, WhenParseError};
