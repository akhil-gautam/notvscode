//! A session's own checkout: `git worktree add` beside the repository, on a new branch from
//! `HEAD`, so an agent's changes stay out of the user's working tree until merged.
use nv_git::{GitError, MergeOutcome, Repo};
use nv_threads::{Thread, ThreadEvent, ThreadStore, WorktreeInfo};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("{0} is not in a git repository")]
    NotARepo(String),
    #[error("the repository has no commits yet")]
    NoCommits,
    #[error("{0} is not a session worktree of this repository")]
    NotASession(String),
    #[error("the worktree {0} has no branch")]
    NoBranch(String),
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

// ---- the lifecycle: list, merge back, delete (Task 11) -----------------------------------
//
// VS Code has no session worktrees; the semantics are ours. Only worktrees under this
// repository's `.notvscode-worktrees/<repo>/` are ever listed, merged or removed: a user's own
// worktrees are never touched. Every function runs git in the repository (hooks, config):
// the caller runs it off the UI thread, and never while the workspace is untrusted.

/// A session worktree of the repository, as the worktrees page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionWorktree {
    pub path: PathBuf,
    /// `None`: detached, or the branch is gone.
    pub branch: Option<String>,
    /// The worktree directory's name ([`Repo::worktree_dir`] names it after the thread).
    pub thread_id: String,
    /// `None`: the chat was deleted.
    pub title: Option<String>,
    /// Uncommitted changes, untracked files included.
    pub dirty: bool,
    /// Commits on its branch that the main checkout's `HEAD` does not have.
    pub ahead: u32,
}

/// The directory holding this repository's session worktrees.
fn sessions_root(repo: &Repo) -> Option<PathBuf> {
    // `worktree_dir(id)` is `<parent>/.notvscode-worktrees/<repo>/<id>` (pre-audit T11-01).
    repo.worktree_dir("x").parent().map(Path::to_path_buf)
}

/// The session worktrees of the repository `repo_cwd` is in, with their chats' titles.
pub fn session_worktrees(repo_cwd: &Path, store: Option<&ThreadStore>) -> Vec<SessionWorktree> {
    let Some(repo) = Repo::discover(repo_cwd) else {
        return Vec::new();
    };
    let Some(root) = sessions_root(&repo) else {
        return Vec::new();
    };
    let titles: Vec<(String, String)> = store
        .map(|s| s.list().into_iter().map(|t| (t.id, t.title)).collect())
        .unwrap_or_default();
    let worktrees = repo.worktrees().unwrap_or_default();
    worktrees
        .into_iter()
        .filter(|p| p.parent() == Some(root.as_path()))
        .filter_map(|path| {
            let thread_id = path.file_name()?.to_string_lossy().into_owned();
            let branch = repo.worktree_branch(&path);
            let dirty = Repo::discover(&path)
                .map(|w| !w.tree_is_clean().unwrap_or(false))
                .unwrap_or(false);
            // "Unmerged" is what `git branch -d` checks: not in the main checkout's HEAD
            // (pre-audit T11-03).
            let ahead = branch
                .as_deref()
                .and_then(|b| repo.commits_ahead("HEAD", b).ok())
                .unwrap_or(0);
            let title = titles
                .iter()
                .find(|(id, _)| *id == thread_id)
                .map(|(_, t)| t.clone());
            Some(SessionWorktree {
                path,
                branch,
                thread_id,
                title,
                dirty,
                ahead,
            })
        })
        .collect()
}

/// The branch the main checkout of `repo_cwd`'s repository is on (what a merge back merges
/// into); `None` when detached or not a repository.
pub fn current_branch(repo_cwd: &Path) -> Option<String> {
    let repo = Repo::discover(repo_cwd)?;
    repo.worktree_branch(repo.root())
}

/// What [`delete_session_worktree`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted,
    /// Nothing was removed: it has work that would be lost.
    NeedsForce {
        dirty: bool,
        unmerged_commits: u32,
    },
}

/// `w` is one of this repository's session worktrees (never a user's own).
fn owned<'a>(repo: &Repo, w: &'a SessionWorktree) -> Result<Option<&'a str>, WorktreeError> {
    if sessions_root(repo).as_deref() != w.path.parent() {
        return Err(WorktreeError::NotASession(w.path.display().to_string()));
    }
    // Only a session's own branch is ever deleted.
    Ok(w.branch.as_deref().filter(|b| b.starts_with("notvscode/")))
}

/// Remove a session worktree and its branch. Without `force`, one with uncommitted changes
/// or unmerged commits is kept ([`DeleteOutcome::NeedsForce`]).
pub fn delete_session_worktree(
    repo_cwd: &Path,
    w: &SessionWorktree,
    force: bool,
) -> Result<DeleteOutcome, WorktreeError> {
    let repo = Repo::discover(repo_cwd)
        .ok_or_else(|| WorktreeError::NotARepo(repo_cwd.display().to_string()))?;
    let branch = owned(&repo, w)?;
    if !force {
        // Asked of git now, not of the listing: it may have changed since.
        let dirty = Repo::discover(&w.path)
            .map(|r| !r.tree_is_clean().unwrap_or(false))
            .unwrap_or(false);
        let unmerged_commits = branch
            .and_then(|b| repo.commits_ahead("HEAD", b).ok())
            .unwrap_or(0);
        if dirty || unmerged_commits > 0 {
            return Ok(DeleteOutcome::NeedsForce {
                dirty,
                unmerged_commits,
            });
        }
    }
    repo.remove_session_worktree(&w.path)?;
    if let Some(b) = branch {
        repo.delete_session_branch(b, force)?;
    }
    Ok(DeleteOutcome::Deleted)
}

/// What [`merge_back`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeBack {
    Merged,
    UpToDate,
    /// Stopped on these files and aborted: the branch and the worktree stay.
    Conflicts(Vec<PathBuf>),
    /// The main checkout has changes to tracked files: nothing was done.
    MainTreeDirty,
}

/// Commit what the session left uncommitted, merge its branch into the main checkout's
/// current branch, then remove the worktree and the branch.
pub fn merge_back(repo_cwd: &Path, w: &SessionWorktree) -> Result<MergeBack, WorktreeError> {
    let repo = Repo::discover(repo_cwd)
        .ok_or_else(|| WorktreeError::NotARepo(repo_cwd.display().to_string()))?;
    let branch =
        owned(&repo, w)?.ok_or_else(|| WorktreeError::NoBranch(w.path.display().to_string()))?;
    if !repo.tracked_tree_is_clean()? {
        return Ok(MergeBack::MainTreeDirty);
    }
    let worktree = Repo::discover(&w.path)
        .ok_or_else(|| WorktreeError::NotARepo(w.path.display().to_string()))?;
    let message = format!("notvscode: {}", w.title.as_deref().unwrap_or(branch));
    worktree.commit_all(&message)?;
    let outcome = match repo.merge_session_branch(branch)? {
        MergeOutcome::Conflicts(files) => return Ok(MergeBack::Conflicts(files)),
        MergeOutcome::Merged { .. } => MergeBack::Merged,
        MergeOutcome::UpToDate => MergeBack::UpToDate,
    };
    // Merged: `branch -d` succeeds, and the branch goes exactly once (pre-audit T11-02).
    repo.remove_session_worktree(&w.path)?;
    repo.delete_session_branch(branch, false)?;
    Ok(outcome)
}
