//! The agents notvscode can run: the user's own installed, already-logged-in CLIs, spawned as
//! unmodified binaries. This crate knows which agents exist (built-ins plus the user's
//! `agents.json`), finds their binaries the way the user's shell would, and builds the command
//! that starts each one. It never reads or stores credentials: login stays with each CLI.
mod process;
mod registry;
mod search;
pub mod terminal_fuse;

pub use nv_shell_env::agent_fuse::{NO_REAL_AGENTS_VAR, refuses_real_agent};
pub use nv_shell_env::search::fallback_dirs;
pub use process::{output_with_timeout, parse_version, probe_version};
pub use registry::{
    AgentSpec, Detected, Protocol, Registry, agents_config_path, builtin_agents, install_page,
};
pub use search::{SearchPath, login_capture_pending, login_shell_path, wait_for_login_capture};

/// Lifts the test fuse for this process (`agent_host/tests/live.rs` and
/// `agent_host/tests/fuse_lift.rs` only; the static guard in `tests/guard.rs` fails any other
/// use). Behind the `live-agents` feature, which only `nv_agent_host`'s dev-dependencies
/// enable.
#[cfg(feature = "live-agents")]
pub fn allow_real_agents_for_live_tests() {
    nv_shell_env::agent_fuse::lift_for_live_tests();
}

/// Re-arms the test fuse after a scoped lift in `agent_host/tests/fuse_lift.rs`.
#[cfg(feature = "live-agents")]
pub fn rearm_real_agents_fuse() {
    nv_shell_env::agent_fuse::rearm_for_live_tests();
}
