//! Source control over the `git` binary, the way VS Code's built-in Git extension drives it:
//! discovery (`rev-parse`), status (`status -z -uall`), the resource groups and decorations
//! the Source Control view shows, the repository's HEAD, staging,
//! discarding, committing and branches, line diffs for quick diff,
//! and the rows of the side-by-side and inline diff editor.
pub mod diff;
mod git;
pub mod layout;
mod ops;
pub mod status;

pub use git::{Repository, ScmError};
pub use ops::{CommitDetails, Ref, RefKind, Rev, Track, from_now, sanitize_branch_name};
pub use status::{GroupKind, Head, RepoState, Resource, Status};
