//! Source control over the `git` binary, the way VS Code's built-in Git extension drives it:
//! discovery (`rev-parse`), status (`status -z -uall`), the resource groups and decorations
//! the Source Control view shows, the repository's HEAD, staging,
//! discarding, committing and branches, and line diffs for the diff editor and quick diff.
pub mod diff;
mod git;
mod ops;
pub mod status;

pub use git::{Repository, ScmError};
pub use ops::{Ref, RefKind, Rev};
pub use status::{GroupKind, Head, RepoState, Resource, Status};
