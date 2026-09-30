//! Running `git`: each call is `git <args>` in the repository with VS Code's environment
//! (`LC_ALL=en_US.UTF-8` so messages parse, `GIT_PAGER=cat`) plus literal pathspecs, and a
//! failure keeps git's output for the "Git: …" message VS Code shows.
use crate::status::{self, Head, RepoState};
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, thiserror::Error)]
pub enum ScmError {
    /// No `git` on `PATH`.
    #[error("Git not found. Install it or configure it using the 'git.path' setting.")]
    GitMissing,
    /// git ran and failed.
    #[error("{}", git_message(.stdout, .stderr))]
    Git {
        args: Vec<String>,
        code: Option<i32>,
        stdout: String,
        stderr: String,
    },
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// VS Code's message for a failed git command (`commands.ts` `createCommand`): `user.name`
/// and `user.email` missing gets its own text; otherwise "Git: " and the first line of
/// stderr (the last line of stdout when there is any), without an `error: ` prefix.
fn git_message(stdout: &str, stderr: &str) -> String {
    if stderr.contains("Please tell me who you are") {
        return "Make sure you configure your \"user.name\" and \"user.email\" in git.".into();
    }
    let text = if !stderr.is_empty() { stderr } else { stdout };
    let text = text.strip_prefix("error: ").unwrap_or(text);
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    let line = if stdout.is_empty() {
        lines.first()
    } else {
        lines.last()
    };
    match line {
        Some(line) => format!("Git: {line}"),
        None => "Git error".into(),
    }
}

/// Run `git args` in `cwd`, feeding `input` to stdin; stdout on success.
pub(crate) fn git(cwd: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, ScmError> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .env("LC_ALL", "en_US.UTF-8")
        .env("LANG", "en_US.UTF-8")
        .env("GIT_PAGER", "cat")
        .env("GIT_OPTIONAL_LOCKS", "0")
        // Paths are file names, never patterns: `[id].txt` must not also match `i.txt`.
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        // A missing working folder is also `NotFound`; only a missing program is `GitMissing`.
        Err(e) if e.kind() == ErrorKind::NotFound && cwd.is_dir() => {
            return Err(ScmError::GitMissing);
        }
        Err(e) => return Err(e.into()),
    };
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // git exiting before it reads stdin is reported by its exit status below.
        if let Err(e) = stdin.write_all(input)
            && e.kind() != ErrorKind::BrokenPipe
        {
            return Err(e.into());
        }
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let err = ScmError::Git {
        args: args.iter().map(|a| a.to_string()).collect(),
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).trim_end().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
    };
    tracing::debug!(?args, %err, "git failed");
    Err(err)
}

fn line(out: &[u8]) -> String {
    String::from_utf8_lossy(out)
        .trim_end_matches(['\r', '\n'])
        .to_string()
}

/// A git working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    root: PathBuf,
    git_dir: PathBuf,
}

impl Repository {
    /// The repository `dir` is in (`git rev-parse --show-toplevel`), or `None` when it is not
    /// in a working tree (not a repository, a bare one, inside `.git`, or one git refuses to
    /// open). Only a missing `git` is an error.
    pub fn discover(dir: &Path) -> Result<Option<Repository>, ScmError> {
        match git(
            dir,
            &["rev-parse", "--show-toplevel", "--absolute-git-dir"],
            None,
        ) {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out);
                let mut lines = text.lines();
                match (lines.next(), lines.next()) {
                    (Some(root), Some(git_dir)) if !root.is_empty() => Ok(Some(Repository {
                        root: PathBuf::from(root),
                        git_dir: PathBuf::from(git_dir),
                    })),
                    _ => Ok(None),
                }
            }
            Err(ScmError::Git { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `git.init`: `git init` in `dir`, then the new repository (`None` if git made one that
    /// is not a working tree there, such as with `init.bare` set).
    pub fn init(dir: &Path) -> Result<Option<Repository>, ScmError> {
        git(dir, &["init"], None)?;
        Repository::discover(dir)
    }

    /// The working tree's top folder, as git prints it (symlinks resolved).
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The repository is above `folder` (VS Code's "found in the parent folders" case).
    pub fn is_parent_of(&self, folder: &Path) -> bool {
        let folder = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        folder != self.root
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<Vec<u8>, ScmError> {
        git(&self.root, args, None)
    }

    pub(crate) fn git_input(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, ScmError> {
        git(&self.root, args, Some(input))
    }

    /// HEAD: the branch (`symbolic-ref --short HEAD`, unborn before the first commit) or a
    /// detached commit.
    pub fn head(&self) -> Result<Head, ScmError> {
        let name = self
            .git(&["symbolic-ref", "--short", "HEAD"])
            .ok()
            .map(|o| line(&o))
            .filter(|n| !n.is_empty());
        let commit = self
            .git(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .ok()
            .map(|o| line(&o))
            .filter(|c| !c.is_empty());
        Ok(Head { name, commit })
    }

    /// `git status -z -uall`, HEAD, and whether a merge is in progress.
    pub fn state(&self) -> Result<RepoState, ScmError> {
        let out = self.git(&["status", "-z", "-uall"])?;
        let entries = status::parse_status(&out);
        Ok(RepoState::new(
            &self.root,
            &entries,
            self.head()?,
            self.git_dir.join("MERGE_HEAD").exists(),
        ))
    }
}
