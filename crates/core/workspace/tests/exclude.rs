use nv_settings::{ExcludeValue, Settings};
use nv_workspace::{ExcludeSet, GitIgnore};
use std::path::Path;

fn set(patterns: &[(&str, ExcludeValue)]) -> ExcludeSet {
    let owned: Vec<(String, ExcludeValue)> = patterns
        .iter()
        .map(|(g, v)| (g.to_string(), v.clone()))
        .collect();
    ExcludeSet::new(&owned)
}

fn on(glob: &str) -> (&str, ExcludeValue) {
    (glob, ExcludeValue::Enabled(true))
}

fn no_siblings(_: &str) -> bool {
    false
}

#[test]
fn vs_code_default_files_exclude() {
    let ex = ExcludeSet::new(&Settings::default().files.exclude);
    for p in [
        ".git",
        "sub/.git",
        ".hg",
        "a/b/.DS_Store",
        "Thumbs.db",
        ".jj",
    ] {
        assert!(ex.is_excluded(p, &no_siblings), "{p}");
    }
    for p in [".gitignore", "git", "src/main.rs", ".github", "DS_Store"] {
        assert!(!ex.is_excluded(p, &no_siblings), "{p}");
    }
}

#[test]
fn globs_are_relative_to_the_workspace_root() {
    // `*` stops at `/`; a pattern without `**/` only matches from the root.
    let ex = set(&[
        on("node_modules"),
        on("*.log"),
        on("**/dist"),
        on("{out,build}/**"),
    ]);
    assert!(ex.is_excluded("node_modules", &no_siblings));
    assert!(!ex.is_excluded("pkg/node_modules", &no_siblings));
    assert!(ex.is_excluded("a.log", &no_siblings));
    assert!(!ex.is_excluded("logs/a.log", &no_siblings));
    assert!(ex.is_excluded("dist", &no_siblings));
    assert!(ex.is_excluded("x/y/dist", &no_siblings));
    assert!(ex.is_excluded("out/main.js", &no_siblings));
    assert!(ex.is_excluded("build/a/b.o", &no_siblings));
    assert!(!ex.is_excluded("src/out/x", &no_siblings));
}

#[test]
fn disabled_and_invalid_patterns_are_skipped() {
    let ex = set(&[
        ("**/.git", ExcludeValue::Enabled(false)),
        on("[unclosed"),
        on("**/tmp"),
    ]);
    assert!(!ex.is_excluded(".git", &no_siblings));
    assert!(ex.is_excluded("a/tmp", &no_siblings));
    assert_eq!(ex.skipped(), 1);
    assert_eq!(ex.len(), 1);
}

#[test]
fn sibling_clauses_need_the_sibling() {
    let ex = set(&[("**/*.js", ExcludeValue::When("$(basename).ts".into()))]);
    let has_ts = |name: &str| name == "app.ts";
    assert!(ex.is_excluded("src/app.js", &has_ts));
    assert!(!ex.is_excluded("src/other.js", &has_ts));
    assert!(!ex.is_excluded("src/app.js", &no_siblings));
}

#[test]
fn an_empty_set_excludes_nothing() {
    let ex = ExcludeSet::default();
    assert!(ex.is_empty());
    assert!(!ex.is_excluded(".git", &no_siblings));
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn gitignore_rules_nest_like_git() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, ".gitignore", "target/\n*.log\n/root-only.txt\n");
    write(root, "sub/.gitignore", "!keep.log\nlocal/\n");
    write(root, ".git/info/exclude", "secret.txt\n");
    let mut gi = GitIgnore::new(root, false);
    let ig = |gi: &mut GitIgnore, rel: &str, dir: bool| gi.is_ignored(&root.join(rel), dir);
    assert!(ig(&mut gi, "target", true));
    assert!(
        ig(&mut gi, "target/debug/app", false),
        "inside an ignored dir"
    );
    assert!(!ig(&mut gi, "target", false), "a dir-only rule skips files");
    assert!(ig(&mut gi, "a.log", false));
    assert!(ig(&mut gi, "deep/x/b.log", false));
    assert!(!ig(&mut gi, "sub/keep.log", false), "re-included below");
    assert!(ig(&mut gi, "sub/other.log", false));
    assert!(ig(&mut gi, "sub/local", true));
    assert!(!ig(&mut gi, "local", true), "sub's rule stays in sub");
    assert!(ig(&mut gi, "root-only.txt", false));
    assert!(
        !ig(&mut gi, "sub/root-only.txt", false),
        "anchored to the root"
    );
    assert!(ig(&mut gi, "secret.txt", false), ".git/info/exclude");
    assert!(!ig(&mut gi, "src/main.rs", false));
}

#[test]
fn gitignore_changes_are_picked_up_after_invalidate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut gi = GitIgnore::new(root, false);
    assert!(!gi.is_ignored(&root.join("a.tmp"), false));
    write(root, ".gitignore", "*.tmp\n");
    gi.invalidate(root);
    assert!(gi.is_ignored(&root.join("a.tmp"), false));
}

#[test]
fn paths_outside_the_root_are_not_ignored() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), ".gitignore", "*\n");
    let mut gi = GitIgnore::new(dir.path(), false);
    assert!(!gi.is_ignored(Path::new("/elsewhere/file"), false));
    assert!(!gi.is_ignored(dir.path(), true), "the root itself");
}
