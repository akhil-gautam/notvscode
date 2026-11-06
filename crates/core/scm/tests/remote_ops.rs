//! Fetch, pull, push, sync and publish against local bare repositories: `A` is the repository
//! under test, `B` a second clone that moves the remote.
mod support;

use nv_process::CancelToken;
use nv_scm::{
    FetchOptions, ForceMode, GitErrorCode, Progress, PullOptions, PushOptions, Repository,
    ScmError, SyncOptions, SyncOutcome, git_version,
};
use support::{TestRepo, git, origin_and_repo};

fn open(repo: &TestRepo) -> Repository {
    Repository::discover(&repo.root).unwrap().unwrap()
}

/// A progress sink that keeps every line.
fn run<T>(f: impl FnOnce(&mut Progress) -> T) -> (T, Vec<String>) {
    let mut lines = Vec::new();
    let mut on_line = |l: &str| lines.push(l.to_string());
    let out = f(&mut Progress {
        cancel: CancelToken::new(),
        on_line: &mut on_line,
    });
    (out, lines)
}

fn origin() -> String {
    "origin".to_string()
}

fn main_branch() -> String {
    "main".to_string()
}

/// A clone that has pushed one commit to `main`.
fn other_pushes(bare: &std::path::Path, file: &str, text: &str) -> TestRepo {
    let b = TestRepo::clone_of(bare);
    b.write(file, text);
    b.commit_all(&format!("b: {file}"));
    b.git(&["push", "-q", "origin", "main"]);
    b
}

#[test]
fn fetch_brings_in_the_remote_branch_and_reports_progress_lines() {
    let (bare, a) = origin_and_repo();
    let b = TestRepo::clone_of(bare.path());
    b.git(&["checkout", "-q", "-b", "feature"]);
    b.write("f.txt", "f\n");
    b.commit_all("feature");
    b.git(&["push", "-q", "origin", "feature"]);

    let o = FetchOptions {
        remote: Some(origin()),
        ..FetchOptions::default()
    };
    let (result, lines) = run(|p| open(&a).fetch(&o, p));
    result.unwrap();
    a.git(&["rev-parse", "--verify", "origin/feature"]);
    // Git prints no percentages without a terminal (VS Code does not ask for `--progress`
    // either), but what it does print arrives line by line.
    assert!(lines.iter().any(|l| l.starts_with("From ")), "{lines:?}");
    assert!(
        lines.iter().any(|l| l.contains("origin/feature")),
        "{lines:?}"
    );
}

#[test]
fn fetch_all_prune_drops_a_deleted_remote_branch() {
    let (bare, a) = origin_and_repo();
    let b = TestRepo::clone_of(bare.path());
    b.git(&["push", "-q", "origin", "main:gone"]);
    let all = FetchOptions {
        all: true,
        ..FetchOptions::default()
    };
    run(|p| open(&a).fetch(&all, p)).0.unwrap();
    a.git(&["rev-parse", "--verify", "origin/gone"]);
    b.git(&["push", "-q", "origin", "--delete", "gone"]);
    run(|p| open(&a).fetch(&all, p)).0.unwrap();
    a.git(&["rev-parse", "--verify", "origin/gone"]);
    let pruning = FetchOptions { prune: true, ..all };
    run(|p| open(&a).fetch(&pruning, p)).0.unwrap();
    assert!(!a.git(&["branch", "-r"]).contains("origin/gone"), "pruned");
}

fn pull_main(rebase: bool) -> PullOptions {
    PullOptions {
        rebase,
        remote: Some(origin()),
        branch: Some(main_branch()),
        ..PullOptions::default()
    }
}

#[test]
fn pull_fast_forwards_and_says_so() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    let (result, _) = run(|p| open(&a).pull(&pull_main(false), p));
    assert!(result.unwrap(), "something came in");
    assert!(a.root.join("b.txt").exists());
}

#[test]
fn pull_when_up_to_date_is_ok_false() {
    let (_bare, a) = origin_and_repo();
    let (result, _) = run(|p| open(&a).pull(&pull_main(false), p));
    assert!(!result.unwrap());
}

#[test]
fn pull_with_a_conflict_is_the_conflict_code() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "a.txt", "theirs\n");
    a.write("a.txt", "mine\n");
    a.commit_all("mine");
    let (result, _) = run(|p| open(&a).pull(&pull_main(false), p));
    let err = result.unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::Conflict), "{err:?}");
    let text = std::fs::read_to_string(a.root.join("a.txt")).unwrap();
    assert!(text.contains("<<<<<<<"), "{text}");
}

#[test]
fn pull_rebase_replays_local_commits() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("l.txt", "local\n");
    a.commit_all("local");
    let (result, _) = run(|p| open(&a).pull(&pull_main(true), p));
    assert!(result.unwrap());
    assert_eq!(
        a.git(&["rev-list", "--merges", "--count", "HEAD"]).trim(),
        "0"
    );
    assert_eq!(a.git(&["log", "-1", "--format=%s"]).trim(), "local");
    assert!(a.root.join("b.txt").exists());
}

#[test]
fn a_dirty_tree_blocks_a_rebase_pull_with_vs_codes_rewritten_message_unless_auto_stashed() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("a.txt", "dirty\n");
    let (result, _) = run(|p| open(&a).pull(&pull_main(true), p));
    let err = result.unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::DirtyWorkTree), "{err:?}");
    let ScmError::Git { stderr, .. } = &err else {
        panic!("{err:?}")
    };
    assert!(
        stderr.contains("Cannot pull with rebase, you have unstaged changes"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("Cannot pull with rebase: You have"),
        "{stderr}"
    );
    assert_eq!(
        err.to_string(),
        "Git: Cannot pull with rebase, you have unstaged changes."
    );
}

#[test]
fn autostash_stashes_dirty_changes_through_a_pull_on_modern_git() {
    if git_version() < Some((2, 27, 0)) {
        return;
    }
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("a.txt", "dirty\n");
    let o = PullOptions {
        auto_stash: true,
        ..pull_main(true)
    };
    let (result, _) = run(|p| open(&a).pull(&o, p));
    assert!(result.unwrap());
    assert!(a.root.join("b.txt").exists());
    assert_eq!(
        std::fs::read_to_string(a.root.join("a.txt")).unwrap(),
        "dirty\n"
    );
}

/// Before git 2.27 there is no `--autostash`: the changes are stashed around the pull and
/// popped with their staged state (`maybeAutoStash`).
#[test]
fn an_old_git_gets_a_stash_around_the_pull() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("a.txt", "dirty\n");
    a.git(&["add", "a.txt"]);
    a.write("untracked.txt", "u\n");
    let o = PullOptions {
        auto_stash: true,
        ..pull_main(true)
    };
    let (result, _) = run(|p| open(&a).pull_for_git((2, 26, 0), &o, p));
    assert!(result.unwrap());
    assert!(a.root.join("b.txt").exists());
    // The change is back, still staged; nothing is left in the stash.
    assert_eq!(a.git(&["diff", "--cached", "--name-only"]).trim(), "a.txt");
    assert_eq!(a.git(&["stash", "list"]).trim(), "");
    assert!(a.root.join("untracked.txt").exists());
    // Only untracked files: nothing to stash.
    let (bare2, c) = origin_and_repo();
    other_pushes(bare2.path(), "b.txt", "b\n");
    c.write("untracked.txt", "u\n");
    let (result, lines) = run(|p| open(&c).pull_for_git((2, 26, 0), &o, p));
    assert!(result.unwrap(), "{lines:?}");
    assert_eq!(c.git(&["stash", "list"]).trim(), "");
}

#[test]
fn push_sets_the_upstream_with_u() {
    let (_bare, a) = origin_and_repo();
    a.git(&["checkout", "-q", "-b", "topic"]);
    a.write("t.txt", "t\n");
    a.commit_all("topic");
    assert_eq!(open(&a).branch_info().unwrap().upstream, None);
    let o = PushOptions {
        remote: Some(origin()),
        refspec: Some("topic".into()),
        set_upstream: true,
        ..PushOptions::default()
    };
    run(|p| open(&a).push(&o, p)).0.unwrap();
    let up = open(&a).branch_info().unwrap().upstream.unwrap();
    assert_eq!((up.remote.as_str(), up.name.as_str()), ("origin", "topic"));
}

#[test]
fn push_without_upstream_is_no_upstream_branch() {
    let (_bare, a) = origin_and_repo();
    a.git(&["checkout", "-q", "-b", "topic"]);
    a.write("t.txt", "t\n");
    a.commit_all("topic");
    let err = run(|p| open(&a).push(&PushOptions::default(), p))
        .0
        .unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::NoUpstreamBranch), "{err:?}");
}

#[test]
fn a_rejected_push_is_push_rejected_and_a_lease_push_replaces_it() {
    let (bare, a) = origin_and_repo();
    let b = other_pushes(bare.path(), "b.txt", "b\n");
    a.write("l.txt", "l\n");
    a.commit_all("local");
    let plain = PushOptions {
        remote: Some(origin()),
        refspec: Some("main".into()),
        ..PushOptions::default()
    };
    let err = run(|p| open(&a).push(&plain, p)).0.unwrap_err();
    assert_eq!(err.code(), Some(GitErrorCode::PushRejected), "{err:?}");

    // A fetch, then the remote moves again: the lease's expected value is stale.
    a.git(&["fetch", "-q", "origin"]);
    b.write("b2.txt", "b2\n");
    b.commit_all("b2");
    b.git(&["push", "-q", "origin", "main"]);
    let lease = PushOptions {
        force: ForceMode::Lease { if_includes: false },
        ..plain.clone()
    };
    let err = run(|p| open(&a).push(&lease, p)).0.unwrap_err();
    assert_eq!(
        err.code(),
        Some(GitErrorCode::ForcePushWithLeaseRejected),
        "{err:?}"
    );

    a.git(&["fetch", "-q", "origin"]);
    run(|p| open(&a).push(&lease, p)).0.unwrap();
    assert_eq!(
        git(bare.path(), &["rev-parse", "main"]),
        a.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn sync_pulls_then_pushes() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("l.txt", "l\n");
    a.commit_all("local");
    let (outcome, _) = run(|p| open(&a).sync(&SyncOptions::default(), p));
    assert_eq!(
        outcome.unwrap(),
        SyncOutcome {
            pulled: true,
            pushed: true
        }
    );
    assert_eq!(
        git(bare.path(), &["rev-parse", "main"]),
        a.git(&["rev-parse", "HEAD"])
    );
    assert!(a.root.join("b.txt").exists());
}

/// C2 N-3: the pull phase's end is reported before the push starts.
#[test]
fn sync_reports_the_end_of_the_pull_before_the_push() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("l.txt", "l\n");
    a.commit_all("local");
    let before = git(bare.path(), &["rev-parse", "main"]);
    let mut seen = None;
    let (outcome, _) = run(|p| {
        open(&a).sync_with(&SyncOptions::default(), p, || {
            seen = Some((
                a.root.join("b.txt").exists(),
                git(bare.path(), &["rev-parse", "main"]),
            ))
        })
    });
    assert!(outcome.unwrap().pushed);
    assert_eq!(seen, Some((true, before)), "pulled, not yet pushed");
}

#[test]
fn sync_with_nothing_ahead_does_not_push() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    let (outcome, _) = run(|p| open(&a).sync(&SyncOptions::default(), p));
    assert_eq!(
        outcome.unwrap(),
        SyncOutcome {
            pulled: true,
            pushed: false
        }
    );
    assert!(a.root.join("b.txt").exists(), "the pull happened");
}

#[test]
fn sync_to_a_read_only_remote_only_pulls() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("l.txt", "l\n");
    a.commit_all("local");
    a.git(&["config", "remote.origin.pushurl", "no_push"]);
    let before = git(bare.path(), &["rev-parse", "main"]);
    let (outcome, _) = run(|p| open(&a).sync(&SyncOptions::default(), p));
    assert_eq!(
        outcome.unwrap(),
        SyncOutcome {
            pulled: true,
            pushed: false
        }
    );
    assert_eq!(git(bare.path(), &["rev-parse", "main"]), before);
    assert!(a.root.join("b.txt").exists(), "the pull happened");
}

#[test]
fn sync_with_rebase_when_sync_rebases() {
    let (bare, a) = origin_and_repo();
    other_pushes(bare.path(), "b.txt", "b\n");
    a.write("l.txt", "l\n");
    a.commit_all("local");
    let o = SyncOptions {
        rebase: true,
        ..SyncOptions::default()
    };
    run(|p| open(&a).sync(&o, p)).0.unwrap();
    assert_eq!(
        a.git(&["rev-list", "--merges", "--count", "HEAD"]).trim(),
        "0"
    );
    assert_eq!(
        git(bare.path(), &["rev-parse", "main"]),
        a.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn a_declined_pull_still_pushes_what_it_can() {
    let (bare, a) = origin_and_repo();
    a.write("l.txt", "l\n");
    a.commit_all("local");
    let o = SyncOptions {
        skip_pull: true,
        ..SyncOptions::default()
    };
    let (outcome, _) = run(|p| open(&a).sync(&o, p));
    assert_eq!(
        outcome.unwrap(),
        SyncOutcome {
            pulled: false,
            pushed: true
        }
    );
    assert_eq!(
        git(bare.path(), &["rev-parse", "main"]),
        a.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn publish_pushes_with_u_and_the_branch_has_an_upstream_after() {
    let (bare, a) = origin_and_repo();
    a.git(&["checkout", "-q", "-b", "pub"]);
    a.write("p.txt", "p\n");
    a.commit_all("pub");
    let o = PushOptions {
        remote: Some(origin()),
        refspec: Some("pub".into()),
        set_upstream: true,
        ..PushOptions::default()
    };
    run(|p| open(&a).push(&o, p)).0.unwrap();
    assert!(open(&a).branch_info().unwrap().upstream.is_some());
    assert!(git(bare.path(), &["branch"]).contains("pub"));
}

/// Fixed dates, so the rebased commit is the newest and `git log` lists it first.
fn commit_at(repo: &TestRepo, message: &str, date: &str, amend: bool) {
    repo.git(&["add", "-A"]);
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(&repo.root)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .args(["commit", "-q", "-m", message]);
    if amend {
        cmd.arg("--amend");
    }
    assert!(cmd.output().unwrap().status.success());
}

#[test]
fn maybe_rebased_sees_a_rebased_branch() {
    let (_bare, a) = origin_and_repo();
    // Fresh: pushed and not touched since.
    assert!(!open(&a).maybe_rebased().unwrap());
    a.write("x.txt", "x\n");
    commit_at(&a, "x", "2026-01-01T00:00:00Z", false);
    a.git(&["push", "-q", "origin", "main"]);
    assert!(!open(&a).maybe_rebased().unwrap());
    // Rewriting the pushed commit leaves a patch-equal twin upstream.
    commit_at(&a, "x again", "2026-01-02T00:00:00Z", true);
    assert!(open(&a).maybe_rebased().unwrap());
    // No upstream, no answer but "no".
    a.git(&["checkout", "-q", "-b", "local-only"]);
    assert!(!open(&a).maybe_rebased().unwrap());
}

#[test]
fn fetch_tags_brings_in_tags_and_force_replaces_a_local_one() {
    let (bare, a) = origin_and_repo();
    let b = TestRepo::clone_of(bare.path());
    b.git(&["tag", "v1"]);
    b.git(&["push", "-q", "origin", "v1"]);
    let tags = vec!["v1".to_string()];
    run(|p| open(&a).fetch_tags("origin", &tags, false, p))
        .0
        .unwrap();
    a.git(&["rev-parse", "--verify", "refs/tags/v1"]);
    // The remote tag moves; a plain fetch refuses to clobber, a forced one replaces it.
    b.write("c.txt", "c\n");
    b.commit_all("c");
    b.git(&["tag", "-f", "v1"]);
    b.git(&["push", "-q", "-f", "origin", "v1"]);
    let err = run(|p| open(&a).fetch_tags("origin", &tags, false, p))
        .0
        .unwrap_err();
    assert!(matches!(err, ScmError::Git { .. }), "{err:?}");
    run(|p| open(&a).fetch_tags("origin", &tags, true, p))
        .0
        .unwrap();
    assert_eq!(
        a.git(&["rev-parse", "refs/tags/v1"]),
        b.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn a_slow_remote_hits_the_deadline_and_says_timeout() {
    let (_bare, a) = origin_and_repo();
    a.git(&["config", "remote.origin.uploadpack", "sleep 30 #"]);
    let started = std::time::Instant::now();
    let (result, _) = run(|p| {
        open(&a).run_remote_with_timeout(
            &["fetch".to_string(), "origin".to_string()],
            p,
            std::time::Duration::from_millis(300),
        )
    });
    assert!(
        matches!(result, Err(ScmError::Timeout { .. })),
        "{result:?}"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(8));
}
