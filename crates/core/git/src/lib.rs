//! The git operations agent sessions need, through the user's `git` CLI: checkpoints (the
//! working tree as a tree object, taken without touching the user's index or history) to
//! review what an agent changed on disk, and worktrees to give a session its own checkout.
pub mod askpass;
mod run;
mod worktree_ops;

pub use run::{
    command, output, recorded_git_calls, start_git_call_recording, stop_git_call_recording,
};
pub use worktree_ops::MergeOutcome;

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Output,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

/// How long one git command may run before it is killed (a lock held elsewhere, an
/// fsmonitor or filter that hangs).
pub const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// `git worktree add` checks out the whole tree and runs post-checkout hooks and LFS
/// filters: cut short, it leaves a half-made worktree registered.
pub const WORKTREE_ADD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("cannot run git: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("git {args} did not finish within {timeout:?}")]
    Timeout { args: String, timeout: Duration },
    #[error("git {args} failed ({code:?}): {stderr}")]
    Failed {
        args: String,
        code: Option<i32>,
        stderr: String,
    },
}

/// The working tree at one moment, as a git tree id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Checkpoint(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// Relative to the repository root.
    pub path: PathBuf,
    pub kind: ChangeKind,
}

static NEXT_INDEX: AtomicU64 = AtomicU64::new(0);

/// A repository, by its working tree root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    root: PathBuf,
    timeout: Duration,
}

fn run_in(
    dir: &Path,
    args: &[&OsStr],
    env: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<Output, GitError> {
    let mut full: Vec<&OsStr> = vec![
        OsStr::new("-C"),
        dir.as_os_str(),
        OsStr::new("-c"),
        OsStr::new("core.quotepath=off"),
    ];
    full.extend_from_slice(args);
    let joined = || {
        args.iter()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let out = match run::output(None, &full, env, None, timeout) {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Err(GitError::Timeout {
                args: joined(),
                timeout,
            });
        }
        Err(e) => return Err(e.into()),
    };
    if out.status.success() {
        Ok(out)
    } else {
        Err(GitError::Failed {
            args: joined(),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
    }
}

fn text(out: Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

impl Repo {
    /// The repository containing `dir`, if any (and if git is installed).
    pub fn discover(dir: &Path) -> Option<Repo> {
        let out = run_in(
            dir,
            &[OsStr::new("rev-parse"), OsStr::new("--show-toplevel")],
            &[],
            GIT_TIMEOUT,
        )
        .ok()?;
        Some(Repo {
            root: PathBuf::from(text(out)),
            timeout: GIT_TIMEOUT,
        })
    }

    /// This repository with each git command limited to `timeout` instead of
    /// [`GIT_TIMEOUT`].
    pub fn with_timeout(mut self, timeout: Duration) -> Repo {
        self.timeout = timeout;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn git(&self, args: &[&str]) -> Result<Output, GitError> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        run_in(&self.root, &args, &[], self.timeout)
    }

    /// The commit `HEAD` points at; `None` in a repository with no commits yet.
    pub fn head(&self) -> Option<String> {
        self.git(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .ok()
            .map(text)
    }

    /// Snapshot the working tree (tracked and untracked files, minus ignored ones) as a tree
    /// object. Works on a copy of the index, so the user's staging area is untouched and the
    /// copy's stat cache keeps it fast in large repositories.
    pub fn checkpoint(&self) -> Result<Checkpoint, GitError> {
        let index = PathBuf::from(text(self.git(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "index",
        ])?));
        let tmp = std::env::temp_dir().join(format!(
            "notvscode-index-{}-{}",
            std::process::id(),
            NEXT_INDEX.fetch_add(1, Ordering::SeqCst)
        ));
        if index.exists() {
            std::fs::copy(&index, &tmp)?;
        }
        let env = [("GIT_INDEX_FILE", tmp.as_os_str())];
        let result = run_in(
            &self.root,
            &[
                OsStr::new("add"),
                OsStr::new("-A"),
                OsStr::new("--"),
                OsStr::new("."),
            ],
            &env,
            self.timeout,
        )
        .and_then(|_| run_in(&self.root, &[OsStr::new("write-tree")], &env, self.timeout));
        let _ = std::fs::remove_file(&tmp);
        Ok(Checkpoint(text(result?)))
    }

    /// Files that differ between two checkpoints (or any tree-ish), sorted by path.
    pub fn changes(&self, from: &str, to: &str) -> Result<Vec<FileChange>, GitError> {
        let out = self.git(&[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-status",
            from,
            to,
        ])?;
        let mut fields = out.stdout.split(|&b| b == 0).filter(|f| !f.is_empty());
        let mut changes = Vec::new();
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            let kind = match status.first() {
                Some(b'A') => ChangeKind::Added,
                Some(b'D') => ChangeKind::Deleted,
                _ => ChangeKind::Modified,
            };
            changes.push(FileChange {
                path: PathBuf::from(String::from_utf8_lossy(path).into_owned()),
                kind,
            });
        }
        Ok(changes)
    }

    /// The exact bytes of `path` (relative to the root) in tree-ish `tree`; `None` if it is
    /// absent there. Any other failure is an error, never mistaken for "absent".
    pub fn read(&self, tree: &str, path: &Path) -> Result<Option<Vec<u8>>, GitError> {
        let spec = format!("{tree}:{}", path.to_string_lossy());
        match self.git(&["cat-file", "blob", &spec]) {
            Ok(out) => Ok(Some(out.stdout)),
            Err(e) => {
                let p = path.to_string_lossy();
                let listed = self.git(&["ls-tree", "-z", "--name-only", tree, "--", &p])?;
                if listed.stdout.is_empty() {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Where a session worktree for this repository lives: beside the repository, never
    /// inside it (so the repository's own tooling does not see it).
    pub fn worktree_dir(&self, id: &str) -> PathBuf {
        let name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".into());
        let parent = self.root.parent().unwrap_or(&self.root);
        parent.join(".notvscode-worktrees").join(name).join(id)
    }

    /// `git worktree add -b <branch> <path> <base>`.
    pub fn add_worktree(&self, path: &Path, branch: &str, base: &str) -> Result<(), GitError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let path = path.to_string_lossy();
        let words = ["worktree", "add", "--quiet", "-b", branch, &path, base];
        let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        run_in(
            &self.root,
            &args,
            &[],
            self.timeout.max(WORKTREE_ADD_TIMEOUT),
        )?;
        Ok(())
    }

    /// Remove a worktree (and its uncommitted changes) and delete its branch if it was merged
    /// or has no commits of its own; an unmerged branch is kept.
    pub fn remove_worktree(&self, path: &Path, branch: &str) -> Result<(), GitError> {
        let p = path.to_string_lossy();
        self.git(&["worktree", "remove", "--force", &p])?;
        if let Err(e) = self.git(&["branch", "-d", branch]) {
            tracing::info!("keeping branch {branch}: {e}");
        }
        Ok(())
    }

    /// Paths of this repository's worktrees, the main one first.
    pub fn worktrees(&self) -> Result<Vec<PathBuf>, GitError> {
        let out = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        Ok(out
            .stdout
            .split(|&b| b == 0)
            .filter_map(|f| f.strip_prefix(b"worktree "))
            .map(|p| PathBuf::from(String::from_utf8_lossy(p).into_owned()))
            .collect())
    }
}
