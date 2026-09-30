//! Running `git`: each call is `git <args>` in the repository with VS Code's environment
//! (`LC_ALL=en_US.UTF-8` so messages parse, `GIT_PAGER=cat`) plus literal pathspecs, and a
//! failure keeps git's output for the "Git: …" message VS Code shows.
use crate::status::{self, Head, RepoState};
use std::{
    ffi::OsStr,
    io::{ErrorKind, Read, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long a git command may run before it is killed, so a hung helper or hook cannot stall
/// the Source Control view for good.
pub(crate) const GIT_TIMEOUT: Duration = Duration::from_secs(60);
/// A commit runs the user's hooks, which may take a while.
pub(crate) const COMMIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, thiserror::Error)]
pub enum ScmError {
    /// No `git` on `PATH`.
    #[error("Git not found. Install it or configure it using the 'git.path' setting.")]
    GitMissing,
    /// git ran longer than its timeout and was killed.
    #[error("Git: 'git {command}' did not finish in {secs} seconds")]
    Timeout { command: String, secs: u64 },
    /// A path given to an operation is not in the repository (git's own words).
    #[error("Git: '{}' is outside repository at '{}'", .path.display(), .root.display())]
    OutsideRepository { path: PathBuf, root: PathBuf },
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
/// and `user.email` missing gets its own text; otherwise "Git: " and a line of stderr (of
/// stdout when stderr is empty): the last one when git printed anything on stdout, else the
/// first, without an `error: ` prefix.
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
pub(crate) fn git<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    input: Option<&[u8]>,
) -> Result<Vec<u8>, ScmError> {
    git_with_timeout(cwd, args, input, GIT_TIMEOUT)
}

fn arg_strings<S: AsRef<OsStr>>(args: &[S]) -> Vec<String> {
    args.iter()
        .map(|a| a.as_ref().to_string_lossy().into_owned())
        .collect()
}

/// The git command in `args`: the first word that is not an option or a `-c`/`-C` value.
fn subcommand(args: &[String]) -> String {
    let mut words = args.iter();
    while let Some(w) = words.next() {
        match w.as_str() {
            "-c" | "-C" => {
                words.next();
            }
            w if w.starts_with('-') => {}
            w => return w.to_string(),
        }
    }
    String::new()
}

/// [`git`], killed (with everything it started) after `timeout`.
pub(crate) fn git_with_timeout<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>, ScmError> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .env("LC_ALL", "en_US.UTF-8")
        .env("LANG", "en_US.UTF-8")
        .env("GIT_PAGER", "cat")
        .env("GIT_OPTIONAL_LOCKS", "0")
        // Paths are file names, never patterns: `[id].txt` must not also match `i.txt`.
        .env("GIT_LITERAL_PATHSPECS", "1")
        // Nothing can answer a credential prompt (VS Code sets this too).
        .env("GIT_TERMINAL_PROMPT", "0")
        // Its own process group, so a timeout also ends the hooks and helpers it started.
        .process_group(0)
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
    fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        })
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // git exiting before it reads stdin is reported by its exit status below.
        if let Err(e) = stdin.write_all(input)
            && e.kind() != ErrorKind::BrokenPipe
        {
            return Err(e.into());
        }
    }
    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_millis(1);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            // SAFETY: `killpg` only sends a signal to the group `process_group(0)` made.
            unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
            let _ = child.wait();
            let err = ScmError::Timeout {
                command: subcommand(&arg_strings(args)),
                secs: timeout.as_secs(),
            };
            tracing::warn!(args = ?arg_strings(args), %err, "git timed out");
            return Err(err);
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    if status.success() {
        return Ok(stdout);
    }
    let err = ScmError::Git {
        args: arg_strings(args),
        code: status.code(),
        stdout: String::from_utf8_lossy(&stdout).trim_end().to_string(),
        stderr: String::from_utf8_lossy(&stderr).trim_end().to_string(),
    };
    tracing::debug!(args = ?arg_strings(args), %err, "git failed");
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

    pub(crate) fn git<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Vec<u8>, ScmError> {
        git(&self.root, args, None)
    }

    /// A commit: `input` on stdin, and the hooks' longer timeout.
    pub(crate) fn git_commit(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, ScmError> {
        git_with_timeout(&self.root, args, Some(input), COMMIT_TIMEOUT)
    }

    /// HEAD: the branch (`symbolic-ref --short HEAD`, unborn before the first commit) or a
    /// detached commit. Only "detached" and "no commit yet" are `None`; other failures are
    /// errors.
    pub fn head(&self) -> Result<Head, ScmError> {
        // With `--quiet` both commands exit 1, silently, for exactly those two cases.
        let quiet = |r: Result<Vec<u8>, ScmError>| match r {
            Ok(o) => Ok(Some(line(&o)).filter(|n| !n.is_empty())),
            Err(ScmError::Git { code: Some(1), .. }) => Ok(None),
            Err(e) => Err(e),
        };
        let name = quiet(self.git(&["symbolic-ref", "--quiet", "--short", "HEAD"]))?;
        let commit = quiet(self.git(&["rev-parse", "--verify", "--quiet", "HEAD"]))?;
        Ok(Head { name, commit })
    }

    /// `git status -z -uall`, HEAD, and whether a merge or a rebase is in progress.
    pub fn state(&self) -> Result<RepoState, ScmError> {
        let out = self.git(&["status", "-z", "-uall"])?;
        let entries = status::parse_status(&out);
        let mut state = RepoState::new(
            &self.root,
            &entries,
            self.head()?,
            self.git_dir.join("MERGE_HEAD").exists(),
        );
        // VS Code `getRebaseCommit`: REBASE_HEAD, with rebase-apply or rebase-merge.
        state.rebase_in_progress = self.git_dir.join("REBASE_HEAD").exists()
            && (self.git_dir.join("rebase-apply").exists()
                || self.git_dir.join("rebase-merge").exists());
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_never_prompts_for_credentials() {
        // (Literal pathspecs are pinned by `glob_characters_in_file_names_are_literal`; git
        // does not pass GIT_LITERAL_PATHSPECS on to aliases.)
        let dir = tempfile::tempdir().unwrap();
        let out = git(
            dir.path(),
            &["-c", "alias.vars=!printenv GIT_TERMINAL_PROMPT", "vars"],
            None,
        )
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&out), "0\n");
    }

    #[test]
    fn a_hung_git_is_killed_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let err = git_with_timeout(
            dir.path(),
            &["-c", "alias.hang=!sleep 30", "hang"],
            None,
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert!(matches!(err, ScmError::Timeout { .. }), "{err:?}");
        assert_eq!(
            err.to_string(),
            "Git: 'git hang' did not finish in 0 seconds"
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the sleep was killed too"
        );
    }
}
