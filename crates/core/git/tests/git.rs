mod support;

use nv_git::{ChangeKind, FileChange, Repo};
use std::{fs, path::Path, process::Command};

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

/// A repository with one commit: `main.rs`, `lib.rs`, and an ignored `target/`.
fn repo() -> (tempfile::TempDir, Repo) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("demo");
    fs::create_dir(&root).expect("mkdir");
    git(&root, &["init", "-q"]);
    fs::write(root.join("main.rs"), "fn main() {}\n").expect("write");
    fs::write(root.join("lib.rs"), "pub fn f() {}\n").expect("write");
    fs::write(root.join(".gitignore"), "target/\n").expect("write");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    let repo = Repo::discover(&root.join(".")).expect("repo");
    (dir, repo)
}

/// `path`'s text in `tree`, for tests on UTF-8 files.
fn text(repo: &Repo, tree: &str, path: &Path) -> Option<String> {
    let bytes = repo.read(tree, path).expect("read")?;
    Some(String::from_utf8(bytes).expect("utf-8"))
}

#[test]
fn discover_finds_the_root_from_a_subdirectory() {
    support::isolate();
    let (_d, repo) = repo();
    let sub = repo.root().join("src");
    fs::create_dir(&sub).expect("mkdir");
    let found = Repo::discover(&sub).expect("repo");
    assert_eq!(
        found.root().canonicalize().expect("canon"),
        repo.root().canonicalize().expect("canon")
    );
    let plain = tempfile::tempdir().expect("tempdir");
    assert!(Repo::discover(plain.path()).is_none());
    assert_eq!(repo.head().map(|h| h.len()), Some(40));
}

#[test]
fn checkpoints_see_edits_new_and_deleted_files() {
    support::isolate();
    let (_d, repo) = repo();
    let root = repo.root().to_path_buf();
    let before = repo.checkpoint().expect("checkpoint");
    fs::write(root.join("main.rs"), "fn main() { run() }\n").expect("write");
    fs::write(root.join("new file.rs"), "// new\n").expect("write");
    fs::remove_file(root.join("lib.rs")).expect("rm");
    fs::create_dir(root.join("target")).expect("mkdir");
    fs::write(root.join("target/out.o"), "junk").expect("write");
    let after = repo.checkpoint().expect("checkpoint");
    assert_ne!(before, after);
    assert_eq!(
        repo.changes(&before.0, &after.0).expect("changes"),
        [
            FileChange {
                path: "lib.rs".into(),
                kind: ChangeKind::Deleted
            },
            FileChange {
                path: "main.rs".into(),
                kind: ChangeKind::Modified
            },
            FileChange {
                path: "new file.rs".into(),
                kind: ChangeKind::Added
            },
        ]
    );
    assert_eq!(
        text(&repo, &before.0, Path::new("main.rs")).as_deref(),
        Some("fn main() {}\n")
    );
    assert_eq!(
        text(&repo, &after.0, Path::new("new file.rs")).as_deref(),
        Some("// new\n")
    );
    assert_eq!(text(&repo, &after.0, Path::new("lib.rs")), None);
    assert_eq!(
        repo.checkpoint().expect("again"),
        after,
        "same tree, same id"
    );
}

#[test]
fn checkpoints_leave_the_users_index_alone() {
    support::isolate();
    let (_d, repo) = repo();
    let root = repo.root().to_path_buf();
    fs::write(root.join("main.rs"), "staged\n").expect("write");
    git(&root, &["add", "main.rs"]);
    fs::write(root.join("main.rs"), "unstaged\n").expect("write");
    fs::write(root.join("untracked.rs"), "u\n").expect("write");
    let status = git(&root, &["status", "--porcelain"]);
    let cp = repo.checkpoint().expect("checkpoint");
    assert_eq!(git(&root, &["status", "--porcelain"]), status);
    assert_eq!(
        text(&repo, &cp.0, Path::new("main.rs")).as_deref(),
        Some("unstaged\n")
    );
    assert_eq!(git(&root, &["show", ":main.rs"]), "staged");
}

#[test]
fn checkpoints_work_before_the_first_commit() {
    support::isolate();
    let dir = tempfile::tempdir().expect("tempdir");
    git(dir.path(), &["init", "-q"]);
    fs::write(dir.path().join("a.txt"), "a\n").expect("write");
    let repo = Repo::discover(dir.path()).expect("repo");
    assert_eq!(repo.head(), None);
    let cp = repo.checkpoint().expect("checkpoint");
    assert_eq!(
        text(&repo, &cp.0, Path::new("a.txt")).as_deref(),
        Some("a\n")
    );
}

#[test]
fn session_worktrees_live_beside_the_repo() {
    support::isolate();
    let (_d, repo) = repo();
    let path = repo.worktree_dir("t1");
    assert_eq!(
        path,
        repo.root()
            .parent()
            .expect("parent")
            .join(".notvscode-worktrees/demo/t1")
    );
    let head = repo.head().expect("head");
    repo.add_worktree(&path, "notvscode/t1", &head)
        .expect("add");
    assert_eq!(
        fs::read_to_string(path.join("main.rs")).expect("read"),
        "fn main() {}\n"
    );
    let wt = Repo::discover(&path).expect("worktree repo");
    fs::write(path.join("main.rs"), "changed\n").expect("write");
    let cp = wt.checkpoint().expect("checkpoint in worktree");
    assert_eq!(wt.changes(&head, &cp.0).expect("changes").len(), 1);
    assert_eq!(
        fs::read_to_string(repo.root().join("main.rs")).expect("read"),
        "fn main() {}\n",
        "the main checkout is untouched"
    );
    assert_eq!(repo.worktrees().expect("list").len(), 2);
    repo.remove_worktree(&path, "notvscode/t1").expect("remove");
    assert!(!path.exists());
    assert_eq!(repo.worktrees().expect("list").len(), 1);
    assert_eq!(git(repo.root(), &["branch", "--list", "notvscode/t1"]), "");
}

#[test]
fn an_unmerged_session_branch_is_kept() {
    support::isolate();
    let (_d, repo) = repo();
    let path = repo.worktree_dir("t2");
    repo.add_worktree(&path, "notvscode/t2", &repo.head().expect("head"))
        .expect("add");
    fs::write(path.join("x.rs"), "x\n").expect("write");
    git(&path, &["add", "-A"]);
    git(&path, &["commit", "-q", "-m", "agent work"]);
    repo.remove_worktree(&path, "notvscode/t2").expect("remove");
    assert_eq!(
        git(repo.root(), &["branch", "--list", "notvscode/t2"]),
        "notvscode/t2"
    );
    assert!(
        repo.add_worktree(&path, "notvscode/t2", "HEAD").is_err(),
        "branch exists"
    );
}

#[test]
fn reads_give_exact_bytes_and_absent_is_not_an_error() {
    support::isolate();
    let (_d, repo) = repo();
    fs::write(repo.root().join("latin1.txt"), b"caf\xe9\n").expect("write");
    let cp = repo.checkpoint().expect("checkpoint");
    assert_eq!(
        repo.read(&cp.0, Path::new("latin1.txt")).expect("read"),
        Some(b"caf\xe9\n".to_vec())
    );
    assert_eq!(repo.read(&cp.0, Path::new("nope.txt")).expect("read"), None);
    assert!(
        repo.read("0000000000000000000000000000000000000000", Path::new("a"))
            .is_err()
    );
}

#[test]
fn a_git_command_that_hangs_is_cut_off() {
    support::isolate();
    let (_d, repo) = repo();
    let root = repo.root().to_path_buf();
    // An fsmonitor hook that never answers: `git add` waits on it.
    git(&root, &["config", "core.fsmonitor", "sleep 120; :"]);
    let repo = repo.with_timeout(std::time::Duration::from_secs(2));
    let started = std::time::Instant::now();
    let err = repo.checkpoint().expect_err("cut off");
    assert!(matches!(err, nv_git::GitError::Timeout { .. }), "{err}");
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
}
