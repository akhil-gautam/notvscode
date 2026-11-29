//! The session worktree lifecycle on real repositories. Every git of this binary (the test's
//! and `nv_git`'s) runs with a temp HOME, no system config and an empty global config, set
//! before `main` (pre-audit G-03).
use nv_agent_host::{
    DeleteOutcome, MergeBack, SessionWorktree, create_worktree, delete_session_worktree,
    merge_back, session_worktrees,
};
use nv_threads::{Thread, ThreadStore};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Once, OnceLock},
};

static ISOLATE: Once = Once::new();
static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();

extern "C" fn remove_home() {
    if let Some(home) = HOME.get() {
        let _ = fs::remove_dir_all(home.path());
    }
}

fn isolate() {
    ISOLATE.call_once(|| {
        let home = HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let global = home.path().join("gitconfig");
        fs::write(&global, "").unwrap();
        // SAFETY: runs once, before `main`, while the process has one thread.
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_CONFIG_GLOBAL", &global);
            libc::atexit(remove_home);
        }
    });
}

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

fn git(dir: &Path, args: &[&str]) -> String {
    isolate();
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

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: ThreadStore,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let root = base.join("demo");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    let hooks = base.join("no-hooks");
    fs::create_dir(&hooks).unwrap();
    git(
        &root,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    git(&root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    let store = ThreadStore::new(base.join("threads"));
    Fixture {
        _dir: dir,
        root,
        store,
    }
}

/// A chat titled `title` with its own worktree, saved in the store.
fn session(f: &Fixture, title: &str) -> Thread {
    let mut thread = Thread::new(f.root.clone(), 1);
    thread.title = title.into();
    create_worktree(&mut thread).expect("worktree");
    f.store.rewrite(&thread).unwrap();
    thread
}

fn listed(f: &Fixture, thread: &Thread) -> SessionWorktree {
    session_worktrees(&f.root, Some(&f.store))
        .into_iter()
        .find(|w| w.thread_id == thread.id)
        .expect("listed")
}

#[test]
fn list_only_sessions_of_this_repository() {
    let f = fixture();
    let a = session(&f, "First");
    let b = session(&f, "Second");
    let other = f.root.parent().unwrap().join("other");
    git(&f.root, &["worktree", "add", "-q", other.to_str().unwrap()]);
    let mut list = session_worktrees(&f.root, Some(&f.store));
    list.sort_by(|x, y| x.title.cmp(&y.title));
    let titles: Vec<_> = list.iter().map(|w| w.title.clone()).collect();
    assert_eq!(titles, [Some("First".into()), Some("Second".into())]);
    assert!(list.iter().all(|w| w.path != other));
    assert_eq!(
        listed(&f, &a).branch,
        a.worktree.as_ref().map(|w| w.branch.clone())
    );
    assert!(!listed(&f, &b).dirty && listed(&f, &b).ahead == 0);
}

#[test]
fn list_keeps_orphans_with_no_title() {
    let f = fixture();
    let a = session(&f, "Gone");
    f.store.delete(&a.id).unwrap();
    assert_eq!(listed(&f, &a).title, None);
}

#[test]
fn list_marks_dirty_and_ahead() {
    let f = fixture();
    let a = session(&f, "Dirty");
    let b = session(&f, "Ahead");
    fs::write(a.worktree.as_ref().unwrap().path.join("a.txt"), "edited\n").unwrap();
    let wb = &b.worktree.as_ref().unwrap().path;
    fs::write(wb.join("a.txt"), "committed\n").unwrap();
    git(wb, &["commit", "-q", "-am", "work"]);
    let (la, lb) = (listed(&f, &a), listed(&f, &b));
    assert!(la.dirty && la.ahead == 0, "{la:?}");
    assert!(!lb.dirty && lb.ahead == 1, "{lb:?}");
}

#[test]
fn delete_dirty_worktree_needs_force() {
    let f = fixture();
    let a = session(&f, "Dirty");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("new.txt"), "x").unwrap();
    assert_eq!(
        delete_session_worktree(&f.root, &listed(&f, &a), false).unwrap(),
        DeleteOutcome::NeedsForce {
            dirty: true,
            unmerged_commits: 0
        }
    );
    assert!(path.exists());
}

#[test]
fn delete_with_unmerged_commits_needs_force() {
    let f = fixture();
    let a = session(&f, "Ahead");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("a.txt"), "c\n").unwrap();
    git(&path, &["commit", "-q", "-am", "c"]);
    assert_eq!(
        delete_session_worktree(&f.root, &listed(&f, &a), false).unwrap(),
        DeleteOutcome::NeedsForce {
            dirty: false,
            unmerged_commits: 1
        }
    );
    assert!(path.exists());
}

#[test]
fn forced_delete_removes_dir_and_branch() {
    let f = fixture();
    let a = session(&f, "Ahead");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("a.txt"), "c\n").unwrap();
    git(&path, &["commit", "-q", "-am", "c"]);
    fs::write(path.join("b.txt"), "dirty").unwrap();
    assert_eq!(
        delete_session_worktree(&f.root, &listed(&f, &a), true).unwrap(),
        DeleteOutcome::Deleted
    );
    assert!(!path.exists());
    assert_eq!(git(&f.root, &["branch", "--list", "notvscode/*"]), "");
}

#[test]
fn a_clean_merged_worktree_deletes_without_force() {
    let f = fixture();
    let a = session(&f, "Clean");
    let path = a.worktree.as_ref().unwrap().path.clone();
    assert_eq!(
        delete_session_worktree(&f.root, &listed(&f, &a), false).unwrap(),
        DeleteOutcome::Deleted
    );
    assert!(!path.exists());
    assert_eq!(git(&f.root, &["branch", "--list", "notvscode/*"]), "");
}

#[test]
fn a_users_own_worktree_is_never_deleted() {
    let f = fixture();
    let other = f.root.parent().unwrap().join("other");
    git(
        &f.root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "notvscode/mine",
            other.to_str().unwrap(),
        ],
    );
    let w = SessionWorktree {
        path: other.clone(),
        branch: Some("notvscode/mine".into()),
        thread_id: "other".into(),
        title: None,
        dirty: false,
        ahead: 0,
    };
    assert!(delete_session_worktree(&f.root, &w, true).is_err());
    assert!(merge_back(&f.root, &w).is_err());
    assert!(other.exists());
}

#[test]
fn merge_into_dirty_tree_is_refused() {
    let f = fixture();
    let a = session(&f, "Work");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("a.txt"), "theirs\n").unwrap();
    // A modified tracked file in the main checkout (pre-audit T11-04: not an untracked one).
    fs::write(f.root.join("a.txt"), "mine\n").unwrap();
    assert_eq!(
        merge_back(&f.root, &listed(&f, &a)).unwrap(),
        MergeBack::MainTreeDirty
    );
    assert_eq!(fs::read_to_string(path.join("a.txt")).unwrap(), "theirs\n");
    assert!(git(&f.root, &["branch", "--list", "notvscode/*"]).contains("notvscode/"));
}

#[test]
fn an_untracked_file_in_the_main_tree_does_not_block_a_merge() {
    let f = fixture();
    let a = session(&f, "Work");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("new.txt"), "agent\n").unwrap();
    fs::write(f.root.join("scratch.txt"), "mine\n").unwrap();
    assert_eq!(
        merge_back(&f.root, &listed(&f, &a)).unwrap(),
        MergeBack::Merged
    );
}

#[test]
fn merge_commits_the_worktree_changes_first() {
    let f = fixture();
    let a = session(&f, "Work");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("new.txt"), "agent\n").unwrap();
    assert_eq!(
        merge_back(&f.root, &listed(&f, &a)).unwrap(),
        MergeBack::Merged
    );
    assert_eq!(
        fs::read_to_string(f.root.join("new.txt")).unwrap(),
        "agent\n"
    );
    let subject = git(&f.root, &["log", "-1", "--format=%s", "HEAD^2"]);
    assert_eq!(subject, "notvscode: Work");
}

#[test]
fn merge_back_removes_worktree_and_branch() {
    let f = fixture();
    let a = session(&f, "Work");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("a.txt"), "agent\n").unwrap();
    assert_eq!(
        merge_back(&f.root, &listed(&f, &a)).unwrap(),
        MergeBack::Merged
    );
    assert!(!path.exists());
    assert_eq!(git(&f.root, &["branch", "--list", "notvscode/*"]), "");
    assert!(session_worktrees(&f.root, Some(&f.store)).is_empty());
}

#[test]
fn merge_of_a_session_with_no_work_is_up_to_date_and_removes_it() {
    let f = fixture();
    let a = session(&f, "Nothing");
    let path = a.worktree.as_ref().unwrap().path.clone();
    assert_eq!(
        merge_back(&f.root, &listed(&f, &a)).unwrap(),
        MergeBack::UpToDate
    );
    assert!(!path.exists());
    assert_eq!(git(&f.root, &["branch", "--list", "notvscode/*"]), "");
}

#[test]
fn merge_conflict_aborts_and_keeps_the_branch() {
    let f = fixture();
    let a = session(&f, "Work");
    let path = a.worktree.as_ref().unwrap().path.clone();
    fs::write(path.join("a.txt"), "theirs\n").unwrap();
    fs::write(f.root.join("a.txt"), "ours\n").unwrap();
    git(&f.root, &["commit", "-q", "-am", "ours"]);
    assert_eq!(
        merge_back(&f.root, &listed(&f, &a)).unwrap(),
        MergeBack::Conflicts(vec!["a.txt".into()])
    );
    assert_eq!(git(&f.root, &["status", "--porcelain"]), "");
    assert!(path.exists());
    assert!(git(&f.root, &["branch", "--list", "notvscode/*"]).contains("notvscode/"));
}
