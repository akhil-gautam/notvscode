//! The agents notvscode can run: the user's own installed, already-logged-in CLIs, spawned as
//! unmodified binaries. This crate knows which agents exist (built-ins plus the user's
//! `agents.json`), finds their binaries the way the user's shell would, and builds the command
//! that starts each one. It never reads or stores credentials: login stays with each CLI.
mod process;
mod registry;
mod search;

pub use nv_shell_env::search::fallback_dirs;
pub use process::{
    NO_REAL_AGENTS_VAR, allow_real_agents_for_live_tests, output_with_timeout, parse_version,
    probe_version, refuses_real_agent,
};
pub use registry::{AgentSpec, Detected, Protocol, Registry, agents_config_path, builtin_agents};
pub use search::{SearchPath, login_capture_pending, login_shell_path, wait_for_login_capture};
