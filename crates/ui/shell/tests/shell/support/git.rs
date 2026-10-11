//! Real git repositories for the Source Control tests.
use super::Harness;
use gpui::TestAppContext;
use std::{
    path::Path,
    sync::{Once, OnceLock},
};

static ISOLATE: Once = Once::new();
static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();

extern "C" fn remove_home() {
    if let Some(home) = HOME.get() {
        let _ = std::fs::remove_dir_all(home.path());
    }
}

/// Every git of this test binary (the test's and the app's) runs with a temp HOME, no system
/// config and an empty global config: nothing of the user's reaches a test.
pub fn isolate() {
    ISOLATE.call_once(|| {
        let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let global = home.path().join("gitconfig");
        std::fs::write(&global, "").unwrap();
        // SAFETY: runs once, before the test starts a git process or a thread that reads the
        // environment (every helper here calls `isolate` first).
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_CONFIG_GLOBAL", &global);
            libc::atexit(remove_home);
        }
    });
}

/// Runs before `main`, while the process has one thread: `set_var` is not safe once the test
/// threads of this single binary read the environment.
#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static ISOLATE_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn init() {
        isolate();
    }
    init
};

#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static ISOLATE_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn init() {
        isolate();
    }
    init
};

pub fn git(dir: &Path, args: &[&str]) -> String {
    isolate();
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `dir` as a repository on `main` with a local identity and no hooks or signing.
pub fn init_repo(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(dir, &["config", k, v]);
    }
}

pub fn commit_all(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

pub fn open_folder(h: &Harness, cx: &mut TestAppContext, dir: &Path) {
    let dir = dir.to_path_buf();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// A repository with a staged file (`c.txt`), a modified one (`a.txt`), a deleted one
/// (`b.txt`) and an untracked one (`d/e.txt`), open, with the Source Control view shown.
pub fn changed_repo(h: &Harness, cx: &mut TestAppContext) {
    init_repo(&h.dir);
    h.file("a.txt", "one\n");
    h.file("b.txt", "bee\n");
    commit_all(&h.dir, "first");
    h.file("a.txt", "two\n");
    std::fs::remove_file(h.dir.join("b.txt")).unwrap();
    h.file("c.txt", "staged\n");
    git(&h.dir, &["add", "c.txt"]);
    std::fs::create_dir_all(h.dir.join("d")).unwrap();
    h.file("d/e.txt", "new\n");
    open_folder(h, cx, &h.dir);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
}
