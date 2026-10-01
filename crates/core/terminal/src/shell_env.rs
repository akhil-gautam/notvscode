//! The login shell's environment (VS Code `getResolvedShellEnv`), read once off the UI thread
//! by [`nv_shell_env`], which the language servers share; terminals start from it (profile
//! detection included).
use std::sync::Arc;

pub use nv_shell_env::{Probe, SHELL_ENV_TIMEOUT, ShellEnvError, resolve, resolved};

/// Start reading the login shell's environment on a background thread (once: later calls
/// return the same read), unless this process was started from a terminal and so already
/// has it (VS Code skips it when launched from its CLI); `None` then.
pub fn resolve_in_background() -> Option<Arc<Probe>> {
    nv_shell_env::start(crate::launch::system_shell)
}
