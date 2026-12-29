//! One agent working on one thread: [`AgentSession`] drives an agent over ACP, keeps the
//! canonical thread (and its log on disk) up to date, answers the agent's file, permission and
//! terminal requests, and collects what the agent changed for review. It is a plain state
//! machine: the owner feeds it the [`Input`]s from its channel and the user's actions, on one
//! thread. Documents open in editors are reached through a [`HostDelegate`]. No UI
//! dependencies.
pub mod attach;
pub mod commands;
mod delegate;
pub mod mcp;
mod permission;
mod review;
mod session;
mod worktree;

pub use delegate::{HostDelegate, NoDocuments, match_line_endings, read_lines};
/// Sweep stale `0600` `--mcp-config` files left in the app's cache dir by crashed sessions.
pub use nv_adapters::mcp_args::sweep_stale_configs as sweep_stale_mcp_configs;
/// Stop every agent process, whoever holds its session ([`nv_jsonrpc::stop_all`]): the quit.
pub use nv_jsonrpc::stop_all as stop_all_agents;
pub use permission::{PermissionSection, diff_preview, permission_sections};

/// How long agents get to exit on EOF when the app quits, before their process groups are
/// killed.
pub const QUIT_GRACE: std::time::Duration = std::time::Duration::from_millis(500);
pub use review::{ReviewDecision, apply_text_edits};
pub use session::{
    AgentRef, AgentSession, HostEvent, Input, MAX_READ_TEXT_BYTES, PermissionChoice,
    PermissionOptionInfo, PermissionPrompt, PromptError, ReviewGuard, Status, ThreadClaim, Usage,
    exit_message,
};
pub use worktree::{
    DeleteOutcome, MergeBack, SessionWorktree, WorktreeError, branch_name, create_worktree,
    current_branch, delete_session_worktree, merge_back, remove_worktree, session_worktrees,
    worktree_available,
};
