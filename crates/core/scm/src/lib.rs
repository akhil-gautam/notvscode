//! Source control over the `git` binary, the way VS Code's built-in Git extension drives it:
//! discovery (`rev-parse`), status (`status -z -uall`), the resource groups and decorations
//! the Source Control view shows, the repository's HEAD, staging,
//! discarding, committing and branches, line diffs for quick diff,
//! and the rows of the side-by-side and inline diff editor.
pub mod ask;
pub mod blame;
pub mod clone;
pub mod diff;
mod error_code;
mod git;
pub mod graph;
pub mod history;
pub mod hunk_stage;
pub mod input;
pub mod inspect;
pub mod layout;
mod log;
mod ops;
pub mod photos;
mod remote;
mod remote_ops;
pub mod rewrite;
mod settings;
pub mod status;
pub mod timeline;
pub mod web;

pub use error_code::{ForceMode, GitErrorCode, Operation, classify};
pub use git::{Repository, ScmError};
pub use history::{CherryPickOutcome, Stash, UndoOutcome};
pub use input::{RebaseCommit, strip_commit_message_comments};
pub use log::{CommandLog, CommandLogLine, set_command_log, set_commands_to_log, with_scoped_log};
pub use ops::{
    CommitDetails, Ref, RefKind, Rev, Track, from_now, sanitize_branch_name, sanitize_remote_name,
    short_from_now,
};
pub use remote::{
    BranchInfo, Remote, Upstream, cached_git_version, git_version, parse_git_version,
};
pub use remote_ops::{
    FetchOptions, Progress, PullOptions, PushOptions, REMOTE_TIMEOUT, SyncOptions, SyncOutcome,
    fetch_args, pull_args, push_args,
};
pub use settings::{
    ActionButtons, Autofetch, BlameSettings, GitSettings, OpenAfterClone, SettingSource,
};
pub use status::{GroupKind, Head, RepoState, Resource, Status};
