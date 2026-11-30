//! What the session worktree lifecycle needs from git (list, merge back, delete): every
//! method runs through [`Repo`]'s own `git` (timeouts, the login environment). The names are
//! specific to session worktrees so they never collide with the history operations Source
//! Control adds (interface I7). VS Code has no equivalent; the semantics are ours.
use crate::{GitError, Repo, text};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// What merging a session branch into the current branch did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged {
        commit: String,
    },
    UpToDate,
    /// The merge stopped on these files (relative to the root) and was aborted.
    Conflicts(Vec<PathBuf>),
}

/// The identity a commit falls back to when the repository has none (`user.email` unset), so
/// a merge back never fails for want of it.
const FALLBACK_IDENTITY: [&str; 4] = [
    "-c",
    "user.name=notvscode",
    "-c",
    "user.email=notvscode@localhost",
];

impl Repo {
    fn git_os(&self, args: &[&str]) -> Result<std::process::Output, GitError> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        crate::run_in(&self.root, &args, &[], self.timeout)
    }

    /// No changes at all: `git status --porcelain=v1 -z --untracked-files=all` says nothing.
    /// For a session worktree, where an untracked file is the agent's work.
    pub fn tree_is_clean(&self) -> Result<bool, GitError> {
        let out = self.git_os(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        Ok(out.stdout.is_empty())
    }

    /// No change to a tracked file (untracked files are ignored). For the main checkout
    /// before a merge: almost every checkout has untracked files, and `git merge` refuses on
    /// its own when one would be overwritten (pre-audit T11-04).
    pub fn tracked_tree_is_clean(&self) -> Result<bool, GitError> {
        let out = self.git_os(&["status", "--porcelain=v1", "-z", "--untracked-files=no"])?;
        Ok(out.stdout.is_empty())
    }

    /// `git rev-list --count base..branch`: commits on `branch` that `base` does not have.
    pub fn commits_ahead(&self, base: &str, branch: &str) -> Result<u32, GitError> {
        let range = format!("{base}..{branch}");
        let out = self.git_os(&["rev-list", "--count", &range])?;
        Ok(text(out).trim().parse().unwrap_or(0))
    }

    /// The branch checked out in `worktree` (`git -C <wt> symbolic-ref --short -q HEAD`);
    /// `None` when it is detached or gone.
    pub fn worktree_branch(&self, worktree: &Path) -> Option<String> {
        let args = [
            OsStr::new("symbolic-ref"),
            OsStr::new("--short"),
            OsStr::new("-q"),
            OsStr::new("HEAD"),
        ];
        let out = crate::run_in(worktree, &args, &[], self.timeout).ok()?;
        Some(text(out)).filter(|b| !b.is_empty())
    }

    /// `-c user.name=… -c user.email=…` when the repository has no `user.email`.
    fn identity(&self) -> &'static [&'static str] {
        let has_email = self
            .git_os(&["config", "user.email"])
            .is_ok_and(|o| !text(o).trim().is_empty());
        if has_email { &[] } else { &FALLBACK_IDENTITY }
    }

    /// Commit everything (`git add -A`, then `git commit`); `None` when there was nothing to
    /// commit. Returns the new commit.
    pub fn commit_all(&self, message: &str) -> Result<Option<String>, GitError> {
        self.git_os(&["add", "-A"])?;
        // `diff --cached --quiet` exits 1 when something is staged.
        if self.git_os(&["diff", "--cached", "--quiet"]).is_ok() {
            return Ok(None);
        }
        let mut args: Vec<&str> = self.identity().to_vec();
        args.extend(["commit", "--quiet", "-m", message]);
        self.git_os(&args)?;
        Ok(self.head())
    }

    /// `git merge --no-ff --no-edit <branch>` into the current branch. A conflict lists the
    /// conflicted files and aborts the merge, leaving the tree as it was.
    pub fn merge_session_branch(&self, branch: &str) -> Result<MergeOutcome, GitError> {
        // Nothing to merge: the branch is already in HEAD.
        if self
            .git_os(&["merge-base", "--is-ancestor", branch, "HEAD"])
            .is_ok()
        {
            return Ok(MergeOutcome::UpToDate);
        }
        let mut args: Vec<&str> = self.identity().to_vec();
        args.extend(["merge", "--no-ff", "--no-edit", branch]);
        match self.git_os(&args) {
            Ok(_) => Ok(MergeOutcome::Merged {
                commit: self.head().unwrap_or_default(),
            }),
            Err(e) => {
                let conflicts: Vec<PathBuf> = self
                    .git_os(&["diff", "--name-only", "-z", "--diff-filter=U"])
                    .map(|o| {
                        o.stdout
                            .split(|&b| b == 0)
                            .filter(|f| !f.is_empty())
                            .map(|f| PathBuf::from(String::from_utf8_lossy(f).into_owned()))
                            .collect()
                    })
                    .unwrap_or_default();
                // Whatever stopped it, no half-made merge is left behind.
                let _ = self.git_os(&["merge", "--abort"]);
                if conflicts.is_empty() {
                    Err(e)
                } else {
                    Ok(MergeOutcome::Conflicts(conflicts))
                }
            }
        }
    }

    /// `git branch -d` (or `-D` with `force`).
    pub fn delete_session_branch(&self, branch: &str, force: bool) -> Result<(), GitError> {
        self.git_os(&["branch", if force { "-D" } else { "-d" }, branch])?;
        Ok(())
    }

    /// `git worktree remove --force <path>`, and nothing else: unlike
    /// [`Repo::remove_worktree`], the branch is left for the caller (pre-audit T11-02).
    pub fn remove_session_worktree(&self, path: &Path) -> Result<(), GitError> {
        let p = path.to_string_lossy();
        self.git_os(&["worktree", "remove", "--force", &p])?;
        Ok(())
    }
}
