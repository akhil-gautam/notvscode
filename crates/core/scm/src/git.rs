//! Running `git`: each call is `git <args>` in the repository through the app's one git
//! runner (`nv_git::output`: the login shell's environment, VS Code's `LC_ALL` and
//! `GIT_PAGER`, literal pathspecs), and a failure keeps git's output for the "Git: …"
//! message VS Code shows.
use crate::{
    log,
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
        Some(line) => format!("Git: {}", crate::log::redact_url_userinfo(line)),
        None => "Git error".into(),
    }
}

/// `retryRun` (GE 549466): how many times a command that failed on a lock is run again.
const RETRIES: u32 = 10;

/// Whether `retryRun` runs the failed command again: a locked repository always, a ref that
/// cannot be locked or a rebase onto several branches only for the operations with `retry`
/// (Fetch, Pull and Sync, whose pull phase is a `git pull`; GE ~428000). A command that
/// failed on a lock changed nothing, so running it again is running the operation again.
///
/// Only `git pull` ever has those two codes (VS Code 1.143.0 sets them in `pull`'s catch
/// alone, GE 393551; `push`'s catch, GE 394321, and the generic table, GE 364817, have no
/// such pattern), so Sync's push phase is retried on a locked repository only, in the bundle
/// as here: a flag for the whole Sync would change nothing.
pub(crate) fn retries(err: &ScmError) -> bool {
    use crate::{GitErrorCode::*, Operation};
    let ScmError::Git { args, .. } = err else {
        return false;
    };
    match err.code() {
        Some(RepositoryIsLocked) => true,
        Some(CantLockRef | CantRebaseMultipleBranches) => matches!(
            crate::error_code::operation(args),
            Operation::Fetch | Operation::Pull
        ),
        _ => false,
    }
}

/// `retryRun`: `run`, and while it fails on a lock (see [`retries`]) up to [`RETRIES`] more
/// times, `wait`ing r²·50 ms before try r + 1. `wait` may end the waiting with an error
/// (a cancelled remote operation).
pub(crate) fn retry_run<T>(
    mut run: impl FnMut() -> Result<T, ScmError>,
    mut wait: impl FnMut(Duration) -> Result<(), ScmError>,
) -> Result<T, ScmError> {
    let mut tries = 0u32;
    loop {
        tries += 1;
        match run() {
            Err(err) if tries <= RETRIES && retries(&err) => {
                tracing::debug!(%err, tries, "git failed on a lock; trying again");
                wait(Duration::from_millis(50 * u64::from(tries * tries)))?;
            }
            result => return result,
        }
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

fn redacted_args<S: AsRef<OsStr>>(args: &[S]) -> Vec<String> {
    args.iter()
        .map(|a| crate::log::redact_url_userinfo(&a.as_ref().to_string_lossy()))
        .collect()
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
    git_logged(cwd, args, &[], input, timeout)
}

/// [`git_with_timeout`] for the call of [`Repository::run`] and the free functions alike: the
/// one place git is run, and so the one place the process-wide log (`log::set`) hears of it.
fn git_logged<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    env: &[(&str, &OsStr)],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>, ScmError> {
    retry_run(
        || git_logged_once(cwd, args, env, input, timeout),
        |wait| {
            std::thread::sleep(wait);
            Ok(())
        },
    )
}

fn git_logged_once<S: AsRef<OsStr>>(
    cwd: &Path,
    args: &[S],
    env: &[(&str, &OsStr)],
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>, ScmError> {
    let started = Instant::now();
    let out = match nv_git::output(Some(cwd), args, env, input, timeout) {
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
            tracing::warn!(args = ?redacted_args(args), %err, "git timed out");
            return Err(err);
        }
        Err(e) => return Err(e.into()),
    };
    // No sink, no work: nothing is converted or copied for a log nobody reads.
    if let Some(sink) = log::sink() {
        sink.report(
            &arg_strings(args),
            started.elapsed(),
            false,
            &out.stdout,
            &out.stderr,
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
    tracing::debug!(args = ?redacted_args(args), %err, "git failed");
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
    /// `--git-common-dir`: the git dir itself, except in a linked worktree, whose git dir is
    /// `<common>/worktrees/<name>` (its `config` and refs live in the common dir).
    common_dir: PathBuf,
}

impl Repository {
    /// The repository `dir` is in (`git rev-parse --show-toplevel`), or `None` when it is not
    /// in a working tree (not a repository, a bare one, inside `.git`, or one git refuses to
    /// open). Only a missing `git` is an error.
    pub fn discover(dir: &Path) -> Result<Option<Repository>, ScmError> {
        match git(
            dir,
            &[
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ],
            None,
        ) {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out);
                let mut lines = text.lines();
                match (lines.next(), lines.next(), lines.next()) {
                    (Some(root), Some(git_dir), common) if !root.is_empty() => {
                        // Printed relative to `dir` unless it is elsewhere.
                        let common_dir = match common.filter(|c| !c.is_empty()) {
                            Some(c) => dir.join(c),
                            None => PathBuf::from(git_dir),
                        };
                        let common_dir = common_dir.canonicalize().unwrap_or(common_dir);
                        Ok(Some(Repository {
                            root: PathBuf::from(root),
                            git_dir: PathBuf::from(git_dir),
                            common_dir,
                        }))
                    }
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

    /// The common git dir (`--git-common-dir`): [`Self::git_dir`] unless this is a linked
    /// worktree.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// The repository is above `folder` (VS Code's "found in the parent folders" case).
    pub fn is_parent_of(&self, folder: &Path) -> bool {
        let folder = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        folder != self.root
    }

    /// The one place a repository's git is run.
    pub(crate) fn run<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        input: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Vec<u8>, ScmError> {
        git_logged(&self.root, args, &[], input, timeout)
    }

    /// `git args` with extra environment and a deadline of the caller's choice.
    pub(crate) fn run_env(
        &self,
        args: &[&str],
        env: &[(&str, &OsStr)],
        timeout: Duration,
    ) -> Result<Vec<u8>, ScmError> {
        git_logged(&self.root, args, env, None, timeout)
    }

    /// `git stash push -u` / `pop --index` for `maybeAutoStash`. Git's own cleanup of the
    /// untracked files it stashed uses a pathspec, which `GIT_LITERAL_PATHSPECS` (set for
    /// every call) breaks: the files stay, and the pop then fails on them.
    pub(crate) fn git_stash(&self, args: &[&str]) -> Result<Vec<u8>, ScmError> {
        let env = [("GIT_LITERAL_PATHSPECS", OsStr::new("0"))];
        git_logged(&self.root, args, &env, None, GIT_TIMEOUT)
    }

    pub(crate) fn git<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Vec<u8>, ScmError> {
        self.run(args, None, GIT_TIMEOUT)
    }

    /// `git args` through the app's git runner but out of the command log: for what the app
    /// runs and VS Code does not (Output > Git shows VS Code's commands).
    pub(crate) fn git_unlogged(&self, args: &[&str]) -> std::io::Result<std::process::Output> {
        nv_git::output(Some(&self.root), args, &[], None, GIT_TIMEOUT)
    }

    /// A commit: `input` on stdin, and the hooks' longer timeout. With `require_user_config`
    /// git runs as `git -c user.useConfigOnly=true commit ...`, as the extension's
    /// `commit` does while `git.requireGitUserConfig` is on (GE 387900).
    pub(crate) fn git_commit(
        &self,
        args: &[&str],
        input: &[u8],
        require_user_config: bool,
    ) -> Result<Vec<u8>, ScmError> {
        let mut all = Vec::with_capacity(args.len() + 2);
        if require_user_config {
            all.extend(["-c", "user.useConfigOnly=true"]);
        }
        all.extend_from_slice(args);
        self.run(&all, Some(input), COMMIT_TIMEOUT)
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
        // One more git call, only while a rebase is stopped.
        if state.rebase_in_progress {
            state.rebase_commit = self.rebase_commit();
        }
        state.cherry_pick_in_progress = self.git_dir.join("CHERRY_PICK_HEAD").exists();
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_args_and_git_message_redact_url_userinfo() {
        let args = ["clone", "https://user:token@example.com/r.git", "/dest"];
        let logged = redacted_args(&args);
        assert_eq!(
            logged,
            ["clone", "https://<redacted>@example.com/r.git", "/dest"]
        );
        // What git is given is untouched.
        assert_eq!(arg_strings(&args), args);
        let msg = git_message(
            "",
            "fatal: unable to access 'https://user:token@example.com/r.git': The requested URL returned error: 403",
        );
        assert!(!msg.contains("user:token"), "{msg}");
        assert!(
            msg.contains("https://<redacted>@example.com/r.git"),
            "{msg}"
        );
    }

    fn failed(args: &[&str], stderr: &str) -> ScmError {
        ScmError::Git {
            args: args.iter().map(|a| a.to_string()).collect(),
            code: Some(128),
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }

    /// FW-3: `retryRun`'s rule, per command.
    #[test]
    fn retry_run_retries_locks_always_and_ref_locks_only_with_retry() {
        let locked = "fatal: Unable to create '/r/.git/index.lock': File exists.\n\nAnother git process seems to be running in this repository, or the lock file may be stale";
        let ref_lock =
            "error: cannot lock ref 'refs/remotes/origin/a/b': 'refs/remotes/origin/a' exists";
        let multi = "fatal: Cannot rebase onto multiple branches.";
        assert!(retries(&failed(&["add", "--", "a"], locked)));
        assert!(retries(&failed(&["checkout", "-q", "-b", "x"], locked)));
        assert!(retries(&failed(&["pull", "--tags", "origin"], ref_lock)));
        assert!(retries(&failed(&["pull", "--rebase"], multi)));
        assert!(!retries(&failed(
            &["checkout", "-q", "-b", "x/y"],
            ref_lock
        )));
        assert!(!retries(&failed(&["rebase", "a", "b"], multi)));
        assert!(!retries(&failed(&["push", "origin"], "rejected")));
        // G2F1 M-2: a push's ref lock has no code (GE 394321), in a Sync too.
        assert!(!retries(&failed(
            &["push", "origin", "main:main"],
            ref_lock
        )));
        assert!(!retries(&ScmError::GitMissing));
    }

    #[test]
    fn retry_run_tries_ten_more_times_after_r_squared_times_50_ms() {
        let locked = "Another git process seems to be running in this repository";
        let mut waits = Vec::new();
        let mut runs = 0;
        let result: Result<(), ScmError> = retry_run(
            || {
                runs += 1;
                Err(failed(&["add"], locked))
            },
            |d| {
                waits.push(d.as_millis());
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(runs, 11);
        assert_eq!(
            waits,
            [50, 200, 450, 800, 1250, 1800, 2450, 3200, 4050, 5000]
        );
        // A wait that ends with an error ends the retries with it.
        let mut runs = 0;
        let result: Result<(), ScmError> = retry_run(
            || {
                runs += 1;
                Err(failed(&["fetch"], locked))
            },
            |_| {
                Err(ScmError::Cancelled {
                    command: "fetch".into(),
                })
            },
        );
        assert!(matches!(result, Err(ScmError::Cancelled { .. })));
        assert_eq!(runs, 1);
    }
    use std::time::Instant;

    /// A temp HOME, no system config and an empty global config for the git of these tests.
    fn isolate() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let home = tempfile::tempdir().unwrap().keep();
            std::fs::write(home.join("gitconfig"), "").unwrap();
            HOME.set(home.clone()).unwrap();
            // SAFETY: runs once, before the first git of any test of this binary.
            unsafe {
                std::env::set_var("HOME", &home);
                std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
                std::env::set_var("GIT_CONFIG_GLOBAL", home.join("gitconfig"));
                libc::atexit(remove_home);
            }
        });
    }

    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

    extern "C" fn remove_home() {
        if let Some(home) = HOME.get() {
            let _ = std::fs::remove_dir_all(home);
        }
    }

    #[test]
    fn git_never_prompts_for_credentials() {
        isolate();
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
        isolate();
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
