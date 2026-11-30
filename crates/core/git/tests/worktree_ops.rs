//! The git half of the session worktree lifecycle, on real repositories with an isolated git
//! environment (`support::isolate`: temp HOME, no system or global config).
mod support;

use nv_git::{GitError, MergeOutcome, Repo};
use std::{fs, path::Path, process::Command};

/// Test-side git: a local identity and no hooks, so nothing of the user's runs.
fn git(dir: &Path, args: &[&str]) -> String {
    support::isolate();
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repo() -> (tempfile::TempDir, Repo) {
    support::isolate();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("demo");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    let hooks = dir.path().join("no-hooks");
    fs::create_dir(&hooks).unwrap();
    git(
        &root,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    git(&root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    let repo = Repo::discover(&root).unwrap();
    (dir, repo)
}

/// A session branch with one commit changing `a.txt`.
fn branch_with_commit(repo: &Repo, branch: &str, content: &str) {
    let root = repo.root();
    git(root, &["checkout", "-q", "-b", branch]);
    fs::write(root.join("a.txt"), content).unwrap();
    git(root, &["commit", "-q", "-am", "session"]);
    git(root, &["checkout", "-q", "main"]);
}

#[test]
fn tree_is_clean_sees_untracked_and_modified() {
    let (_d, repo) = repo();
    assert!(repo.tree_is_clean().unwrap());
    fs::write(repo.root().join("new.txt"), "x").unwrap();
    assert!(
        !repo.tree_is_clean().unwrap(),
        "an untracked file is a change"
    );
    assert!(
        repo.tracked_tree_is_clean().unwrap(),
        "untracked files do not count here"
    );
    fs::remove_file(repo.root().join("new.txt")).unwrap();
    fs::write(repo.root().join("a.txt"), "two\n").unwrap();
    assert!(!repo.tree_is_clean().unwrap());
    assert!(!repo.tracked_tree_is_clean().unwrap());
}

#[test]
fn commits_ahead_counts_branch_only_commits() {
    let (_d, repo) = repo();
    git(repo.root(), &["branch", "notvscode/x"]);
    assert_eq!(repo.commits_ahead("HEAD", "notvscode/x").unwrap(), 0);
    git(repo.root(), &["checkout", "-q", "notvscode/x"]);
    for n in ["1", "2"] {
        fs::write(repo.root().join("a.txt"), n).unwrap();
        git(repo.root(), &["commit", "-q", "-am", n]);
    }
    git(repo.root(), &["checkout", "-q", "main"]);
    assert_eq!(repo.commits_ahead("HEAD", "notvscode/x").unwrap(), 2);
}

#[test]
fn worktree_branch_reads_the_checked_out_branch() {
    let (d, repo) = repo();
    let wt = d.path().canonicalize().unwrap().join("wt");
    repo.add_worktree(&wt, "notvscode/wt", "HEAD").unwrap();
    assert_eq!(repo.worktree_branch(&wt).as_deref(), Some("notvscode/wt"));
    assert_eq!(repo.worktree_branch(&d.path().join("gone")), None);
}

#[test]
fn commit_all_returns_none_when_clean() {
    let (_d, repo) = repo();
    assert_eq!(repo.commit_all("nothing").unwrap(), None);
}

#[test]
fn commit_all_commits_untracked_files() {
    let (_d, repo) = repo();
    fs::write(repo.root().join("new.txt"), "x\n").unwrap();
    let commit = repo.commit_all("add").unwrap().expect("a commit");
    assert_eq!(repo.head().as_deref(), Some(commit.as_str()));
    let files = git(repo.root(), &["ls-tree", "--name-only", &commit]);
    assert!(files.lines().any(|f| f == "new.txt"), "{files}");
    assert!(repo.tree_is_clean().unwrap());
}

#[test]
fn merge_session_branch_merges_a_clean_branch() {
    let (_d, repo) = repo();
    branch_with_commit(&repo, "notvscode/m", "merged\n");
    let MergeOutcome::Merged { commit } = repo.merge_session_branch("notvscode/m").unwrap() else {
        panic!("not merged");
    };
    assert_eq!(
        git(repo.root(), &["log", "--merges", "-1", "--format=%H"]),
        commit
    );
    assert_eq!(
        fs::read_to_string(repo.root().join("a.txt")).unwrap(),
        "merged\n"
    );
}

#[test]
fn merge_of_an_ancestor_is_up_to_date() {
    let (_d, repo) = repo();
    git(repo.root(), &["branch", "notvscode/old"]);
    assert_eq!(
        repo.merge_session_branch("notvscode/old").unwrap(),
        MergeOutcome::UpToDate
    );
}

#[test]
fn merge_conflict_aborts_and_lists_files() {
    let (_d, repo) = repo();
    branch_with_commit(&repo, "notvscode/c", "theirs\n");
    fs::write(repo.root().join("a.txt"), "ours\n").unwrap();
    git(repo.root(), &["commit", "-q", "-am", "ours"]);
    assert_eq!(
        repo.merge_session_branch("notvscode/c").unwrap(),
        MergeOutcome::Conflicts(vec!["a.txt".into()])
    );
    assert_eq!(git(repo.root(), &["status", "--porcelain"]), "");
    let merge_head = git(repo.root(), &["rev-parse", "--git-path", "MERGE_HEAD"]);
    assert!(
        !repo.root().join(merge_head).exists(),
        "MERGE_HEAD left behind"
    );
}

#[test]
fn delete_session_branch_refuses_unmerged_without_force() {
    let (_d, repo) = repo();
    branch_with_commit(&repo, "notvscode/u", "u\n");
    assert!(matches!(
        repo.delete_session_branch("notvscode/u", false),
        Err(GitError::Failed { .. })
    ));
    assert!(git(repo.root(), &["branch", "--list", "notvscode/u"]).contains("notvscode/u"));
}

#[test]
fn delete_session_branch_force_deletes() {
    let (_d, repo) = repo();
    branch_with_commit(&repo, "notvscode/u", "u\n");
    repo.delete_session_branch("notvscode/u", true).unwrap();
    assert_eq!(git(repo.root(), &["branch", "--list", "notvscode/u"]), "");
}

#[test]
fn remove_session_worktree_keeps_the_branch() {
    let (d, repo) = repo();
    let wt = d.path().canonicalize().unwrap().join("wt");
    repo.add_worktree(&wt, "notvscode/k", "HEAD").unwrap();
    repo.remove_session_worktree(&wt).unwrap();
    assert!(!wt.exists());
    assert!(git(repo.root(), &["branch", "--list", "notvscode/k"]).contains("notvscode/k"));
}
