//! A throwaway repository for the tests: `git init` in a temp folder with a local identity
//! and no signing, so the user's global git config cannot change the results.
#![allow(dead_code)] // each test binary uses a different subset

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Once, OnceLock},
};

static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();
static ISOLATE: Once = Once::new();

/// Every git of this test binary (the test's and the library's) runs with a temp HOME, no
/// system config and an empty global config: nothing of the user's reaches a test.
pub fn isolate() {
    ISOLATE.call_once(|| {
        let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let global = home.path().join("gitconfig");
        std::fs::write(&global, "").unwrap();
        // SAFETY: runs once, before any test of this binary starts a git process or thread
        // that reads the environment (every test calls `isolate` first).
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_CONFIG_GLOBAL", &global);
            libc::atexit(remove_home);
        }
    });
}

pub struct TestRepo {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
}

pub fn git(root: &Path, args: &[&str]) -> String {
    isolate();
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

impl TestRepo {
    pub fn new() -> TestRepo {
        isolate();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "Test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.hooksPath", "/dev/null"],
        ] {
            git(&root, args);
        }
        TestRepo { _dir: dir, root }
    }

    /// A clone of `url` with the same identity and a merge as the way to reconcile.
    pub fn clone_of(url: &Path) -> TestRepo {
        isolate();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git(&root, &["clone", "-q", url.to_str().unwrap(), "c"]);
        let root = root.join("c");
        for args in [
            &["config", "user.name", "Other"][..],
            &["config", "user.email", "other@example.com"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.hooksPath", "/dev/null"],
            &["config", "pull.rebase", "false"],
        ] {
            git(&root, args);
        }
        TestRepo { _dir: dir, root }
    }

    pub fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    /// Stage everything and commit it.
    pub fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
}

/// The temp HOME goes with the process (a static is never dropped).
extern "C" fn remove_home() {
    if let Some(home) = HOME.get() {
        let _ = std::fs::remove_dir_all(home.path());
    }
}

/// A bare repository to use as `origin`, and a repository with one commit on `main` pushed to
/// it. Returns (bare, repo).
pub fn origin_and_repo() -> (tempfile::TempDir, TestRepo) {
    isolate();
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    let repo = TestRepo::new();
    repo.git(&["config", "pull.rebase", "false"]);
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    repo.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
    repo.git(&["push", "-q", "-u", "origin", "main"]);
    (bare, repo)
}
