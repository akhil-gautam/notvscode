//! VS Code-compatible keymap: key chords, `when` clauses, context keys, resolution.
pub mod context;
pub mod key;
mod keymap;
pub mod when;

pub use context::{ContextKeys, Value};
pub use key::{KeyChord, KeyParseError, parse_key_sequence};
pub use keymap::{Binding, Keymap, LoadReport, Resolution};
pub use when::{WhenExpr, WhenParseError};
