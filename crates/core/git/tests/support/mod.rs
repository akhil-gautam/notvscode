//! Every git of a test binary runs with a temp HOME, no system config and an empty global
//! config: nothing of the user's (credential helpers, signing, aliases) reaches a test.
#![allow(dead_code)] // each test binary uses a different subset
use std::sync::{Once, OnceLock};

static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();
static ISOLATE: Once = Once::new();

/// Call first in every test. The temp directory is removed at process exit when the process
/// ends through `isolate`'s own `atexit` hook.
pub fn isolate() {
    ISOLATE.call_once(|| {
        let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let global = home.path().join("gitconfig");
        std::fs::write(&global, "").unwrap();
        // SAFETY: runs once, before any test of this binary starts a git process or a thread
        // that reads the environment (every test calls `isolate` first).
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_CONFIG_GLOBAL", &global);
            libc::atexit(remove_home);
        }
    });
}

extern "C" fn remove_home() {
    if let Some(home) = HOME.get() {
        let _ = std::fs::remove_dir_all(home.path());
    }
}
