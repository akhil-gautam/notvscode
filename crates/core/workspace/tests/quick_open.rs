//! Quick Open's file side: the workspace file index (ripgrep's rules via the `ignore`
//! crate, like VS Code's `rg --files --hidden --no-require-git`) and fuzzy ranking with
//! highlights, recently opened first.
#![allow(clippy::single_range_in_vec_init)] // expected highlight lists
use nv_settings::Settings;
use nv_workspace::{ExcludeSet, FileIndex, FileMatch, QuickOpenQuery, parse_quick_open_query};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn write(root: &Path, rel: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "").unwrap();
}

fn rels(index: &FileIndex) -> Vec<String> {
    let mut v: Vec<String> = index.files().map(str::to_string).collect();
    v.sort();
    v
}

fn default_excludes() -> ExcludeSet {
    let s = Settings::default();
    ExcludeSet::union(&[&s.files.exclude, &s.search.exclude])
}

#[test]
fn the_index_follows_vs_code_file_search_rules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for f in [
        "src/main.rs",
        ".github/workflows/ci.yml",
        ".git/HEAD",
        "target/debug/app",
        "node_modules/x/index.js",
        "notes.log",
        "sub/.gitignore",
        "sub/keep.rs",
        "sub/gen.rs",
    ] {
        write(root, f);
    }
    std::fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
    std::fs::write(root.join("sub/.gitignore"), "gen.rs\n").unwrap();
    let never = AtomicBool::new(false);
    let index = FileIndex::build(root, default_excludes(), true, &never);
    assert_eq!(
        rels(&index),
        [
            ".github/workflows/ci.yml",
            ".gitignore",
            "src/main.rs",
            "sub/.gitignore",
            "sub/keep.rs"
        ]
    );
    // search.useIgnoreFiles: false lists ignored files too (excludes still apply).
    let all = FileIndex::build(root, default_excludes(), false, &never);
    assert!(rels(&all).contains(&"target/debug/app".to_string()));
    assert!(rels(&all).contains(&"notes.log".to_string()));
    assert!(!rels(&all).iter().any(|r| r.starts_with(".git/")));
    // A cancelled build stops early.
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        FileIndex::build(root, default_excludes(), true, &cancelled).len(),
        0
    );
}

fn index(files: &[&str]) -> FileIndex {
    FileIndex::from_paths(
        Path::new("/ws"),
        files.iter().map(|f| f.to_string()).collect(),
    )
}

fn labels(ms: &[FileMatch]) -> Vec<String> {
    ms.iter()
        .map(|m| {
            if m.description.is_empty() {
                m.label.clone()
            } else {
                format!("{}/{}", m.description, m.label)
            }
        })
        .collect()
}

fn search(index: &FileIndex, q: &str) -> Vec<String> {
    labels(&index.search(q, &[], 100).files)
}

#[test]
fn file_name_matches_rank_above_path_matches() {
    let ix = index(&[
        "library/x.rs",
        "src/lib.rs",
        "crates/text/src/lib.rs",
        "lib.rs.bak",
    ]);
    assert_eq!(
        search(&ix, "lib"),
        [
            "src/lib.rs",
            "crates/text/src/lib.rs",
            "lib.rs.bak",
            "library/x.rs"
        ]
    );
}

#[test]
fn exact_names_come_first_then_shorter_paths() {
    let ix = index(&[
        "src/main.rs",
        "main.rs",
        "src/main.rs.orig",
        "lib/deep/main.rs",
        "a/b/main.rs",
    ]);
    // Equal scores: shorter label + description, then shorter path, then the description
    // in file-name order.
    assert_eq!(
        search(&ix, "main.rs"),
        [
            "main.rs",
            "a/b/main.rs",
            "src/main.rs",
            "lib/deep/main.rs",
            "src/main.rs.orig"
        ]
    );
}

#[test]
fn every_word_must_match_and_slashes_match_the_path() {
    let ix = index(&[
        "crates/core/text/src/lib.rs",
        "crates/core/fs/src/lib.rs",
        "crates/ui/app/src/main.rs",
    ]);
    assert_eq!(search(&ix, "text lib"), ["crates/core/text/src/lib.rs"]);
    assert_eq!(
        search(&ix, "core/lib"),
        ["crates/core/fs/src/lib.rs", "crates/core/text/src/lib.rs"]
    );
    assert!(search(&ix, "zzz").is_empty());
}

#[test]
fn matches_carry_label_and_description_highlights() {
    let ix = index(&["crates/core/text/src/rope.rs"]);
    let r = ix.search("rope", &[], 10);
    let hit = &r.files[0];
    assert_eq!(hit.label, "rope.rs");
    assert_eq!(hit.description, "crates/core/text/src");
    assert_eq!(hit.label_highlights, [0..4]);
    assert!(hit.description_highlights.is_empty());
    assert_eq!(hit.path, PathBuf::from("/ws/crates/core/text/src/rope.rs"));
    let r = ix.search("text/rope", &[], 10);
    let hit = &r.files[0];
    assert_eq!(hit.description_highlights, [12..17]);
    assert_eq!(hit.label_highlights, [0..4]);
}

#[test]
fn recently_opened_comes_first_and_is_not_repeated() {
    let ix = index(&["src/a.rs", "src/b.rs", "src/c.rs"]);
    let history = [
        PathBuf::from("/ws/src/c.rs"),
        PathBuf::from("/elsewhere/notes/b.md"),
    ];
    // An empty query shows the history only.
    let r = ix.search("", &history, 10);
    assert_eq!(labels(&r.recent), ["src/c.rs", "/elsewhere/notes/b.md"]);
    assert!(r.files.is_empty());
    let r = ix.search("rs", &history, 10);
    assert_eq!(labels(&r.recent), ["src/c.rs"]);
    assert_eq!(labels(&r.files), ["src/a.rs", "src/b.rs"]);
    let r = ix.search("b", &history, 10);
    assert_eq!(labels(&r.recent), ["/elsewhere/notes/b.md"]);
    assert_eq!(labels(&r.files), ["src/b.rs"]);
}

#[test]
fn results_are_capped() {
    let files: Vec<String> = (0..50).map(|i| format!("f{i}.rs")).collect();
    let ix = FileIndex::from_paths(Path::new("/ws"), files);
    assert_eq!(ix.search("f", &[], 7).files.len(), 7);
}

#[test]
fn watcher_changes_update_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root, "a.rs");
    std::fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
    let never = AtomicBool::new(false);
    let mut ix = FileIndex::build(&root, default_excludes(), true, &never);
    write(&root, "new/b.rs");
    write(&root, "new/c.tmp");
    write(&root, "node_modules/d.js");
    std::fs::remove_file(root.join("a.rs")).unwrap();
    ix.apply_changes(&[
        root.join("new"),
        root.join("a.rs"),
        root.join("node_modules/d.js"),
    ]);
    assert_eq!(rels(&ix), [".gitignore", "new/b.rs"]);
    std::fs::remove_dir_all(root.join("new")).unwrap();
    ix.apply_changes(&[root.join("new")]);
    assert_eq!(rels(&ix), [".gitignore"]);
}

#[test]
fn quick_open_queries_can_end_in_a_line_and_column() {
    let q = |s: &str| parse_quick_open_query(s);
    assert_eq!(
        q("main.rs:12"),
        QuickOpenQuery {
            filter: "main.rs".into(),
            line: Some(12),
            column: None,
            end: None,
        }
    );
    assert_eq!(
        q("main.rs:12:5"),
        QuickOpenQuery {
            filter: "main.rs".into(),
            line: Some(12),
            column: Some(5),
            end: None,
        }
    );
    assert_eq!(
        q("  lib  "),
        QuickOpenQuery {
            filter: "lib".into(),
            line: None,
            column: None,
            end: None,
        }
    );
    assert_eq!(q("a:b").filter, "a:b");
    assert_eq!(q("x.rs#20").line, Some(20));
}

/// A large index of names that differ only in case (the probe that panicked Rust's sort
/// with "does not correctly implement a total order").
#[test]
fn ranking_many_case_variant_names_does_not_panic() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let stems = ["readme", "index", "main", "lib", "mod"];
    for _ in 0..8 {
        let files: Vec<String> = (0..3000)
            .map(|_| {
                let stem: String = stems[(next() % 5) as usize]
                    .chars()
                    .map(|c| {
                        if next() % 2 == 0 {
                            c.to_ascii_uppercase()
                        } else {
                            c
                        }
                    })
                    .collect();
                format!("d{}/e{}/{stem}.md", next() % 7, next() % 5)
            })
            .collect();
        let ix = FileIndex::from_paths(Path::new("/ws"), files);
        for q in ["md", "readme", "e", "d1"] {
            let r = ix.search(q, &[], 512);
            assert!(!r.files.is_empty());
        }
    }
}

/// VS Code scores editor history on the label alone unless the query has a path separator
/// (`labelOnlyEditorHistoryPickAccessor`).
#[test]
fn history_matches_the_file_name_unless_the_query_has_a_slash() {
    let ix = index(&["src/a.rs", "lib/src.rs"]);
    let history = [PathBuf::from("/ws/src/a.rs")];
    let r = ix.search("src", &history, 10);
    assert!(r.recent.is_empty());
    // Not recently opened by name, so it is not in the file results' dedupe either.
    assert_eq!(labels(&r.files), ["lib/src.rs", "src/a.rs"]);
    let r = ix.search("a.rs", &history, 10);
    assert_eq!(labels(&r.recent), ["src/a.rs"]);
    assert!(r.recent[0].description_highlights.is_empty());
    let r = ix.search("src/a", &history, 10);
    assert_eq!(labels(&r.recent), ["src/a.rs"]);
    assert_eq!(r.recent[0].description_highlights, [0..3]);
}

/// VS Code's `extractRangeFromFilter` pattern:
/// `/\s?[#:\(](?:line )?(\d*)(?:[#:,](\d*))?(?:-(\d*)(?:[#:,](\d*))?)?\)?:?\s*$/`.
#[test]
fn quick_open_line_suffixes_follow_vs_code() {
    let q = |s: &str| {
        let q = parse_quick_open_query(s);
        (q.filter, q.line, q.column)
    };
    let f = |s: &str| s.to_string();
    assert_eq!(q("main.rs(12,5)"), (f("main.rs"), Some(12), Some(5)));
    assert_eq!(q("main.rs(12)"), (f("main.rs"), Some(12), None));
    assert_eq!(q("main.rs:12:"), (f("main.rs"), Some(12), None));
    assert_eq!(q("main.rs:12,5"), (f("main.rs"), Some(12), Some(5)));
    assert_eq!(q("main.rs#12:5"), (f("main.rs"), Some(12), Some(5)));
    assert_eq!(q("main.rs :12"), (f("main.rs"), Some(12), None));
    assert_eq!(q("main.rs:12:5-13:2"), (f("main.rs"), Some(12), Some(5)));
    assert_eq!(q("main.rs:12-14"), (f("main.rs"), Some(12), None));
    // A range's end is kept (VS Code selects the range); its column defaults to 1.
    let end = |s: &str| parse_quick_open_query(s).end;
    assert_eq!(end("main.rs:12:5-13:2"), Some((13, 2)));
    assert_eq!(end("main.rs:12-14"), Some((14, 1)));
    assert_eq!(end("main.rs(12,5-13,7)"), Some((13, 7)));
    assert_eq!(end("main.rs:12:5"), None);
    assert_eq!(end("main.rs:-3"), None, "no start line: the file's start");
    // Typing the colon before the number already lists the file (at its start).
    assert_eq!(q("main.rs:"), (f("main.rs"), Some(1), None));
    assert_eq!(q("main.rs#"), (f("main.rs"), Some(1), None));
    assert_eq!(q("a:b:12"), (f("a:b"), Some(12), None));
    assert_eq!(q("main.rs line 12"), (f("main.rs line 12"), None, None));
    assert_eq!(q("x.rs:99999999999"), (f("x.rs"), Some(u32::MAX), None));
    // `@` (Go to Symbol) is left alone unless a line suffix follows it.
    assert_eq!(q("@foo:1"), (f("@foo:1"), None, None));
    assert_eq!(q("a@b"), (f("a@b"), None, None));
}

/// Vanished paths leave by a range lookup, not a scan of the whole index: deleting
/// `node_modules` or switching branches reports thousands of paths at once.
#[test]
fn vanished_paths_leave_the_index_without_a_full_scan() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut files: Vec<String> = (0..200_000)
        .map(|i| format!("d{}/f{i}.rs", i % 500))
        .collect();
    files.extend([
        "gone/a.rs".into(),
        "gone/sub/b.rs".into(),
        "gone2/c.rs".into(),
    ]);
    let mut ix = FileIndex::from_paths(&root, files);
    let mut vanished: Vec<PathBuf> = (0..2_000)
        .map(|i| root.join(format!("node_modules/p{i}/index.js")))
        .collect();
    vanished.push(root.join("gone"));
    vanished.push(root.join("d7/f7.rs"));
    let t = std::time::Instant::now();
    ix.apply_changes(&vanished);
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(ix.len(), 200_000);
    let left: Vec<&str> = ix.files().filter(|f| f.starts_with("gone")).collect();
    assert_eq!(left, ["gone2/c.rs"]);
    assert!(!ix.files().any(|f| f == "d7/f7.rs"));
}

/// A watcher batch is planned off the main thread and applied as a diff. Paths the exclude
/// rules drop are never stat-ed: `npm install` reports tens of thousands under
/// `node_modules`.
#[test]
fn a_planned_batch_does_not_stat_excluded_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root, "a.rs");
    let never = AtomicBool::new(false);
    let mut ix = FileIndex::build(&root, default_excludes(), true, &never);
    let mut rules = ix.take_rules().expect("rules");
    let noise: Vec<PathBuf> = (0..20_000)
        .map(|i| root.join(format!("node_modules/p{}/f{i}.js", i % 300)))
        .collect();
    let before = nv_workspace::sync_stat_count();
    let plan = rules.plan(&noise);
    assert_eq!(nv_workspace::sync_stat_count(), before, "stats");
    assert!(!plan.rebuild);
    ix.restore_rules(rules);
    ix.apply_plan(plan);
    assert_eq!(rels(&ix), ["a.rs"]);
}

/// A new folder is walked with the exclude rules pruning it, not walked whole and then
/// filtered.
#[test]
fn a_new_folder_is_walked_under_the_exclude_rules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let never = AtomicBool::new(false);
    let mut ix = FileIndex::build(&root, default_excludes(), true, &never);
    write(&root, "pkg/lib.rs");
    write(&root, "pkg/node_modules/dep/index.js");
    let mut rules = ix.take_rules().unwrap();
    let before = nv_workspace::sync_stat_count();
    let plan = rules.plan(&[root.join("pkg")]);
    // The folder itself, nothing inside node_modules.
    assert_eq!(nv_workspace::sync_stat_count() - before, 1);
    ix.restore_rules(rules);
    ix.apply_plan(plan);
    assert_eq!(rels(&ix), ["pkg/lib.rs"]);
}

/// A changed ignore file re-filters the whole index: files it now ignores leave, files it
/// stopped ignoring join.
#[test]
fn an_ignore_file_change_asks_for_a_refilter() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root, "a.rs");
    write(&root, "b.tmp");
    std::fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
    let never = AtomicBool::new(false);
    let mut ix = FileIndex::build(&root, default_excludes(), true, &never);
    assert_eq!(rels(&ix), [".gitignore", "a.rs"]);
    std::fs::write(root.join(".gitignore"), "a.rs\n").unwrap();
    let mut rules = ix.take_rules().unwrap();
    let plan = rules.plan(&[root.join(".gitignore")]);
    assert!(plan.rebuild);
    ix.restore_rules(rules);
    let fresh = FileIndex::build(&root, default_excludes(), true, &never);
    assert_eq!(rels(&fresh), [".gitignore", "b.tmp"]);
}
