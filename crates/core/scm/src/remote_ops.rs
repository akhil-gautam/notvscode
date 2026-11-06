//! Fetch, pull, push, sync and publish: the argument lists and the flows of the git
//! extension's `Repository.fetch|pull|push|fetchTags` (bundle offset 391248..394600) and its
//! `_sync`, `checkIfMaybeRebased` and `maybeAutoStash` (539767..541851). Every call streams
//! git's stderr to the caller as progress and can be cancelled.
use crate::{
    ForceMode, GitErrorCode, Operation, Repository, ScmError, git::subcommand, log,
    remote::cached_git_version,
};
use nv_process::{CancelToken, StreamEnd};
use regex::Regex;
use std::{
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};

/// How long a network operation may run (app constant); `GIT_TIMEOUT` stays 60 s for local ones.
pub const REMOTE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Where a remote operation's progress goes and how it is cancelled.
pub struct Progress<'a> {
    pub cancel: CancelToken,
    /// Each line of git's stderr (`Receiving objects:  41% (...)`), without its terminator.
    pub on_line: &'a mut dyn FnMut(&str),
}

#[derive(Clone, Debug, Default)]
pub struct FetchOptions {
    pub remote: Option<String>,
    pub reference: Option<String>,
    pub all: bool,
    pub prune: bool,
    pub depth: Option<u32>,
    /// VS Code's `silent` only keeps the operation out of the status bar; it is the caller's.
    pub silent: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PullOptions {
    pub rebase: bool,
    pub remote: Option<String>,
    pub branch: Option<String>,
    pub tags: bool,
    pub unshallow: bool,
    pub auto_stash: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PushOptions {
    pub remote: Option<String>,
    pub refspec: Option<String>,
    pub set_upstream: bool,
    pub follow_tags: bool,
    pub tags: bool,
    pub force: ForceMode,
}

#[derive(Clone, Debug, Default)]
pub struct SyncOptions {
    pub rebase: bool,
    pub fetch_on_pull: bool,
    /// `git.pruneOnFetch`, for the fetch that `fetch_on_pull` asks for.
    pub prune_on_fetch: bool,
    pub pull_tags: bool,
    pub follow_tags: bool,
    pub auto_stash: bool,
    /// The branch looked rebased and the user said "Don't Pull": the push still runs, as in
    /// `_sync`, where the declined check only skips the pull.
    pub skip_pull: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    pub pulled: bool,
    pub pushed: bool,
}

type GitVersion = (u32, u32, u32);

pub fn fetch_args(o: &FetchOptions) -> Vec<String> {
    let mut args = vec!["fetch".to_string()];
    if let Some(remote) = &o.remote {
        args.push(remote.clone());
        args.extend(o.reference.clone());
    } else if o.all {
        args.push("--all".into());
    }
    if o.prune {
        args.push("--prune".into());
    }
    if let Some(depth) = o.depth {
        args.push(format!("--depth={depth}"));
    }
    args
}

pub fn pull_args(o: &PullOptions, git: GitVersion) -> Vec<String> {
    let mut args = vec!["pull".to_string()];
    if o.tags {
        args.push("--tags".into());
    }
    if o.unshallow {
        args.push("--unshallow".into());
    }
    if o.auto_stash && git >= (2, 27, 0) {
        args.push("--autostash".into());
    }
    if o.rebase {
        args.push("-r".into());
    }
    if let (Some(remote), Some(branch)) = (&o.remote, &o.branch) {
        args.push(remote.clone());
        args.push(branch.clone());
    }
    args
}

pub fn push_args(o: &PushOptions, git: GitVersion) -> Vec<String> {
    let mut args = vec!["push".to_string()];
    match o.force {
        ForceMode::Lease { if_includes } => {
            args.push("--force-with-lease".into());
            if if_includes && git >= (2, 30, 0) {
                args.push("--force-if-includes".into());
            }
        }
        ForceMode::Force => args.push("--force".into()),
        ForceMode::None => {}
    }
    if o.set_upstream {
        args.push("-u".into());
    }
    if o.follow_tags {
        args.push("--follow-tags".into());
    }
    if o.tags {
        args.push("--tags".into());
    }
    args.extend(o.remote.clone());
    args.extend(o.refspec.clone());
    args
}

static UP_TO_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Already up to date").expect("fixed"));
static UNSTAGED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)Cannot pull with rebase: You have unstaged changes").expect("fixed")
});

/// The pull catch's rewrite of a dirty work tree's message (bundle offset 392125).
fn rewrite_pull_error(err: ScmError) -> ScmError {
    match err {
        ScmError::Git {
            args,
            code,
            stdout,
            stderr,
        } => {
            let dirty = crate::classify(Operation::Pull, &stdout, &stderr)
                == Some(GitErrorCode::DirtyWorkTree);
            let stderr = if dirty {
                UNSTAGED
                    .replace(
                        &stderr,
                        "Cannot pull with rebase, you have unstaged changes",
                    )
                    .into_owned()
            } else {
                stderr
            };
            ScmError::Git {
                args,
                code,
                stdout,
                stderr,
            }
        }
        other => other,
    }
}

/// Whether `maybeAutoStash` stashes: `git.autoStash` on, git older than 2.27 (which has no
/// `--autostash`), and staged or tracked-modified changes.
fn needs_stash(auto_stash: bool, git: GitVersion, staged: bool, tracked_modified: bool) -> bool {
    auto_stash && git < (2, 27, 0) && (staged || tracked_modified)
}

/// Run `git args` in `cwd`, streamed and cancellable, with a deadline, logged: the body of
/// [`Repository::run_remote`], also what a clone (which has no repository yet) runs. `Cancelled`
/// and `TimedOut` are [`ScmError::Cancelled`] and [`ScmError::Timeout`].
pub(crate) fn stream_git(
    cwd: &Path,
    args: &[String],
    p: &mut Progress,
    timeout: Duration,
) -> Result<Vec<u8>, ScmError> {
    let cancel = p.cancel.clone();
    crate::git::retry_run(
        || stream_git_once(cwd, args, p, timeout),
        // A cancel ends the wait: the next try would be cancelled at once.
        |wait| {
            let until = Instant::now() + wait;
            while Instant::now() < until {
                if cancel.is_cancelled() {
                    return Err(ScmError::Cancelled {
                        command: subcommand(args),
                    });
                }
                std::thread::sleep(CANCEL_POLL.min(until - Instant::now()));
            }
            Ok(())
        },
    )
}

/// How often a retry's wait looks at the cancel token.
const CANCEL_POLL: Duration = Duration::from_millis(10);

fn stream_git_once(
    cwd: &Path,
    args: &[String],
    p: &mut Progress,
    timeout: Duration,
) -> Result<Vec<u8>, ScmError> {
    let mut cmd = nv_git::command(Some(cwd));
    cmd.args(args);
    let started = Instant::now();
    let on_line = &mut *p.on_line;
    let out = match nv_process::output_streaming(cmd, None, timeout, &p.cancel, &mut |s| on_line(s))
    {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && cwd.is_dir() => {
            return Err(ScmError::GitMissing);
        }
        Err(e) => return Err(e.into()),
    };
    let (status, cancelled) = match out.end {
        StreamEnd::Exited(status) => (Some(status), false),
        StreamEnd::Cancelled => (None, true),
        // VS Code logs nothing for a command that never finished.
        StreamEnd::TimedOut => (None, false),
    };
    if (status.is_some() || cancelled)
        && let Some(sink) = log::sink()
    {
        sink.report(args, started.elapsed(), cancelled, &out.stdout, &out.stderr);
    }
    let Some(status) = status else {
        return Err(if cancelled {
            ScmError::Cancelled {
                command: subcommand(args),
            }
        } else {
            ScmError::Timeout {
                command: subcommand(args),
                secs: timeout.as_secs(),
            }
        });
    };
    if status.success() {
        return Ok(out.stdout);
    }
    Err(ScmError::Git {
        args: args.to_vec(),
        code: status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).trim_end().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
    })
}

impl Repository {
    /// The one place a network git command is run: streamed, cancellable, with a deadline, and
    /// logged. `Cancelled` and `TimedOut` are [`ScmError::Cancelled`] and [`ScmError::Timeout`].
    pub(crate) fn run_remote(
        &self,
        args: &[String],
        p: &mut Progress,
    ) -> Result<Vec<u8>, ScmError> {
        self.run_remote_with_timeout(args, p, REMOTE_TIMEOUT)
    }

    /// [`run_remote`](Self::run_remote) with a deadline of the caller's choice (tests).
    #[doc(hidden)]
    pub fn run_remote_with_timeout(
        &self,
        args: &[String],
        p: &mut Progress,
        timeout: Duration,
    ) -> Result<Vec<u8>, ScmError> {
        stream_git(self.root(), args, p, timeout)
    }

    fn version() -> GitVersion {
        cached_git_version().unwrap_or((0, 0, 0))
    }

    /// `git fetch`: the remote (and a ref), or every remote, with `--prune` and `--depth`.
    pub fn fetch(&self, o: &FetchOptions, p: &mut Progress) -> Result<(), ScmError> {
        self.run_remote(&fetch_args(o), p).map(|_| ())
    }

    /// `git fetch <remote> refs/tags/<t>:refs/tags/<t>...`, replacing local tags with `force`.
    pub fn fetch_tags(
        &self,
        remote: &str,
        tags: &[String],
        force: bool,
        p: &mut Progress,
    ) -> Result<(), ScmError> {
        let mut args = vec!["fetch".to_string(), remote.to_string()];
        args.extend(tags.iter().map(|t| format!("refs/tags/{t}:refs/tags/{t}")));
        if force {
            args.push("--force".into());
        }
        self.run_remote(&args, p).map(|_| ())
    }

    /// `git pull`; `Ok(true)` when something changed (stdout is not "Already up to date").
    /// With `auto_stash` on a git older than 2.27 the changes are stashed around it.
    pub fn pull(&self, o: &PullOptions, p: &mut Progress) -> Result<bool, ScmError> {
        self.pull_for_git(Self::version(), o, p)
    }

    /// [`pull`](Self::pull) as the given git version would run it (tests).
    #[doc(hidden)]
    pub fn pull_for_git(
        &self,
        git: GitVersion,
        o: &PullOptions,
        p: &mut Progress,
    ) -> Result<bool, ScmError> {
        self.auto_stashed(o.auto_stash, git, p, |p| self.pull_unstashed(o, git, p))
    }

    fn pull_unstashed(
        &self,
        o: &PullOptions,
        git: GitVersion,
        p: &mut Progress,
    ) -> Result<bool, ScmError> {
        let out = self
            .run_remote(&pull_args(o, git), p)
            .map_err(rewrite_pull_error)?;
        Ok(!UP_TO_DATE.is_match(&String::from_utf8_lossy(&out)))
    }

    /// `git push`.
    pub fn push(&self, o: &PushOptions, p: &mut Progress) -> Result<(), ScmError> {
        self.run_remote(&push_args(o, Self::version()), p)
            .map(|_| ())
    }

    /// `git log --oneline --cherry HEAD...HEAD@{upstream} --`: true when the output starts
    /// with `=` (`checkIfMaybeRebased`: its pattern has no `m` flag): a commit of the branch
    /// has a patch-equal twin upstream, so the branch was probably rebased since it was
    /// pushed. Any failure is `false`.
    pub fn maybe_rebased(&self) -> Result<bool, ScmError> {
        let name = self.head().ok().and_then(|h| h.name).unwrap_or_default();
        let range = format!("{name}...{name}@{{upstream}}");
        match self.git(&["log", "--oneline", "--cherry", &range, "--"]) {
            Ok(out) => Ok(out.starts_with(b"=")),
            Err(ScmError::Git { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// The extension's `_sync` for the checked-out branch and its upstream: `fetch --all` when
    /// asked, a pull, and, unless the remote is read-only and when the branch has commits the
    /// upstream lacks (or no upstream is known), a push of `name:upstream`. The caller has
    /// asked about a rebased branch ([`maybe_rebased`](Self::maybe_rebased)) and read the
    /// settings.
    pub fn sync(&self, o: &SyncOptions, p: &mut Progress) -> Result<SyncOutcome, ScmError> {
        self.sync_with(o, p, || {})
    }

    /// [`sync`](Self::sync), calling `pulled` when the fetch and pull phase is over (before
    /// the push): `_sync`'s cancellable notification wraps only that phase (GE 542076).
    pub fn sync_with(
        &self,
        o: &SyncOptions,
        p: &mut Progress,
        pulled: impl FnOnce(),
    ) -> Result<SyncOutcome, ScmError> {
        let git = Self::version();
        self.auto_stashed(o.auto_stash, git, p, |p| {
            let info = self.branch_info()?;
            let (remote, branch, refspec) = match (&info.name, &info.upstream) {
                (Some(name), Some(up)) => (
                    Some(up.remote.clone()),
                    Some(up.name.clone()),
                    Some(format!("{name}:{}", up.name)),
                ),
                _ => (None, None, None),
            };
            if o.fetch_on_pull {
                let all = FetchOptions {
                    all: true,
                    prune: o.prune_on_fetch,
                    ..FetchOptions::default()
                };
                self.fetch(&all, p)?;
            }
            let mut outcome = SyncOutcome::default();
            if !o.skip_pull {
                let pull = PullOptions {
                    rebase: o.rebase,
                    remote: remote.clone(),
                    branch,
                    tags: o.pull_tags,
                    unshallow: false,
                    auto_stash: o.auto_stash,
                };
                // Stashed around the whole sync already, so not again.
                outcome.pulled = self.pull_unstashed(&pull, git, p)?;
            }
            pulled();
            if let Some(name) = &remote
                && self
                    .remotes()?
                    .iter()
                    .any(|r| &r.name == name && r.is_read_only)
            {
                return Ok(outcome);
            }
            if info.upstream.as_ref().is_none_or(|up| up.ahead > 0) {
                let push = PushOptions {
                    remote,
                    refspec,
                    follow_tags: o.follow_tags,
                    ..PushOptions::default()
                };
                self.push(&push, p)?;
                outcome.pushed = true;
            }
            Ok(outcome)
        })
    }

    /// `maybeAutoStash`: `stash push -u` before `f` and `stash pop --index` after it, when
    /// [`needs_stash`] says so; otherwise just `f`.
    fn auto_stashed<T>(
        &self,
        auto_stash: bool,
        git: GitVersion,
        p: &mut Progress,
        f: impl FnOnce(&mut Progress) -> Result<T, ScmError>,
    ) -> Result<T, ScmError> {
        let stash = auto_stash && git < (2, 27, 0) && {
            let state = self.state()?;
            let tracked = state
                .working_tree
                .iter()
                .any(|r| !matches!(r.status, crate::Status::Untracked | crate::Status::Ignored));
            needs_stash(auto_stash, git, !state.index.is_empty(), tracked)
        };
        if !stash {
            return f(p);
        }
        self.git_stash(&["stash", "push", "-u"])?;
        let result = f(p);
        let popped = self.git_stash(&["stash", "pop", "--index"]);
        match (result, popped) {
            (Err(e), _) => Err(e),
            (Ok(_), Err(e)) => Err(e),
            (Ok(value), Ok(_)) => Ok(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn fetch_args_are_vs_codes() {
        let o = FetchOptions {
            remote: Some("origin".into()),
            reference: Some("main".into()),
            prune: true,
            depth: Some(1),
            ..FetchOptions::default()
        };
        assert_eq!(
            fetch_args(&o),
            s(&["fetch", "origin", "main", "--prune", "--depth=1"])
        );
        let all = FetchOptions {
            all: true,
            ..FetchOptions::default()
        };
        assert_eq!(fetch_args(&all), s(&["fetch", "--all"]));
        assert_eq!(fetch_args(&FetchOptions::default()), s(&["fetch"]));
        // A remote beats `all`.
        let both = FetchOptions {
            remote: Some("up".into()),
            all: true,
            ..FetchOptions::default()
        };
        assert_eq!(fetch_args(&both), s(&["fetch", "up"]));
        // A ref without a remote is nothing.
        let lone = FetchOptions {
            reference: Some("main".into()),
            ..FetchOptions::default()
        };
        assert_eq!(fetch_args(&lone), s(&["fetch"]));
    }

    #[test]
    fn pull_args_are_vs_codes() {
        let o = PullOptions {
            rebase: true,
            remote: Some("origin".into()),
            branch: Some("main".into()),
            tags: true,
            unshallow: true,
            auto_stash: true,
        };
        assert_eq!(
            pull_args(&o, (2, 39, 0)),
            s(&[
                "pull",
                "--tags",
                "--unshallow",
                "--autostash",
                "-r",
                "origin",
                "main"
            ])
        );
        assert!(!pull_args(&o, (2, 26, 9)).contains(&"--autostash".to_string()));
        assert!(pull_args(&o, (2, 27, 0)).contains(&"--autostash".to_string()));
        let no_branch = PullOptions {
            remote: Some("origin".into()),
            ..PullOptions::default()
        };
        assert_eq!(pull_args(&no_branch, (2, 39, 0)), s(&["pull"]));
    }

    #[test]
    fn force_push_uses_lease_and_if_includes_by_default() {
        let lease = PushOptions {
            remote: Some("origin".into()),
            refspec: Some("main".into()),
            force: ForceMode::Lease { if_includes: true },
            ..PushOptions::default()
        };
        assert_eq!(
            push_args(&lease, (2, 45, 0)),
            s(&[
                "push",
                "--force-with-lease",
                "--force-if-includes",
                "origin",
                "main"
            ])
        );
        assert_eq!(
            push_args(&lease, (2, 29, 0)),
            s(&["push", "--force-with-lease", "origin", "main"])
        );
        let plain_lease = PushOptions {
            force: ForceMode::Lease { if_includes: false },
            ..lease.clone()
        };
        assert_eq!(
            push_args(&plain_lease, (2, 45, 0)),
            s(&["push", "--force-with-lease", "origin", "main"])
        );
        let force = PushOptions {
            force: ForceMode::Force,
            ..lease.clone()
        };
        assert_eq!(
            push_args(&force, (2, 45, 0)),
            s(&["push", "--force", "origin", "main"])
        );
        // `-u`, `--follow-tags`, `--tags`, in that order, never both kinds of force.
        let all = PushOptions {
            set_upstream: true,
            follow_tags: true,
            tags: true,
            ..lease
        };
        let args = push_args(&all, (2, 45, 0));
        assert_eq!(
            args,
            s(&[
                "push",
                "--force-with-lease",
                "--force-if-includes",
                "-u",
                "--follow-tags",
                "--tags",
                "origin",
                "main"
            ])
        );
        assert!(!args.contains(&"--force".to_string()));
    }

    #[test]
    fn only_an_old_git_with_changes_stashes() {
        assert!(needs_stash(true, (2, 26, 0), true, false));
        assert!(needs_stash(true, (2, 26, 0), false, true));
        assert!(
            !needs_stash(true, (2, 26, 0), false, false),
            "untracked only"
        );
        assert!(
            !needs_stash(true, (2, 27, 0), true, true),
            "--autostash exists"
        );
        assert!(!needs_stash(false, (2, 26, 0), true, true), "setting off");
    }

    #[test]
    fn the_pull_rewrite_touches_only_a_dirty_tree_message() {
        let err = |stdout: &str, stderr: &str| ScmError::Git {
            args: s(&["pull", "-r"]),
            code: Some(128),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        let ScmError::Git { stderr, .. } = rewrite_pull_error(err(
            "",
            "error: cannot pull with rebase: You have unstaged changes.\nerror: Please commit or stash them.",
        )) else {
            panic!()
        };
        assert_eq!(
            stderr,
            "error: Cannot pull with rebase, you have unstaged changes.\nerror: Please commit or stash them."
        );
        // The same words after a conflict are not a dirty tree: left alone.
        let text = "Cannot pull with rebase: You have unstaged changes";
        let ScmError::Git { stderr, .. } =
            rewrite_pull_error(err("CONFLICT (content): Merge conflict in a.txt", text))
        else {
            panic!()
        };
        assert_eq!(stderr, text);
        // And the rewritten text is still a dirty work tree.
        assert_eq!(
            crate::classify(
                Operation::Pull,
                "",
                "Cannot pull with rebase, you have unstaged changes."
            ),
            Some(GitErrorCode::DirtyWorkTree)
        );
    }
}
