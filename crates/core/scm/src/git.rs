//! Running `git`: each call is `git <args>` in the repository through the app's one git
//! runner (`nv_git::output`: the login shell's environment, VS Code's `LC_ALL` and
//! `GIT_PAGER`, literal pathspecs), and a failure keeps git's output for the "Git: …"
//! message VS Code shows.
use crate::{
    log::{CommandLog, CommandLogLine},
    status::{self, Head, RepoState},
};
use std::{
    ffi::OsStr,
    io::ErrorKind,
    path::{Path, PathBuf},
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
    /// The caller cancelled the command. Never shown: whoever cancelled knows.
    #[error("Git: '{command}' was cancelled")]
    Cancelled { command: String },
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
pub(crate) fn subcommand(args: &[String]) -> String {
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

/// [`git`], killed (with everything it started) after `timeout`. Run by the app's one git
/// runner (`nv_git::output`): the login shell's environment, a process group of its own,
/// and output read for a moment after git exits at most.
pub(crate) fn git_with_timeout<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>, ScmError> {
    git_logged(cwd, args, input, timeout, None)
}

/// [`git_with_timeout`], reporting the finished command to `log`.
fn git_logged<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    input: Option<&[u8]>,
    timeout: Duration,
    log: Option<&LogSink>,
) -> Result<Vec<u8>, ScmError> {
    let started = Instant::now();
    let out = match nv_git::output(Some(cwd), args, &[], input, timeout) {
        Ok(out) => out,
        // A missing working folder is also `NotFound`; only a missing program is `GitMissing`.
        Err(e) if e.kind() == ErrorKind::NotFound && cwd.is_dir() => {
            return Err(ScmError::GitMissing);
        }
        Err(e) if e.kind() == ErrorKind::TimedOut => {
            let err = ScmError::Timeout {
                command: subcommand(&arg_strings(args)),
                secs: timeout.as_secs(),
            };
            tracing::warn!(args = ?arg_strings(args), %err, "git timed out");
            return Err(err);
        }
        Err(e) => return Err(e.into()),
    };
    if let Some(log) = log {
        log.report(
            &arg_strings(args),
            started.elapsed(),
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        );
    }
    if out.status.success() {
        return Ok(out.stdout);
    }
    let err = ScmError::Git {
        args: arg_strings(args),
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).trim_end().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
    };
    tracing::debug!(args = ?arg_strings(args), %err, "git failed");
    Err(err)
}

fn line(out: &[u8]) -> String {
    String::from_utf8_lossy(out)
        .trim_end_matches(['\r', '\n'])
        .to_string()
}

/// Where a repository's git calls are reported (the Git output channel), and which commands'
/// stdout goes with them (`git.commandsToLog`). Two repositories are equal whatever their log.
#[derive(Clone, Default)]
pub(crate) struct LogSink {
    log: Option<CommandLog>,
    commands_to_log: Vec<String>,
}

impl LogSink {
    fn report(&self, args: &[String], elapsed: Duration, stdout: &str, stderr: &str) {
        if let Some(log) = &self.log {
            let millis = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
            log(CommandLogLine::new(
                args,
                millis,
                false,
                stdout,
                stderr,
                &self.commands_to_log,
            ));
        }
    }
}

impl std::fmt::Debug for LogSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LogSink")
    }
}

impl PartialEq for LogSink {
    fn eq(&self, _: &LogSink) -> bool {
        true
    }
}

impl Eq for LogSink {}

/// A git working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    root: PathBuf,
    git_dir: PathBuf,
    log: LogSink,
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
                        log: LogSink::default(),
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

    /// This repository, with every git call it makes reported to `log`.
    pub fn with_log(mut self, log: CommandLog) -> Repository {
        self.log.log = Some(log);
        self
    }

    /// The commands (`git.commandsToLog`) whose stdout the log lines carry.
    pub fn with_logged_commands(mut self, commands: Vec<String>) -> Repository {
        self.log.commands_to_log = commands;
        self
    }

    /// The one place a repository's git is run, so the log sees every call.
    pub(crate) fn run<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        input: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Vec<u8>, ScmError> {
        git_logged(&self.root, args, input, timeout, Some(&self.log))
    }

    pub(crate) fn git<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Vec<u8>, ScmError> {
        self.run(args, None, GIT_TIMEOUT)
    }

    /// A commit: `input` on stdin, and the hooks' longer timeout.
    pub(crate) fn git_commit(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, ScmError> {
        self.run(args, Some(input), COMMIT_TIMEOUT)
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
    use std::time::Instant;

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
