//! VS Code-compatible keymap: key chords, `when` clauses, context keys, resolution.
pub mod context;
pub mod edit;
pub mod editor_model;
pub mod key;
mod keymap;
pub mod layout;
pub mod when;

pub use context::{ContextKeys, Value};
pub use key::{KeyChord, KeyParseError, mac_label, parse_key_sequence};
pub use keymap::{Binding, Keymap, Layer, LoadReport, Resolution};
pub use layout::{ISO_KEY, KeyboardLayout, MAC_KEY_CODES, PhysicalKey};
pub use when::{WhenExpr, WhenParseError};
