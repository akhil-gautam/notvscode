use nv_lsp::lsp::{self, FileSystemWatcher, GlobPattern, OneOf, RelativePattern, WatchKind};
use nv_lsp::watch::{FileChangeKind, Watchers, did_change_watched_files};
use proptest::prelude::*;
use std::path::{Path, PathBuf};

fn string(pattern: &str, kind: Option<WatchKind>) -> FileSystemWatcher {
    FileSystemWatcher {
        glob_pattern: GlobPattern::String(pattern.into()),
        kind,
    }
}

fn relative(base: &str, pattern: &str) -> FileSystemWatcher {
    FileSystemWatcher {
        glob_pattern: GlobPattern::Relative(RelativePattern {
            base_uri: OneOf::Right(nv_lsp::path_to_uri(Path::new(base))),
            pattern: pattern.into(),
        }),
        kind: None,
    }
}

fn watchers(ws: &[FileSystemWatcher]) -> Watchers {
    let refs: Vec<&FileSystemWatcher> = ws.iter().collect();
    Watchers::new(&refs, Some(Path::new("/ws")))
}

fn matches(pattern: &str, path: &str) -> bool {
    watchers(&[string(pattern, None)]).matches(Path::new(path), FileChangeKind::Changed)
}

#[test]
fn glob_semantics_star_doublestar_braces_and_brackets() {
    // (pattern, path, matches)
    let table = [
        ("**/*.rs", "/ws/src/main.rs", true),
        ("**/*.rs", "/ws/main.rs", true),
        ("**/*.rs", "/ws/src/main.rsx", false),
        ("*.{rs,toml}", "/ws/Cargo.toml", true),
        ("*.{rs,toml}", "/ws/lib.rs", true),
        ("*.{rs,toml}", "/ws/lib.go", false),
        ("*.rs", "/ws/src/lib.rs", false),
        ("**/Cargo.{toml,lock}", "/ws/crates/a/Cargo.lock", true),
        ("**/Cargo.{toml,lock}", "/ws/Cargo.json", false),
        ("src/**", "/ws/src/a/b.rs", true),
        ("src/**", "/ws/other/a.rs", false),
        ("src/*.rs", "/ws/src/a.rs", true),
        ("src/*.rs", "/ws/src/a/b.rs", false),
        ("[!a]b", "/ws/cb", true),
        ("[!a]b", "/ws/ab", false),
        ("[ab]c", "/ws/bc", true),
        ("[ab]c", "/ws/cc", false),
        ("a?c", "/ws/abc", true),
        ("a?c", "/ws/a/c", false),
        ("**/node_modules/**", "/ws/x/node_modules/y/z.js", true),
        ("**/.git/**", "/ws/.git/HEAD", true),
        ("**", "/ws/anything/at/all", true),
        ("**/test/**/*.rs", "/ws/a/test/b/c/d.rs", true),
        ("**/test/**/*.rs", "/ws/a/tests/b.rs", false),
        ("/abs/**/*.txt", "/abs/x/y.txt", true),
        ("*.RS", "/ws/a.rs", false),
    ];
    for (pattern, path, expected) in table {
        assert_eq!(matches(pattern, path), expected, "{pattern} vs {path}");
    }
}

#[test]
fn relative_patterns_use_their_base_folder() {
    let w = watchers(&[relative("/ws/crates/a", "src/**/*.rs")]);
    let k = FileChangeKind::Changed;
    assert!(w.matches(Path::new("/ws/crates/a/src/lib.rs"), k));
    assert!(w.matches(Path::new("/ws/crates/a/src/x/y.rs"), k));
    assert!(!w.matches(Path::new("/ws/crates/b/src/lib.rs"), k));
    assert!(!w.matches(Path::new("/ws/crates/a/lib.rs"), k));
    // The base itself is not a file under it.
    assert!(!w.matches(Path::new("/ws/crates/a"), k));
}

#[test]
fn kind_filters_events() {
    let w = watchers(&[string("**/*.rs", Some(WatchKind::Change))]);
    let p = Path::new("/ws/a.rs");
    assert!(w.matches(p, FileChangeKind::Changed));
    assert!(!w.matches(p, FileChangeKind::Created));
    assert!(!w.matches(p, FileChangeKind::Deleted));
    // Without a kind: create, change and delete.
    let all = watchers(&[string("**/*.rs", None)]);
    assert!(all.matches(p, FileChangeKind::Created));
    assert!(all.matches(p, FileChangeKind::Deleted));
    let del = watchers(&[string("**/*.rs", Some(WatchKind::Delete))]);
    assert!(del.matches(p, FileChangeKind::Deleted));
    assert!(!del.matches(p, FileChangeKind::Changed));
}

#[test]
fn batches_events_into_one_notification() {
    let w = watchers(&[string("**/*.rs", None)]);
    let events = vec![
        (PathBuf::from("/ws/a.rs"), FileChangeKind::Created),
        (PathBuf::from("/ws/b.rs"), FileChangeKind::Changed),
        (PathBuf::from("/ws/c.txt"), FileChangeKind::Changed),
        // The same file again: once, the later kind.
        (PathBuf::from("/ws/a.rs"), FileChangeKind::Changed),
    ];
    let params = did_change_watched_files(&events, &w).expect("some match");
    let got: Vec<(String, lsp::FileChangeType)> = params
        .changes
        .iter()
        .map(|c| (c.uri.as_str().to_string(), c.typ))
        .collect();
    assert_eq!(
        got,
        vec![
            ("file:///ws/a.rs".to_string(), lsp::FileChangeType::CHANGED),
            ("file:///ws/b.rs".to_string(), lsp::FileChangeType::CHANGED),
        ]
    );
}

#[test]
fn no_matching_event_sends_nothing() {
    let w = watchers(&[string("**/*.rs", None)]);
    let events = vec![(PathBuf::from("/ws/a.txt"), FileChangeKind::Changed)];
    assert!(did_change_watched_files(&events, &w).is_none());
    assert!(did_change_watched_files(&[], &w).is_none());
    assert!(did_change_watched_files(&events, &Watchers::default()).is_none());
}

#[test]
fn a_path_outside_the_workspace_never_matches_a_relative_pattern() {
    let w = watchers(&[relative("/ws", "**/*.rs")]);
    assert!(w.matches(Path::new("/ws/a.rs"), FileChangeKind::Changed));
    assert!(!w.matches(Path::new("/elsewhere/a.rs"), FileChangeKind::Changed));
    assert!(!w.matches(Path::new("/ws-other/a.rs"), FileChangeKind::Changed));
    assert!(!w.matches(Path::new("relative/a.rs"), FileChangeKind::Changed));
}

proptest! {
    #[test]
    fn any_glob_text_compiles_or_is_skipped_without_panicking(
        pattern in "\\PC{0,40}",
        path in "/[a-z/.]{0,30}",
    ) {
        let w = watchers(&[string(&pattern, None), relative("/ws", &pattern)]);
        let _ = w.matches(Path::new(&path), FileChangeKind::Changed);
    }
}

#[test]
fn the_queue_keeps_each_path_once_and_is_bounded() {
    use nv_lsp::watch::{EventQueue, MAX_QUEUED};
    let mut q = EventQueue::default();
    q.push("/ws/a".into(), FileChangeKind::Created);
    q.push("/ws/a".into(), FileChangeKind::Changed);
    q.push("/ws/b".into(), FileChangeKind::Changed);
    q.push("/ws/b".into(), FileChangeKind::Deleted);
    assert_eq!(q.len(), 2);
    assert_eq!(
        q.flush(),
        vec![
            (PathBuf::from("/ws/a"), FileChangeKind::Created),
            (PathBuf::from("/ws/b"), FileChangeKind::Deleted),
        ]
    );
    assert!(q.is_empty());
    for i in 0..MAX_QUEUED + 100 {
        q.push(PathBuf::from(format!("/ws/f{i}")), FileChangeKind::Changed);
    }
    assert_eq!(q.len(), MAX_QUEUED);
    assert_eq!(q.dropped(), 100);
    // A path already queued still updates at the limit.
    q.push("/ws/f0".into(), FileChangeKind::Deleted);
    assert_eq!(q.len(), MAX_QUEUED);
    assert_eq!(q.flush()[0].1, FileChangeKind::Deleted);
    assert_eq!(q.dropped(), 0);
}

#[test]
fn dot_git_paths_are_recognised() {
    use nv_lsp::watch::in_dot_git;
    assert!(in_dot_git(Path::new("/ws/.git/objects/ab/cdef")));
    assert!(in_dot_git(Path::new("/ws/sub/.git")));
    assert!(!in_dot_git(Path::new("/ws/.github/x.yml")));
    assert!(!in_dot_git(Path::new("/ws/a.gitignore")));
}
