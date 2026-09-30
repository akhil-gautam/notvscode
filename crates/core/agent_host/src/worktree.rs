//! A session's own checkout: `git worktree add` beside the repository, on a new branch from
//! `HEAD`, so an agent's changes stay out of the user's working tree until merged.
use nv_git::{GitError, Repo};
use nv_threads::{Thread, ThreadEvent, WorktreeInfo};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("{0} is not in a git repository")]
    NotARepo(String),
    #[error("the repository has no commits yet")]
    NoCommits,
    #[error(transparent)]
    Git(#[from] GitError),
}

/// The branch a thread's worktree is on.
pub fn branch_name(thread: &Thread) -> String {
    let short: String = thread.id.chars().filter(|c| *c != '-').take(8).collect();
    format!("notvscode/{short}")
}

/// Whether a thread working in `cwd` could have its own worktree: `cwd` is in a git
/// repository with a commit to branch from. Runs git; call it off the UI thread.
pub fn worktree_available(cwd: &Path) -> bool {
    Repo::discover(cwd).is_some_and(|r| r.head().is_some())
}

/// Give `thread` its own worktree and record it in the thread; sessions started on the
/// thread afterwards work there.
pub fn create_worktree(thread: &mut Thread) -> Result<WorktreeInfo, WorktreeError> {
    let repo = Repo::discover(&thread.cwd)
        .ok_or_else(|| WorktreeError::NotARepo(thread.cwd.display().to_string()))?;
    let base = repo.head().ok_or(WorktreeError::NoCommits)?;
    let path = repo.worktree_dir(&thread.id);
    let branch = branch_name(thread);
    repo.add_worktree(&path, &branch, &base)?;
    let info = WorktreeInfo { path, branch, base };
    thread.apply(&ThreadEvent::Worktree(info.clone()));
    Ok(info)
}

/// Remove the thread's worktree and its uncommitted changes. Its branch stays if it has
/// commits of its own.
pub fn remove_worktree(thread: &Thread) -> Result<(), WorktreeError> {
    let Some(w) = &thread.worktree else {
        return Ok(());
    };
    let repo = Repo::discover(&thread.cwd)
        .ok_or_else(|| WorktreeError::NotARepo(thread.cwd.display().to_string()))?;
    repo.remove_worktree(&w.path, &w.branch)?;
    Ok(())
}
