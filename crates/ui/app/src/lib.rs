//! What the command line and the saved session say about the windows to open at launch.
pub mod hooks;
pub mod launch;
pub mod probe;

pub use launch::{
    Env, one_window_per_folder, session_enabled, windows_to_open, with_empty_window_backups,
};
