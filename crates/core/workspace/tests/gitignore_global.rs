//! The user's global git excludes file is read once per `GitIgnore`, not again on every
//! rescan batch. Alone in its binary: it points `HOME` at a temporary folder.
use nv_workspace::GitIgnore;

#[test]
fn rescans_reuse_the_global_excludes_and_reload_info_exclude() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".config");
    std::fs::create_dir_all(config.join("git")).unwrap();
    std::fs::write(config.join("git/ignore"), "*.log\n").unwrap();
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("XDG_CONFIG_HOME", &config);
        std::env::remove_var("GIT_CONFIG_GLOBAL");
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".git/info")).unwrap();
    std::fs::write(root.join(".git/info/exclude"), "").unwrap();
    let mut gi = GitIgnore::new(root, true);
    assert!(gi.is_ignored(&root.join("a.log"), false));
    assert!(!gi.is_ignored(&root.join("a.tmp"), false));
    // A rescan re-reads `.git/info/exclude` but keeps the global rules it already has.
    std::fs::write(config.join("git/ignore"), "").unwrap();
    std::fs::write(root.join(".git/info/exclude"), "*.tmp\n").unwrap();
    gi.invalidate_all();
    assert!(gi.is_ignored(&root.join("a.tmp"), false));
    assert!(
        gi.is_ignored(&root.join("a.log"), false),
        "the global file is not read again"
    );
    // A new `GitIgnore` (a new folder or index) reads it afresh.
    assert!(!GitIgnore::new(root, true).is_ignored(&root.join("a.log"), false));
}
