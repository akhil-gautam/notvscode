//! `files.exclude` / `search.exclude` `!` exceptions and `ignoreCase` (VS Code 1.151.1 `dq`
//! and `Pat`). The JSON fixture's expected values were produced by running 1.151.1's own
//! extracted `dq`/`Pat` functions in Node (provenance in the parity report).
use nv_settings::{ExcludeValue, SettingsStore};
use nv_workspace::{
    ExcludeSet, FileIndex, FileTree, GitIgnore, read_dir_entries,
    search::{PathFilter, TextQuery},
};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn patterns_from_json(v: &Value) -> Vec<(String, ExcludeValue)> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            let value = match v {
                Value::Bool(b) => ExcludeValue::Enabled(*b),
                Value::Object(o) => ExcludeValue::When(o["when"].as_str().unwrap().to_string()),
                other => panic!("unexpected pattern value {other}"),
            };
            (k.clone(), value)
        })
        .collect()
}

#[test]
fn vs_151_1_ground_truth_matcher_table() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/exclude_exceptions.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let patterns = patterns_from_json(&case["patterns"]);
        let ignore_case = case["ignoreCase"].as_bool().unwrap();
        let ex = ExcludeSet::new_with_case(&patterns, ignore_case);
        assert_eq!(ex.ignore_case(), ignore_case, "{name}");

        if name == "invalid glob exceptions skipped without disabling others" {
            assert_eq!(ex.exceptions().len(), 2, "{name}: invalid [ and {{ skipped");
        } else {
            let expected: Vec<&str> = case["exceptions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert_eq!(
                ex.exceptions()
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                expected,
                "{name} exceptions list"
            );
        }

        for q in case["queries"].as_array().unwrap() {
            let rel = q["path"].as_str().unwrap();
            let sibs: Vec<String> = q["siblings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect();
            let has_sib = |s: &str| sibs.iter().any(|n| n == s);
            let is_excepted = q["isExcepted"].as_bool().unwrap();
            let matches_excl = q["matchesExclude"].as_bool().unwrap();
            let could = q["couldBeneath"].as_bool().unwrap();
            assert_eq!(
                ex.is_excepted(rel),
                is_excepted,
                "{name} is_excepted({rel})"
            );
            assert_eq!(
                ex.matches_exclude(rel, &has_sib),
                matches_excl,
                "{name} matches_exclude({rel})"
            );
            assert_eq!(
                ex.could_exception_match_beneath(rel),
                could,
                "{name} could_beneath({rel})"
            );
            let d = ex.pat(
                rel,
                q["isDir"].as_bool().unwrap(),
                q["isParentExcluded"].as_bool().unwrap(),
                q["isHidden"].as_bool().unwrap(),
                &has_sib,
            );
            assert_eq!(
                d.is_excluded,
                q["pat"]["isExcluded"].as_bool().unwrap(),
                "{name} pat.is_excluded({rel})"
            );
            assert_eq!(
                d.is_visited,
                q["pat"]["isVisited"].as_bool().unwrap(),
                "{name} pat.is_visited({rel})"
            );
        }

        if let Some(exp) = case.get("explorer") {
            let mut states: HashMap<String, bool> = HashMap::new();
            let mut shown = Vec::new();
            let mut hidden = Vec::new();
            for item in exp["items"].as_array().unwrap() {
                let rel = item[0].as_str().unwrap();
                let is_dir = item[1].as_bool().unwrap();
                let parent_excluded = rel
                    .rsplit_once('/')
                    .and_then(|(p, _)| states.get(p).copied())
                    .unwrap_or(false);
                let d = ex.pat(rel, is_dir, parent_excluded, false, &|_| false);
                let key = if !d.is_excluded {
                    states.insert(rel.to_string(), false);
                    &mut shown
                } else if d.is_visited {
                    states.insert(rel.to_string(), true);
                    &mut shown
                } else {
                    states.insert(rel.to_string(), true);
                    &mut hidden
                };
                key.push(rel.to_string());
            }
            let exp_list = |k: &str| {
                exp[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            };
            assert_eq!(shown, exp_list("shown"), "{name} Explorer shown");
            assert_eq!(hidden, exp_list("hidden"), "{name} Explorer hidden");
        }
    }

    for table in fixture["beneathTables"].as_array().unwrap() {
        let name = table["name"].as_str().unwrap();
        let ex = ExcludeSet::new_with_case(
            &patterns_from_json(&table["patterns"]),
            table["ignoreCase"].as_bool().unwrap(),
        );
        for row in table["rows"].as_array().unwrap() {
            let p = row["path"].as_str().unwrap();
            assert_eq!(
                ex.is_excepted(p),
                row["isExcepted"].as_bool().unwrap(),
                "{name} is_excepted({p:?})"
            );
            assert_eq!(
                ex.could_exception_match_beneath(p),
                row["couldBeneath"].as_bool().unwrap(),
                "{name} could_beneath({p:?})"
            );
        }
    }
}

#[test]
fn budget_rejected_exception_does_not_disable_others_or_other_exceptions() {
    let bad = format!("!{}", "a*".repeat(5000));
    let patterns = vec![
        (bad, ExcludeValue::Enabled(true)),
        ("**/*.log".into(), ExcludeValue::Enabled(true)),
        ("!**/keep.log".into(), ExcludeValue::Enabled(true)),
    ];
    let ex = ExcludeSet::new_with_case(&patterns, true);
    assert_eq!(ex.exceptions(), &["**/keep.log".to_string()]);
    assert!(ex.is_excepted("sub/keep.log"));
    assert!(!ex.is_path_excluded("sub/keep.log", &|_| false));
    assert!(ex.is_path_excluded("sub/other.log", &|_| false));
}

#[test]
fn union_and_search_options_merge_files_and_search_exclude_by_key() {
    let files = vec![
        ("**/foo".to_string(), ExcludeValue::Enabled(true)),
        ("!**/keep".to_string(), ExcludeValue::Enabled(true)),
    ];
    let search = vec![
        ("**/foo".to_string(), ExcludeValue::Enabled(false)),
        ("!**/keep".to_string(), ExcludeValue::Enabled(false)),
    ];
    let merged = ExcludeSet::union(&[&files, &search]);
    assert!(
        !merged.matches_exclude("foo", &|_| false),
        "search.exclude false cancels files.exclude true on the same key"
    );
    assert!(
        !merged.is_excepted("keep"),
        "search.exclude !key:false cancels inherited files.exclude exception"
    );

    let opts = nv_workspace::search::SearchOptions::new(&files, &search, false);
    let ex = ExcludeSet::new_with_case(&opts.settings_excludes, false);
    assert!(!ex.matches_exclude("foo", &|_| false));
    assert!(!ex.is_excepted("keep"));
}

#[test]
fn user_and_workspace_layers_override_exclude_and_exception_keys() {
    let mut s = SettingsStore::new();
    s.set_user(Some(
        r#"{"files.exclude":{"**/Build":true,"!**/Build/Keep.Js":true,"**/*.tmp":true,"**/*.log":true}}"#,
    ))
    .unwrap();
    s.set_workspace(Some(
        r#"{"files.exclude":{"!**/Build/Keep.Js":false,"**/*.tmp":false,"!**/*.log":true}}"#,
    ))
    .unwrap();
    let merged = &s.settings().files.exclude;
    let ex = ExcludeSet::new_with_case(merged, true);
    assert!(
        ex.is_path_excluded("Build/keep.js", &|_| false),
        "workspace false disabled user's exception"
    );
    assert!(ex.is_path_excluded("Build/Other.Js", &|_| false));
    assert!(!ex.is_path_excluded("x.tmp", &|_| false));
    assert!(!ex.is_path_excluded("a.log", &|_| false) && ex.is_excepted("a.log"));
}

fn write(root: &Path, rel: &str) -> PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "needle_151\n").unwrap();
    p
}

fn expand_and_load(tree: &mut FileTree, dir: &Path) {
    tree.expand(dir);
    tree.set_children(dir, read_dir_entries(dir).unwrap());
}

fn tree_paths(t: &FileTree, root: &Path) -> BTreeSet<String> {
    t.rows()
        .into_iter()
        .map(|r| {
            r.path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

#[test]
fn end_to_end_explorer_tree_shows_excepted_files_and_hides_rest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "node_modules/@types/pkg/index.d.ts");
    write(root, "node_modules/lodash/index.js");
    write(root, "sub/keep.log");
    write(root, "sub/drop.log");

    let mut s = SettingsStore::new();
    s.set_user(Some(
        r#"{"files.exclude":{"node_modules":true,"**/*.log":true}}"#,
    ))
    .unwrap();
    s.set_workspace(Some(
        r#"{"files.exclude":{"!node_modules/@types":true,"!**/keep.log":true}}"#,
    ))
    .unwrap();
    let ex = ExcludeSet::new(&s.settings().files.exclude);
    let mut tree = FileTree::new(root, ex.clone(), GitIgnore::new(root, false), false);
    tree.set_children(root, read_dir_entries(root).unwrap());
    for rel in [
        "node_modules",
        "node_modules/lodash",
        "node_modules/@types",
        "node_modules/@types/pkg",
        "sub",
    ] {
        expand_and_load(&mut tree, &root.join(rel));
    }
    let got = tree_paths(&tree, root);
    let want: BTreeSet<String> = [
        "node_modules",
        "node_modules/lodash",
        "node_modules/@types",
        "node_modules/@types/pkg",
        "node_modules/@types/pkg/index.d.ts",
        "sub",
        "sub/keep.log",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(got, want);
}

#[test]
fn end_to_end_quick_open_index_and_watcher_apply_exceptions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "node_modules/@types/pkg/index.d.ts");
    write(root, "node_modules/lodash/index.js");
    write(root, "src/main.rs");

    let mut s = SettingsStore::new();
    s.set_user(Some(r#"{"files.exclude":{"node_modules":true}}"#))
        .unwrap();
    s.set_workspace(Some(r#"{"search.exclude":{"!node_modules/@types":true}}"#))
        .unwrap();
    let st = &s.settings().search;
    let fset = &s.settings().files;
    let ex = ExcludeSet::union(&[&fset.exclude, &st.exclude]);
    let never = AtomicBool::new(false);
    let mut index = FileIndex::build(root, ex, false, &never);
    let indexed: BTreeSet<String> = index.files().map(str::to_string).collect();
    assert!(indexed.contains("node_modules/@types/pkg/index.d.ts"));
    assert!(indexed.contains("src/main.rs"));
    assert!(!indexed.contains("node_modules/lodash/index.js"));

    let found = index.search("index", &[], 20);
    let labels: Vec<&str> = found.files.iter().map(|f| f.label.as_str()).collect();
    assert!(
        labels.contains(&"index.d.ts"),
        "quick open finds {labels:?}"
    );

    let added = write(root, "node_modules/@types/pkg/added_later.rs");
    let dropped = write(root, "node_modules/lodash/added_drop.js");
    index.apply_changes(&[added.clone(), dropped]);
    let after: BTreeSet<String> = index.files().map(str::to_string).collect();
    assert!(after.contains("node_modules/@types/pkg/added_later.rs"));
    assert!(!after.contains("node_modules/lodash/added_drop.js"));

    std::fs::remove_file(&added).unwrap();
    index.apply_changes(&[added]);
    let after_remove: BTreeSet<String> = index.files().map(str::to_string).collect();
    assert!(!after_remove.contains("node_modules/@types/pkg/added_later.rs"));
}

#[test]
fn end_to_end_text_search_and_open_file_filter_agree_on_exceptions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let keep = write(root, "node_modules/keep_me.rs");
    let drop = write(root, "node_modules/drop_me.rs");
    let normal = write(root, "normal.rs");

    let files_ex = vec![("node_modules".to_string(), ExcludeValue::Enabled(true))];
    let search_ex = vec![(
        "!node_modules/keep_me.rs".to_string(),
        ExcludeValue::Enabled(true),
    )];
    let options = nv_workspace::search::SearchOptions::new(&files_ex, &search_ex, false);
    let q = TextQuery {
        pattern: "needle_151".into(),
        is_regex: false,
        match_case: true,
        whole_word: false,
    };
    let found = std::sync::Mutex::new(BTreeSet::new());
    nv_workspace::search::search(root, &q, &options, &AtomicBool::new(false), &|f| {
        found.lock().unwrap().insert(
            f.path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/"),
        );
    })
    .unwrap();
    let found = found.into_inner().unwrap();
    assert_eq!(
        found,
        BTreeSet::from([
            "node_modules/keep_me.rs".to_string(),
            "normal.rs".to_string()
        ])
    );

    let filter = PathFilter::new(&options);
    assert!(filter.includes(Some(root), &keep));
    assert!(!filter.includes(Some(root), &drop));
    assert!(filter.includes(Some(root), &normal));
}

#[test]
fn exclude_globs_ignore_case_except_on_linux() {
    let ex = ExcludeSet::new(&[
        ("**/Build".to_string(), ExcludeValue::Enabled(true)),
        ("!**/Build/Keep.rs".to_string(), ExcludeValue::Enabled(true)),
    ]);
    let ignores = !cfg!(target_os = "linux");
    assert_eq!(ex.is_path_excluded("a/build", &|_| false), ignores);
    assert_eq!(ex.is_excepted("a/build/keep.rs"), ignores);
}

/// VS Code runs its search a second time without ignore files for what the exceptions name
/// (`folderTraversal`, `provideTextSearchResultsWithRgOptions`: `--no-ignore`).
#[test]
fn an_exception_brings_back_a_file_that_gitignore_hides() {
    for exception in ["!node_modules/kept", "!**/kept"] {
        for excluded in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            std::fs::write(root.join(".gitignore"), "node_modules\n*.out\n").unwrap();
            write(root, "node_modules/kept/index.js");
            write(root, "node_modules/other/index.js");
            write(root, "src/main.rs");
            write(root, "src/made.out");
            let patterns = [
                ("node_modules".to_string(), ExcludeValue::Enabled(excluded)),
                (exception.to_string(), ExcludeValue::Enabled(true)),
            ];
            let want = BTreeSet::from([
                "node_modules/kept/index.js".to_string(),
                "src/main.rs".to_string(),
            ]);

            let never = AtomicBool::new(false);
            let mut index = FileIndex::build(root, ExcludeSet::new(&patterns), true, &never);
            let files = |index: &FileIndex| -> BTreeSet<String> {
                index
                    .files()
                    .filter(|f| *f != ".gitignore")
                    .map(str::to_string)
                    .collect()
            };
            assert_eq!(files(&index), want, "index: {exception}, {excluded}");

            // The watcher follows the same rules, for a file and for a new folder.
            let changed = [
                write(root, "node_modules/kept/deep/new.js"),
                write(root, "node_modules/other/new.js"),
                write(root, "src/new.out"),
            ];
            index.apply_changes(&changed);
            index.apply_changes(&[root.join("node_modules")]);
            let mut after = want.clone();
            after.insert("node_modules/kept/deep/new.js".into());
            assert_eq!(files(&index), after, "watcher: {exception}, {excluded}");

            let options = nv_workspace::search::SearchOptions::new(&patterns, &[], true);
            let q = TextQuery {
                pattern: "needle_151".into(),
                is_regex: false,
                match_case: true,
                whole_word: false,
            };
            let found = std::sync::Mutex::new(Vec::new());
            nv_workspace::search::search(root, &q, &options, &never, &|f| {
                let rel = f.path.strip_prefix(root).unwrap();
                found
                    .lock()
                    .unwrap()
                    .push(rel.to_string_lossy().into_owned());
            })
            .unwrap();
            let mut found = found.into_inner().unwrap();
            found.sort();
            // Each file once.
            assert_eq!(
                found,
                Vec::from_iter(after),
                "search: {exception}, {excluded}"
            );
        }
    }
}
