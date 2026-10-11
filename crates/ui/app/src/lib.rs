//! What the command line and the saved session say about the windows to open at launch.
pub mod launch;

pub use launch::{Env, session_enabled, windows_to_open, with_empty_window_backups};
