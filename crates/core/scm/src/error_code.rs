//! What a failed git command means, read from its output the way VS Code's git extension does:
//! `XD` (the generic stderr patterns, in this order; bundle offset 364741 of
//! `extensions/git/dist/main.js`), then the patterns of `Repository.fetch|pull|push` and the
//! stash methods, which assign over the generic code in their `catch` blocks.
use crate::git::{ScmError, subcommand};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitErrorCode {
    RepositoryIsLocked,
    AuthenticationFailed,
    NotAGitRepository,
    BadConfigFile,
    CantCreatePipe,
    RepositoryNotFound,
    CantAccessRemote,
    BranchNotFullyMerged,
    NoRemoteReference,
    BranchAlreadyExists,
    InvalidBranchName,
    DirtyWorkTree,
    NotASafeGitRepository,
    WorktreeContainsChanges,
    WorktreeAlreadyExists,
    WorktreeBranchAlreadyUsed,
    PushRejected,
    ForcePushWithLeaseRejected,
    ForcePushWithLeaseIfIncludesRejected,
    PermissionDenied,
    RemoteConnectionError,
    NoUpstreamBranch,
    Conflict,
    NoUserNameConfigured,
    CantLockRef,
    CantRebaseMultipleBranches,
    TagConflict,
    NoRemoteRepositorySpecified,
    BranchFastForwardRejected,
    NoLocalChanges,
    NoStashFound,
    LocalChangesOverwritten,
    StashConflict,
    CherryPickEmpty,
    CherryPickConflict,
}

/// How a push forces (`Repository.push`: `sn.Force`, `ForceWithLease`, `ForceWithLeaseIfIncludes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForceMode {
    #[default]
    None,
    Force,
    Lease {
        if_includes: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Fetch,
    Pull,
    Push { force: ForceMode },
    Stash,
    Merge,
    Rebase,
    CherryPick,
    Commit,
    Other,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// The first row whose pattern is found in `text`.
fn first(rows: &[(&LazyLock<Regex>, GitErrorCode)], text: &str) -> Option<GitErrorCode> {
    rows.iter()
        .find(|(pattern, _)| pattern.is_match(text))
        .map(|&(_, code)| code)
}

macro_rules! patterns {
    ($($name:ident = $pattern:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| re($pattern));)*
    };
}

patterns! {
    LOCKED = r"Another git process seems to be running in this repository|If no other git process is currently running";
    AUTH = r"(?i)Authentication failed";
    NOT_A_REPO = r"(?i)Not a git repository";
    BAD_CONFIG = r"bad config file";
    PIPE = r"cannot make pipe for command substitution|cannot create standard input pipe";
    REPO_NOT_FOUND = r"Repository not found";
    UNABLE_TO_ACCESS = r"unable to access";
    NOT_MERGED = r"branch '.+' is not fully merged";
    NO_REMOTE_REF = r"Couldn't find remote ref";
    BRANCH_EXISTS = r"A branch named '.+' already exists";
    INVALID_BRANCH = r"'.+' is not a valid branch name";
    COMMIT_OR_STASH = r"Please,? commit your changes or stash them";
    DUBIOUS = r"detected dubious ownership in repository at";
    WT_CHANGES = r"contains modified or untracked files|use --force to delete it";
    WT_EXISTS = r"fatal: '[^']+' already exists";
    WT_BRANCH_USED = r"is already used by worktree at";

    NO_REMOTE_SPECIFIED = r"No remote repository specified\.";
    COULD_NOT_READ = r"Could not read from remote repository";
    NON_FF = r"(?m)! \[rejected\].*\(non-fast-forward\)";

    PULL_CONFLICT = r"(?m)^CONFLICT \([^)]+\): \b";
    WHO_ARE_YOU = r"Please tell me who you are\.";
    PULL_DIRTY = r"(?i)Pull(?:ing)? is not possible because you have unmerged files|Cannot pull with rebase[:,] You have unstaged changes|Your local changes to the following files would be overwritten|Please, commit your changes before you can merge";
    CANT_LOCK = r"(?i)cannot lock ref|unable to update local ref";
    MULTI_REBASE = r"(?i)cannot rebase onto multiple branches";
    TAG_CLOBBER = r"(?m)! \[rejected\].*\(would clobber existing tag\)";

    PUSH_FAILED = r"(?m)^error: failed to push some refs to\b";
    STALE_INFO = r"(?m)! \[rejected\].*\(stale info\)";
    REF_UPDATED = r"(?m)! \[rejected\].*\(remote ref updated since checkout\)";
    PERMISSION = r"Permission.*denied";
    NO_UPSTREAM = r"^fatal: The current branch .* has no upstream branch";

    NO_LOCAL_CHANGES = r"No local changes to save";
    NO_STASH = r"No stash found";
    STASH_OVERWRITTEN = r"error: Your local changes to the following files would be overwritten";
    STASH_CONFLICT = r"(?m)^CONFLICT";
    MERGE_CONFLICT = r"(?m)^CONFLICT ";
    CHERRY_PICK_EMPTY = r"The previous cherry-pick is now empty, possibly due to conflict resolution\.";
}

fn generic(stderr: &str) -> Option<GitErrorCode> {
    use GitErrorCode::*;
    first(
        &[
            (&LOCKED, RepositoryIsLocked),
            (&AUTH, AuthenticationFailed),
            (&NOT_A_REPO, NotAGitRepository),
            (&BAD_CONFIG, BadConfigFile),
            (&PIPE, CantCreatePipe),
            (&REPO_NOT_FOUND, RepositoryNotFound),
            (&UNABLE_TO_ACCESS, CantAccessRemote),
            (&NOT_MERGED, BranchNotFullyMerged),
            (&NO_REMOTE_REF, NoRemoteReference),
            (&BRANCH_EXISTS, BranchAlreadyExists),
            (&INVALID_BRANCH, InvalidBranchName),
            (&COMMIT_OR_STASH, DirtyWorkTree),
            (&DUBIOUS, NotASafeGitRepository),
            (&WT_CHANGES, WorktreeContainsChanges),
            (&WT_EXISTS, WorktreeAlreadyExists),
            (&WT_BRANCH_USED, WorktreeBranchAlreadyUsed),
        ],
        stderr,
    )
}

/// The code of a failed `op`: the operation's own patterns first, then the generic table
/// over stderr. Pull and stash conflicts are read from stdout, where git prints `CONFLICT`.
pub fn classify(op: Operation, stdout: &str, stderr: &str) -> Option<GitErrorCode> {
    use GitErrorCode::*;
    let specific = match op {
        Operation::Fetch => first(
            &[
                (&NO_REMOTE_SPECIFIED, NoRemoteRepositorySpecified),
                (&COULD_NOT_READ, RemoteConnectionError),
                (&NON_FF, BranchFastForwardRejected),
            ],
            stderr,
        ),
        Operation::Pull => first(&[(&PULL_CONFLICT, Conflict)], stdout).or_else(|| {
            first(
                &[
                    (&WHO_ARE_YOU, NoUserNameConfigured),
                    (&COULD_NOT_READ, RemoteConnectionError),
                    (&PULL_DIRTY, DirtyWorkTree),
                    (&CANT_LOCK, CantLockRef),
                    (&MULTI_REBASE, CantRebaseMultipleBranches),
                    (&TAG_CLOBBER, TagConflict),
                ],
                stderr,
            )
        }),
        Operation::Push { force } => {
            if PUSH_FAILED.is_match(stderr) {
                Some(match force {
                    ForceMode::Lease { if_includes: false } if STALE_INFO.is_match(stderr) => {
                        ForcePushWithLeaseRejected
                    }
                    ForceMode::Lease { if_includes: true } if REF_UPDATED.is_match(stderr) => {
                        ForcePushWithLeaseIfIncludesRejected
                    }
                    _ => PushRejected,
                })
            } else {
                first(
                    &[
                        (&PERMISSION, PermissionDenied),
                        (&COULD_NOT_READ, RemoteConnectionError),
                        (&NO_UPSTREAM, NoUpstreamBranch),
                    ],
                    stderr,
                )
            }
        }
        Operation::Stash => first(&[(&NO_LOCAL_CHANGES, NoLocalChanges)], stderr)
            .or_else(|| {
                first(
                    &[
                        (&NO_STASH, NoStashFound),
                        (&STASH_OVERWRITTEN, LocalChangesOverwritten),
                    ],
                    stderr,
                )
            })
            .or_else(|| first(&[(&STASH_CONFLICT, StashConflict)], stdout)),
        // `merge`: a `CONFLICT` line on stdout.
        Operation::Merge => first(&[(&MERGE_CONFLICT, Conflict)], stdout),
        // `rebase`: a conflict on stdout, or a rebase onto several branches.
        Operation::Rebase => first(&[(&PULL_CONFLICT, Conflict)], stdout)
            .or_else(|| first(&[(&MULTI_REBASE, CantRebaseMultipleBranches)], stderr)),
        // `cherryPick`: an empty pick, and every other failure is a conflict (the extension's
        // catch block gives it no other code).
        Operation::CherryPick => Some(if CHERRY_PICK_EMPTY.is_match(stderr) {
            CherryPickEmpty
        } else {
            CherryPickConflict
        }),
        // `handleCommitError`: no `user.name` / `user.email` (with `user.useConfigOnly`,
        // git's "Please tell me who you are").
        Operation::Commit => first(&[(&WHO_ARE_YOU, NoUserNameConfigured)], stderr),
        Operation::Other => None,
    };
    specific.or_else(|| generic(stderr))
}

/// The operation a git command line is: its subcommand, and for a push the force option.
pub(crate) fn operation(args: &[String]) -> Operation {
    match subcommand(args).as_str() {
        "fetch" => Operation::Fetch,
        "pull" => Operation::Pull,
        "stash" => Operation::Stash,
        "merge" => Operation::Merge,
        "rebase" => Operation::Rebase,
        "cherry-pick" => Operation::CherryPick,
        "commit" => Operation::Commit,
        "push" => {
            let has = |flag: &str| args.iter().any(|a| a == flag);
            let force = if args.iter().any(|a| a.starts_with("--force-with-lease")) {
                ForceMode::Lease {
                    if_includes: has("--force-if-includes"),
                }
            } else if has("--force") {
                ForceMode::Force
            } else {
                ForceMode::None
            };
            Operation::Push { force }
        }
        _ => Operation::Other,
    }
}

impl ScmError {
    /// The code of a failed git command, as the extension's catch blocks assign them. The
    /// operation is read from the arguments; a caller that knows better (git before 2.30
    /// leaves `--force-if-includes` out of a lease push) says so with [`code_for`](Self::code_for).
    pub fn code(&self) -> Option<GitErrorCode> {
        match self {
            ScmError::Git { args, .. } => self.code_for(operation(args)),
            _ => None,
        }
    }

    /// The code of a failed git command run as `op`.
    pub fn code_for(&self, op: Operation) -> Option<GitErrorCode> {
        match self {
            ScmError::Git { stdout, stderr, .. } => classify(op, stdout, stderr),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GitErrorCode::*;
    use Operation::Other;

    fn generic_code(stderr: &str) -> Option<GitErrorCode> {
        classify(Other, "", stderr)
    }

    #[test]
    fn every_generic_pattern_maps_to_its_code() {
        let rows = [
            (
                "fatal: Unable to create '/r/.git/index.lock': File exists.\n\nAnother git process seems to be running in this repository, e.g.",
                RepositoryIsLocked,
            ),
            (
                "fatal: Authentication failed for 'https://example.com/a.git/'",
                AuthenticationFailed,
            ),
            (
                "fatal: not a git repository (or any of the parent directories): .git",
                NotAGitRepository,
            ),
            (
                "fatal: bad config file line 3 in /r/.git/config",
                BadConfigFile,
            ),
            (
                "fatal: cannot create standard input pipe for command substitution",
                CantCreatePipe,
            ),
            (
                "remote: Repository not found.\nfatal: repository 'https://x/y.git/' not found",
                RepositoryNotFound,
            ),
            (
                "fatal: unable to access 'https://x/y.git/': Could not resolve host: x",
                CantAccessRemote,
            ),
            (
                "error: The branch 'feature' is not fully merged.",
                BranchNotFullyMerged,
            ),
            ("fatal: Couldn't find remote ref nope", NoRemoteReference),
            (
                "fatal: A branch named 'main' already exists.",
                BranchAlreadyExists,
            ),
            (
                "fatal: 'a..b' is not a valid branch name",
                InvalidBranchName,
            ),
            (
                "error: Please commit your changes or stash them before you switch branches.",
                DirtyWorkTree,
            ),
            (
                "error: Please, commit your changes or stash them before you switch branches.",
                DirtyWorkTree,
            ),
            (
                "fatal: detected dubious ownership in repository at '/r'",
                NotASafeGitRepository,
            ),
            (
                "fatal: '/r/wt' contains modified or untracked files, use --force to delete it",
                WorktreeContainsChanges,
            ),
            ("fatal: '/r/wt' already exists", WorktreeAlreadyExists),
            (
                "fatal: 'main' is already used by worktree at '/r'",
                WorktreeBranchAlreadyUsed,
            ),
        ];
        for (stderr, code) in rows {
            assert_eq!(generic_code(stderr), Some(code), "{stderr}");
        }
        assert_eq!(generic_code("fatal: something else"), None);
        assert_eq!(generic_code(""), None);
    }

    #[test]
    fn the_first_generic_pattern_wins() {
        let stderr = "fatal: unable to access 'https://x/': The requested URL returned error: 403\nfatal: Authentication failed for 'https://x/'";
        assert_eq!(generic_code(stderr), Some(AuthenticationFailed));
    }

    #[test]
    fn fetch_patterns_override_the_generic_ones() {
        let f = |stderr| classify(Operation::Fetch, "", stderr);
        assert_eq!(
            f(
                "fatal: No remote repository specified.  Please, specify either a URL or a\nremote name from which new revisions should be fetched."
            ),
            Some(NoRemoteRepositorySpecified)
        );
        assert_eq!(
            f(
                "fatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights"
            ),
            Some(RemoteConnectionError)
        );
        assert_eq!(
            f("From /r\n ! [rejected]        main       -> main  (non-fast-forward)"),
            Some(BranchFastForwardRejected)
        );
        // The more specific code beats the generic one on the same text.
        assert_eq!(
            f("fatal: unable to access 'x'\nfatal: Could not read from remote repository."),
            Some(RemoteConnectionError)
        );
        // No operation pattern: the generic table.
        assert_eq!(
            f("fatal: Authentication failed"),
            Some(AuthenticationFailed)
        );
    }

    /// FW-2: a commit run with `-c user.useConfigOnly=true` is still a commit, and git's
    /// refusal to guess an identity is `NoUserNameConfigured` (`handleCommitError`).
    #[test]
    fn a_commit_without_an_identity_is_no_user_name_configured() {
        let args: Vec<String> = ["-c", "user.useConfigOnly=true", "commit", "--quiet"]
            .map(String::from)
            .to_vec();
        let err = ScmError::Git {
            args,
            code: Some(128),
            stdout: String::new(),
            stderr: "\n*** Please tell me who you are.\n\nRun\n\n  git config --global user.email \"you@example.com\"\n".into(),
        };
        assert_eq!(err.code(), Some(NoUserNameConfigured));
    }

    #[test]
    fn pull_conflict_is_read_from_stdout_not_stderr() {
        let conflict = "Auto-merging a.txt\nCONFLICT (content): Merge conflict in a.txt\nAutomatic merge failed; fix conflicts and then commit the result.";
        assert_eq!(classify(Operation::Pull, conflict, ""), Some(Conflict));
        assert_eq!(classify(Operation::Pull, "", conflict), None);
        let f = |stderr| classify(Operation::Pull, "", stderr);
        assert_eq!(
            f("*** Please tell me who you are.\n\nRun\n  git config --global user.email"),
            Some(NoUserNameConfigured)
        );
        assert_eq!(
            f("fatal: Could not read from remote repository."),
            Some(RemoteConnectionError)
        );
        for dirty in [
            "error: Pulling is not possible because you have unmerged files.",
            "error: Cannot pull with rebase: You have unstaged changes.",
            "error: Your local changes to the following files would be overwritten by merge:\n\ta.txt",
            "fatal: Please, commit your changes before you can merge.",
        ] {
            assert_eq!(f(dirty), Some(DirtyWorkTree), "{dirty}");
        }
        assert_eq!(
            f("error: cannot lock ref 'refs/remotes/origin/main'"),
            Some(CantLockRef)
        );
        assert_eq!(f("error: unable to update local ref"), Some(CantLockRef));
        assert_eq!(
            f("fatal: Cannot rebase onto multiple branches."),
            Some(CantRebaseMultipleBranches)
        );
        assert_eq!(
            f(" ! [rejected]        v1 -> v1  (would clobber existing tag)"),
            Some(TagConflict)
        );
    }

    #[test]
    fn push_rejected_variants_follow_the_force_mode() {
        let rejected = |force: ForceMode, reason: &str| {
            classify(
                Operation::Push { force },
                "",
                &format!(
                    "To /r\n ! [rejected]        main -> main ({reason})\nerror: failed to push some refs to '/r'"
                ),
            )
        };
        assert_eq!(rejected(ForceMode::None, "stale info"), Some(PushRejected));
        assert_eq!(rejected(ForceMode::None, "fetch first"), Some(PushRejected));
        assert_eq!(rejected(ForceMode::Force, "stale info"), Some(PushRejected));
        assert_eq!(
            rejected(ForceMode::Lease { if_includes: false }, "stale info"),
            Some(ForcePushWithLeaseRejected)
        );
        assert_eq!(
            rejected(ForceMode::Lease { if_includes: false }, "fetch first"),
            Some(PushRejected)
        );
        assert_eq!(
            rejected(
                ForceMode::Lease { if_includes: true },
                "remote ref updated since checkout"
            ),
            Some(ForcePushWithLeaseIfIncludesRejected)
        );
        assert_eq!(
            rejected(ForceMode::Lease { if_includes: true }, "stale info"),
            Some(PushRejected)
        );
        let p = |stderr| {
            classify(
                Operation::Push {
                    force: ForceMode::None,
                },
                "",
                stderr,
            )
        };
        assert_eq!(
            p("git@x: Permission denied (publickey)."),
            Some(PermissionDenied)
        );
        assert_eq!(
            p("fatal: Could not read from remote repository."),
            Some(RemoteConnectionError)
        );
        assert_eq!(
            p(
                "fatal: The current branch topic has no upstream branch.\nTo push the current branch..."
            ),
            Some(NoUpstreamBranch)
        );
        assert_eq!(
            p("fatal: Authentication failed"),
            Some(AuthenticationFailed)
        );
    }

    #[test]
    fn stash_patterns() {
        let s = |stdout, stderr| classify(Operation::Stash, stdout, stderr);
        assert_eq!(s("", "No local changes to save"), Some(NoLocalChanges));
        assert_eq!(s("", "error: No stash entries found."), None);
        assert_eq!(s("", "No stash found."), Some(NoStashFound));
        assert_eq!(
            s(
                "",
                "error: Your local changes to the following files would be overwritten by merge:"
            ),
            Some(LocalChangesOverwritten)
        );
        assert_eq!(
            s("CONFLICT (content): Merge conflict in a", ""),
            Some(StashConflict)
        );
        assert_eq!(s("", "CONFLICT (content): Merge conflict in a"), None);
    }

    #[test]
    fn a_scm_error_reads_its_operation_from_its_arguments() {
        let err = |args: &[&str], stdout: &str, stderr: &str| ScmError::Git {
            args: args.iter().map(|a| a.to_string()).collect(),
            code: Some(1),
            stdout: stdout.into(),
            stderr: stderr.into(),
        };
        let stale = "! [rejected] m -> m (stale info)\nerror: failed to push some refs to 'x'";
        assert_eq!(
            err(&["push", "--force-with-lease"], "", stale).code(),
            Some(ForcePushWithLeaseRejected)
        );
        assert_eq!(
            err(
                &["push", "--force-with-lease", "--force-if-includes"],
                "",
                stale
            )
            .code(),
            Some(PushRejected)
        );
        assert_eq!(err(&["push"], "", stale).code(), Some(PushRejected));
        // `pushRefWithLease` passes the lease with a value.
        assert_eq!(
            err(&["push", "--force-with-lease=refs/heads/m:abc"], "", stale).code(),
            Some(ForcePushWithLeaseRejected)
        );
        // The caller's own view of the operation wins.
        assert_eq!(
            err(&["push", "--force-with-lease"], "", stale).code_for(Operation::Push {
                force: ForceMode::None
            }),
            Some(PushRejected)
        );
        assert_eq!(
            err(
                &["-c", "x=y", "pull", "-r"],
                "CONFLICT (content): Merge conflict in a",
                ""
            )
            .code(),
            Some(Conflict)
        );
        assert_eq!(
            err(&["checkout", "x"], "", "fatal: Authentication failed").code(),
            Some(AuthenticationFailed)
        );
        assert_eq!(ScmError::GitMissing.code(), None);
    }
}
