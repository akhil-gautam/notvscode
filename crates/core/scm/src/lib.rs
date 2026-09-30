//! Source control over the `git` binary, the way VS Code's built-in Git extension drives it:
//! discovery (`rev-parse`), status (`status -z -uall`), the resource groups and decorations
//! the Source Control view shows, and the repository's HEAD.
mod git;
pub mod status;

pub use git::{Repository, ScmError};
pub use status::{GroupKind, Head, RepoState, Resource, Status};
