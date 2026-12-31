//! Operations that move a branch, each with a way back: reset, revert, a rebase planned commit
//! by commit, and the point the branch was at before.
use crate::{
    Repository, ScmError,
    git::COMMIT_TIMEOUT,
    graph::{GraphCommit, GraphQuery, Scope},
    inspect::plain,
};
use std::{ffi::OsStr, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    /// The changes of the commits left behind stay staged.
    Soft,
    /// They stay as unstaged changes.
    Mixed,
    /// The files become those of the commit. What was not committed is stashed first.
    Hard,
}

/// Where HEAD was: what an undo goes back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    /// `None` when HEAD was detached.
    pub branch: Option<String>,
    pub commit: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pick,
    Reword,
    /// Joined to the commit before it, with both messages.
    Squash,
    /// Joined to the commit before it, without its message.
    Fixup,
    Drop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub action: Action,
    pub hash: String,
    pub subject: String,
    /// The new message, for [`Action::Reword`].
    pub message: Option<String>,
}

/// Why `plan` cannot run.
pub fn plan_problem(plan: &[Step]) -> Option<&'static str> {
    let first = plan.iter().find(|s| s.action != Action::Drop);
    match first {
        None => Some("Every commit is dropped. Reset the branch instead."),
        Some(s) if matches!(s.action, Action::Squash | Action::Fixup) => {
            Some("The oldest commit has nothing before it to be joined to.")
        }
        Some(_)
            if plan
                .iter()
                .any(|s| s.action == Action::Reword && s.empty_message()) =>
        {
            Some("A reworded commit needs a message.")
        }
        Some(_) => None,
    }
}

impl Step {
    fn empty_message(&self) -> bool {
        self.message.as_deref().is_none_or(|m| m.trim().is_empty())
    }
}

/// `'…'` for `sh`.
fn quoted(path: &std::path::Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

impl Repository {
    pub fn point(&self) -> Result<Point, ScmError> {
        let head = self.head()?;
        let commit = head
            .commit
            .ok_or_else(|| ScmError::Io(std::io::Error::other("There is no commit yet.")))?;
        Ok(Point {
            branch: head.name,
            commit,
        })
    }

    /// `git reset`. A hard one first stashes what is not committed, so nothing is lost;
    /// `true` when it did.
    pub fn reset(&self, commit: &str, mode: ResetMode) -> Result<bool, ScmError> {
        let commit = plain(commit)?;
        let flag = match mode {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        };
        let mut stashed = false;
        if mode == ResetMode::Hard && !self.git(&["status", "--porcelain"])?.is_empty() {
            let short = commit.get(..7).unwrap_or(commit);
            let message = format!("Before the reset to {short}");
            self.git_stash(&["stash", "push", "-u", "-m", &message])?;
            stashed = true;
        }
        self.git(&["reset", flag, commit, "--"])?;
        Ok(stashed)
    }

    /// Go back to `point`: the branch moves there and the files with it. Changes that are not
    /// committed are kept, or git refuses and nothing moves.
    pub fn go_back(&self, point: &Point) -> Result<(), ScmError> {
        let now = self.head()?;
        if now.name != point.branch {
            let to = point.branch.as_deref().unwrap_or(&point.commit);
            return Err(ScmError::Io(std::io::Error::other(format!(
                "Check out '{to}' first: the branch changed since."
            ))));
        }
        self.git(&["reset", "--keep", plain(&point.commit)?, "--"])
            .map(|_| ())
    }

    /// Puts `path` in the working tree as it is in `commit`. What the file has that is not
    /// committed is stashed first; `true` when it was.
    pub fn restore_file(&self, commit: &str, path: &std::path::Path) -> Result<bool, ScmError> {
        let commit = plain(commit)?;
        let spec = path.to_string_lossy();
        // Asked first: a commit without the file must not cost a stash.
        self.git(&["cat-file", "-e", &format!("{commit}:{}", spec)])?;
        let dirty = !self
            .git(&["status", "--porcelain", "--", &spec])?
            .is_empty();
        if dirty {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let message = format!("Before {name} was restored");
            // Stash calls read patterns, and `[id].tsx` is one.
            let only = format!(":(top,literal){spec}");
            self.git_stash(&["stash", "push", "-u", "-m", &message, "--", &only])?;
        }
        let source = format!("--source={commit}");
        self.git(&["restore", &source, "--worktree", "--", &spec])?;
        Ok(dirty)
    }

    /// `commit` as a patch `git am` takes.
    pub fn patch(&self, commit: &str) -> Result<String, ScmError> {
        let out = self.git(&["format-patch", "-1", "--stdout", plain(commit)?])?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    pub fn rename_a_branch(&self, name: &str, to: &str) -> Result<(), ScmError> {
        self.git(&["branch", "-m", plain(name)?, plain(to)?])
            .map(|_| ())
    }

    /// A commit that takes `hash` back. A merge is taken back towards its first parent.
    pub fn revert(&self, hash: &str, merge: bool) -> Result<(), ScmError> {
        let mut args = vec!["revert", "--no-edit"];
        if merge {
            args.extend(["-m", "1"]);
        }
        args.push(plain(hash)?);
        self.run(&args, None, COMMIT_TIMEOUT).map(|_| ())
    }

    pub fn revert_abort(&self) -> Result<(), ScmError> {
        self.git(&["revert", "--abort"]).map(|_| ())
    }

    /// The commits HEAD has after `base` (all of them without one), oldest first, each picked.
    pub fn rebase_plan(&self, base: Option<&str>) -> Result<Vec<Step>, ScmError> {
        let range = match base {
            Some(base) => format!("{}..HEAD", plain(base)?),
            None => "HEAD".into(),
        };
        let commits: Vec<GraphCommit> = self.graph(&GraphQuery {
            scope: Scope::Refs(vec![range]),
            limit: 1000,
            ..Default::default()
        })?;
        Ok(commits
            .into_iter()
            .rev()
            .filter(|c| c.parents.len() < 2)
            .map(|c| Step {
                action: Action::Pick,
                hash: c.hash,
                subject: c.subject,
                message: None,
            })
            .collect())
    }

    /// `git rebase -i` with `plan` as its list. It stops at a conflict like any rebase; the
    /// messages of the plan wait in the git folder until the next one.
    pub fn rebase_with(&self, base: Option<&str>, plan: &[Step]) -> Result<(), ScmError> {
        if let Some(problem) = plan_problem(plan) {
            return Err(ScmError::Io(std::io::Error::other(problem)));
        }
        let dir: PathBuf = self.git_dir().join("notvscode-rebase");
        std::fs::create_dir_all(&dir)?;
        let mut todo = String::new();
        for (n, step) in plan.iter().enumerate() {
            let verb = match step.action {
                Action::Pick | Action::Reword => "pick",
                Action::Squash => "squash",
                Action::Fixup => "fixup",
                Action::Drop => "drop",
            };
            todo.push_str(&format!("{verb} {}\n", plain(&step.hash)?));
            if step.action == Action::Reword
                && let Some(message) = &step.message
            {
                let file = dir.join(format!("message-{n}"));
                std::fs::write(&file, message)?;
                todo.push_str(&format!(
                    "exec git commit --amend --quiet --no-verify -F {}\n",
                    quoted(&file)
                ));
            }
        }
        let list = dir.join("todo");
        std::fs::write(&list, todo)?;
        // Git runs `<editor> <its list>`: ours is copied over it.
        let editor = format!("cp {}", quoted(&list));
        let mut args = vec!["rebase", "-i", "--autostash", "--no-autosquash"];
        args.push(match base {
            Some(base) => plain(base)?,
            None => "--root",
        });
        self.run_env(
            &args,
            &[
                ("GIT_SEQUENCE_EDITOR", OsStr::new(&editor)),
                ("GIT_EDITOR", OsStr::new("true")),
            ],
            COMMIT_TIMEOUT,
        )
        .map(|_| ())
    }
}
