//! The explorer's tree model: VS Code sort order, lazy directories, flattened rows,
//! keyboard navigation, excludes and .gitignore dimming, and refreshing from watcher
//! batches without losing expansion.
use nv_settings::Settings;
use nv_workspace::{
    DirEntryInfo, EntryKind, ExcludeSet, FileTree, GitIgnore, compare_file_names,
    compare_file_names_default, read_dir_entries,
};
use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    PathBuf::from("/ws")
}

fn e(name: &str) -> DirEntryInfo {
    let is_dir = name.ends_with('/');
    DirEntryInfo {
        name: name.trim_end_matches('/').to_string(),
        is_dir,
        is_symlink: false,
        mtime: None,
    }
}

fn entries(names: &[&str]) -> Vec<DirEntryInfo> {
    names.iter().map(|n| e(n)).collect()
}

fn tree() -> FileTree {
    FileTree::new(
        &root(),
        ExcludeSet::default(),
        GitIgnore::new(&root(), false),
        false,
    )
}

/// Rows as an indented listing: "▸ dir", "▾ dir", "  file".
fn listing(t: &FileTree) -> Vec<String> {
    t.rows()
        .iter()
        .map(|r| {
            let mark = match (r.kind, r.expanded) {
                (EntryKind::Dir, true) => "▾ ",
                (EntryKind::Dir, false) => "▸ ",
                (EntryKind::File, _) => "  ",
            };
            format!("{}{mark}{}", "  ".repeat(r.depth), r.name)
        })
        .collect()
}

#[test]
fn names_sort_like_vs_code_explorer() {
    // VS Code 1.139.1 `explorer.sortOrder: "default"` compares with
    // `function Uft(s,o){let e=$Ue.value.collator;...zX(e,s,o)}` where
    // `$Ue=...Collator(void 0,{numeric:!0})` and
    // `function zX(s,o,e){let t=s.compare(o,e);return t!==0?t:o.length!==e.length?o.length<e.length?-1:1:0}`.
    // Expected order from node's Intl with those options.
    let mut names = vec![
        "b.txt",
        "B.md",
        "a10.txt",
        "a2.txt",
        "_private",
        "README.md",
        "readme.md",
        "-dash",
        ".env",
        "Ärger",
        "arger",
        "Arger",
        "a1.txt",
        "ab",
        "a",
        "A",
        "foo1",
        "foo01",
        "foo001",
        "aB",
        "Ab",
        "Readme.md",
        "rEADME.md",
        "é",
        "e",
        "E",
        "É",
        "a.b",
        "a-b",
        "a_b",
        "a b",
    ];
    names.sort_by(|a, b| compare_file_names_default(a, b));
    assert_eq!(
        names,
        [
            "_private",
            "-dash",
            ".env",
            "a",
            "A",
            "a b",
            "a_b",
            "a-b",
            "a.b",
            "a1.txt",
            "a2.txt",
            "a10.txt",
            "ab",
            "aB",
            "Ab",
            "arger",
            "Arger",
            "Ärger",
            "B.md",
            "b.txt",
            "e",
            "E",
            "é",
            "É",
            "foo1",
            "foo01",
            "foo001",
            "readme.md",
            "rEADME.md",
            "Readme.md",
            "README.md"
        ]
    );
    // Lowercase first, then the shorter name; still a total order.
    assert_eq!(compare_file_names_default("a", "A"), Ordering::Less);
    assert_eq!(
        compare_file_names_default("readme.md", "README.md"),
        Ordering::Less
    );
    assert_eq!(compare_file_names_default("foo1", "foo01"), Ordering::Less);
    assert_eq!(compare_file_names_default("x01y1", "x1y01"), Ordering::Less);
    assert_eq!(compare_file_names_default("x", "x"), Ordering::Equal);
    // Quick Open's `compareFileNames` stays case-insensitive with raw-string ties.
    assert_eq!(compare_file_names("a", "A"), "a".cmp("A"));
    assert_eq!(compare_file_names("foo01", "foo1"), Ordering::Less);
}

#[test]
fn folders_come_first_and_directories_load_lazily() {
    let mut t = tree();
    assert!(t.needs_load(&root()));
    t.set_children(
        &root(),
        entries(&["main.rs", "src/", "Cargo.toml", "assets/"]),
    );
    assert_eq!(
        listing(&t),
        ["▸ assets", "▸ src", "  Cargo.toml", "  main.rs"]
    );
    let src = root().join("src");
    assert!(
        t.expand(&src),
        "expanding an unloaded folder asks for a load"
    );
    assert_eq!(listing(&t)[1], "▾ src");
    assert!(t.rows()[1].loading);
    t.set_children(&src, entries(&["lib.rs", "bin/"]));
    assert_eq!(
        listing(&t),
        [
            "▸ assets",
            "▾ src",
            "  ▸ bin",
            "    lib.rs",
            "  Cargo.toml",
            "  main.rs"
        ]
    );
    assert!(!t.rows()[1].loading);
    assert!(!t.expand(&src), "already loaded");
    t.collapse(&src);
    assert_eq!(
        listing(&t),
        ["▸ assets", "▸ src", "  Cargo.toml", "  main.rs"]
    );
    // Collapsed folders keep their children and their own expanded descendants.
    t.expand(&src);
    assert_eq!(listing(&t).len(), 6);
}

#[test]
fn keyboard_navigation_follows_vs_code_lists() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/", "z.txt"]));
    let src = root().join("src");
    t.set_children(&src, entries(&["a.rs", "b.rs"]));
    t.select(&src);
    // Right on a collapsed folder expands it; again moves into it.
    assert_eq!(t.key_right(), None);
    assert!(t.is_expanded(&src));
    t.key_right();
    assert_eq!(t.selected(), Some(src.join("a.rs").as_path()));
    t.key_down();
    assert_eq!(t.selected(), Some(src.join("b.rs").as_path()));
    t.key_down();
    assert_eq!(t.selected(), Some(root().join("z.txt").as_path()));
    t.key_down(); // stays on the last row
    assert_eq!(t.selected(), Some(root().join("z.txt").as_path()));
    t.key_up();
    t.key_up();
    // Left on a file goes to its folder; left on an expanded folder collapses it.
    t.key_left();
    assert_eq!(t.selected(), Some(src.as_path()));
    t.key_left();
    assert!(!t.is_expanded(&src));
    t.key_left(); // top-level folder: nowhere to go
    assert_eq!(t.selected(), Some(src.as_path()));
    t.key_end();
    assert_eq!(t.selected(), Some(root().join("z.txt").as_path()));
    t.key_home();
    assert_eq!(t.selected(), Some(src.as_path()));
}

#[test]
fn right_on_an_unloaded_folder_reports_the_load() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/"]));
    t.select(&root().join("src"));
    assert_eq!(t.key_right(), Some(root().join("src")));
}

#[test]
fn nothing_selected_then_down_selects_the_first_row() {
    let mut t = tree();
    t.set_children(&root(), entries(&["a", "b"]));
    t.key_down();
    assert_eq!(t.selected(), Some(root().join("a").as_path()));
}

#[test]
fn files_exclude_hides_and_gitignore_dims() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path().to_path_buf();
    std::fs::write(r.join(".gitignore"), "target/\n").unwrap();
    let mut t = FileTree::new(
        &r,
        ExcludeSet::new(&Settings::default().files.exclude),
        GitIgnore::new(&r, false),
        false,
    );
    t.set_children(
        &r,
        entries(&[".git/", "target/", "src/", ".gitignore", ".DS_Store"]),
    );
    assert_eq!(listing(&t), ["▸ src", "▸ target", "  .gitignore"]);
    let rows = t.rows();
    assert!(rows.iter().find(|r| r.name == "target").unwrap().ignored);
    assert!(!rows.iter().find(|r| r.name == "src").unwrap().ignored);
    // `explorer.excludeGitIgnore`: ignored entries disappear; excludes can change live.
    t.set_filter(ExcludeSet::default(), GitIgnore::new(&r, false), true);
    assert_eq!(
        listing(&t),
        ["▸ .git", "▸ src", "  .DS_Store", "  .gitignore"]
    );
}

#[test]
fn info_exclude_edits_and_rescans_refresh_the_ignore_rules() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path().to_path_buf();
    std::fs::create_dir_all(r.join(".git/info")).unwrap();
    std::fs::write(r.join(".git/info/exclude"), "").unwrap();
    let mut t = FileTree::new(&r, ExcludeSet::default(), GitIgnore::new(&r, false), false);
    t.set_children(&r, entries(&["secret.txt", "a.txt", "b.txt"]));
    let ignored = |t: &FileTree| -> Vec<String> {
        t.rows()
            .into_iter()
            .filter(|r| r.ignored)
            .map(|r| r.name)
            .collect()
    };
    assert!(ignored(&t).is_empty());
    std::fs::write(r.join(".git/info/exclude"), "secret.txt\n").unwrap();
    t.dirs_to_reload(&[r.join(".git/info/exclude")], false);
    assert_eq!(ignored(&t), ["secret.txt"]);
    // A rescan (the watcher dropped events) drops every cached rule: here a new
    // .gitignore whose event was lost.
    std::fs::write(r.join(".gitignore"), "a.txt\n").unwrap();
    std::fs::write(r.join(".git/info/exclude"), "b.txt\n").unwrap();
    t.dirs_to_reload(&[], true);
    assert_eq!(ignored(&t), ["a.txt", "b.txt"]);
}

#[test]
fn watcher_batches_reload_loaded_parents_and_keep_expansion() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/", "old.txt"]));
    let src = root().join("src");
    t.expand(&src);
    t.set_children(&src, entries(&["deep/", "a.rs"]));
    let deep = src.join("deep");
    t.expand(&deep);
    t.set_children(&deep, entries(&["x.rs"]));
    let unloaded = root().join("never/opened/file");
    let reload = t.dirs_to_reload(
        &[
            src.join("b.rs"),
            src.join("a.rs"),
            root().join("new.txt"),
            unloaded,
        ],
        false,
    );
    assert_eq!(reload, [src.clone(), root()]);
    // The reload drops old.txt and adds new.txt; src stays expanded with its children.
    t.set_children(&root(), entries(&["src/", "new.txt"]));
    t.set_children(&src, entries(&["deep/", "a.rs", "b.rs"]));
    assert_eq!(
        listing(&t),
        [
            "▾ src",
            "  ▾ deep",
            "      x.rs",
            "    a.rs",
            "    b.rs",
            "  new.txt"
        ]
    );
    // A rescan reloads every loaded folder.
    assert_eq!(
        t.dirs_to_reload(&[], true),
        [root(), src.clone(), deep.clone()]
    );
}

#[test]
fn a_deleted_selected_file_moves_the_selection_to_its_parent() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/"]));
    let src = root().join("src");
    t.expand(&src);
    t.set_children(&src, entries(&["a.rs"]));
    t.select(&src.join("a.rs"));
    t.set_children(&src, entries(&[]));
    assert_eq!(t.selected(), Some(src.as_path()));
}

#[test]
fn a_vanished_selection_never_falls_to_the_root() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/", "a.txt"]));
    let src = root().join("src");
    t.expand(&src);
    t.set_children(&src, entries(&["x.rs"]));
    t.select(&root().join("a.txt"));
    t.set_children(&root(), entries(&["src/"]));
    assert_eq!(t.selected(), None);
    // A selection deep inside a folder that vanished from the root, too.
    t.select(&src.join("x.rs"));
    t.set_children(&root(), entries(&[]));
    assert_eq!(t.selected(), None);
    t.select(&root());
    assert_eq!(t.selected(), None, "the root is never selectable");
}

#[test]
fn reveal_expands_ancestors_and_selects() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/"]));
    let file = root().join("src/deep/x.rs");
    // Unloaded ancestors are reported, outermost first.
    assert_eq!(t.reveal(&file), vec![root().join("src")]);
    t.set_children(&root().join("src"), entries(&["deep/"]));
    assert_eq!(t.reveal(&file), vec![root().join("src/deep")]);
    t.set_children(&root().join("src/deep"), entries(&["x.rs"]));
    assert!(t.reveal(&file).is_empty());
    assert_eq!(t.selected(), Some(file.as_path()));
    assert_eq!(listing(&t), ["▾ src", "  ▾ deep", "      x.rs"]);
    // Outside the root: nothing to do.
    assert!(t.reveal(Path::new("/elsewhere/a")).is_empty());
    t.collapse_all();
    assert_eq!(listing(&t), ["▸ src"]);
}

/// A folder that cannot be listed shows empty, like VS Code, and a reveal stops there
/// instead of asking for it again and again; expanding it again, a watcher event inside
/// it or a refresh reads it again.
#[test]
fn a_folder_that_cannot_be_listed_is_not_asked_for_again() {
    let mut t = tree();
    let locked = root().join("locked");
    t.set_children(&root(), entries(&["locked/"]));
    let file = locked.join("f.txt");
    assert_eq!(t.reveal(&file), vec![locked.clone()]);
    t.set_load_failed(&locked);
    assert!(t.reveal(&file).is_empty(), "the reveal gives up");
    assert!(!t.needs_load(&locked));
    assert_eq!(listing(&t), ["▾ locked"]);
    assert!(t.rows().iter().all(|r| !r.loading));
    // Expanding it again tries again.
    t.collapse(&locked);
    assert!(t.expand(&locked));
    // A watcher event inside it reloads it; a successful listing clears the failure.
    assert_eq!(
        t.dirs_to_reload(std::slice::from_ref(&file), false),
        vec![locked.clone()]
    );
    t.set_children(&locked, entries(&["f.txt"]));
    assert!(t.reveal(&file).is_empty());
    assert_eq!(t.selected(), Some(file.as_path()));
    // The root failing to list ends a reveal too.
    let mut t = tree();
    t.set_load_failed(&root());
    assert!(t.reveal(&file).is_empty());
    assert!(t.rows().is_empty());
}

#[test]
fn read_dir_entries_lists_a_real_directory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("f.txt"), "x").unwrap();
    std::os::unix::fs::symlink(dir.path().join("sub"), dir.path().join("link")).unwrap();
    let mut got = read_dir_entries(dir.path()).unwrap();
    got.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(
        got,
        [
            DirEntryInfo {
                name: "f.txt".into(),
                is_dir: false,
                is_symlink: false,
                mtime: None,
            },
            DirEntryInfo {
                name: "link".into(),
                is_dir: true,
                is_symlink: true,
                mtime: None,
            },
            DirEntryInfo {
                name: "sub".into(),
                is_dir: true,
                is_symlink: false,
                mtime: None,
            },
        ]
    );
    assert!(read_dir_entries(&dir.path().join("missing")).is_err());
}

/// After a delete the selection moves to the next visible row outside the deleted entry's
/// subtree, else to the row before it (VS Code's explorer), never into the subtree.
#[test]
fn a_deleted_entry_passes_the_selection_on_outside_its_subtree() {
    let mut t = tree();
    let (a, b) = (root().join("a"), root().join("b.txt"));
    t.set_children(&root(), entries(&["a/", "b.txt"]));
    t.set_children(&a, entries(&["x.txt"]));
    t.expand(&a);
    assert_eq!(listing(&t), ["▾ a", "    x.txt", "  b.txt"]);
    t.select_after_deleting(&a);
    assert_eq!(t.selected(), Some(b.as_path()));
    // The last row: the one before it.
    t.select_after_deleting(&b);
    assert_eq!(t.selected(), Some(a.join("x.txt").as_path()));
    // The only row: nothing.
    let mut t = tree();
    t.set_children(&root(), entries(&["only.txt"]));
    t.select(&root().join("only.txt"));
    t.select_after_deleting(&root().join("only.txt"));
    assert_eq!(t.selected(), None);
}

#[test]
fn loaded_rows_include_collapsed_folders_children() {
    // A tree's find filter runs over every loaded node, collapsed or not.
    let mut t = tree();
    t.set_children(&root(), entries(&["a/", "b/", "z.txt"]));
    t.expand(&root().join("a"));
    t.set_children(&root().join("a"), entries(&["inner.rs"]));
    t.collapse(&root().join("a"));
    t.expand(&root().join("b"));
    let rows: Vec<(String, usize, bool)> = t
        .loaded_rows()
        .into_iter()
        .map(|(r, shown)| (r.name, r.depth, shown))
        .collect();
    let s = |n: &str, d, v| (n.to_string(), d, v);
    assert_eq!(
        rows,
        [
            s("a", 0, true),
            s("inner.rs", 1, false),
            s("b", 0, true),
            s("z.txt", 0, true)
        ]
    );
    let shown: Vec<_> = t
        .loaded_rows()
        .into_iter()
        .filter(|r| r.1)
        .map(|r| r.0)
        .collect();
    assert_eq!(shown, t.rows());
}

/// A folder with 20k entries is listed in linear time: the sibling lookup of a `when`
/// exclude and the "which entries vanished" check are set lookups, not scans of the
/// whole listing per entry.
#[test]
fn listing_a_huge_folder_is_linear() {
    // The lookups a listing and a re-listing of half of it make, for `n` entries.
    let lookups = |n: usize| {
        let s = Settings::default();
        let mut patterns = s.files.exclude.clone();
        patterns.push((
            "**/*.js".into(),
            nv_settings::ExcludeValue::When("$(basename).ts".into()),
        ));
        let mut t = FileTree::new(
            &root(),
            ExcludeSet::new(&patterns),
            GitIgnore::new(&root(), false),
            false,
        );
        let all: Vec<DirEntryInfo> = (0..n).map(|i| e(&format!("f{i}.js"))).collect();
        let half: Vec<DirEntryInfo> = (0..n)
            .filter(|i| i % 2 == 0)
            .map(|i| e(&format!("f{i}.js")))
            .collect();
        let before = nv_workspace::listing_lookup_count();
        t.set_children(&root(), all);
        t.set_children(&root(), half);
        assert_eq!(t.rows().len(), n / 2);
        nv_workspace::listing_lookup_count() - before
    };
    let (small, big) = (lookups(5_000), lookups(20_000));
    // A set lookup per entry for the sibling test and one per old entry: a few per entry.
    assert!(big <= 4 * 20_000, "{big} lookups for 20k entries");
    // Four times the entries, about four times the work (a scan per entry would be 16x).
    assert!(big <= 5 * small, "{small} lookups for 5k, {big} for 20k");
}

/// The visible rows are built once per change of the tree, not per call: a keystroke and a
/// frame both ask for them.
#[test]
fn rows_are_built_once_per_structural_change() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/", "a.rs"]));
    t.set_children(Path::new("/ws/src"), entries(&["lib.rs"]));
    let before = t.row_builds();
    let a = t.rows_shared();
    let b = t.rows_shared();
    assert!(std::rc::Rc::ptr_eq(&a, &b));
    assert_eq!(t.row_builds(), before + 1);
    // Moving the selection changes no row.
    t.key_down();
    t.key_down();
    assert!(std::rc::Rc::ptr_eq(&a, &t.rows_shared()));
    // Expanding does.
    t.expand(Path::new("/ws/src"));
    let c = t.rows_shared();
    assert!(!std::rc::Rc::ptr_eq(&a, &c));
    assert_eq!(c.len(), 3);
    t.collapse(Path::new("/ws/src"));
    assert_eq!(t.rows_shared().len(), 2);
    t.set_children(&root(), entries(&["a.rs"]));
    assert_eq!(t.rows_shared().len(), 1);
}

#[test]
fn an_open_folder_knows_whether_it_shows_children_without_building_rows() {
    let mut t = tree();
    t.set_children(&root(), entries(&["src/", "empty/"]));
    t.set_children(Path::new("/ws/src"), entries(&["lib.rs"]));
    t.set_children(Path::new("/ws/empty"), entries(&[]));
    let (src, empty) = (Path::new("/ws/src"), Path::new("/ws/empty"));
    t.expand(src);
    t.expand(empty);
    let builds = t.row_builds();
    assert!(t.has_visible_children(src));
    assert!(!t.has_visible_children(empty));
    t.collapse(src);
    assert!(!t.has_visible_children(src));
    assert_eq!(t.row_builds(), builds);
}

// ---- explorer.compactFolders and explorer.sortOrder (P7D-T16) ----

use nv_workspace::{Lexicographic, SortOptions, SortOrder};

fn p(rel: &str) -> PathBuf {
    root().join(rel)
}

/// `a/b/c/` chains of single folders, `d/` with a file and `x/` with two folders.
fn chains() -> FileTree {
    let mut t = tree();
    t.set_children(&root(), entries(&["a/", "d/", "x/"]));
    t.set_children(&p("a"), entries(&["b/"]));
    t.set_children(&p("a/b"), entries(&["c/"]));
    t.set_children(&p("a/b/c"), entries(&["leaf.txt"]));
    t.set_children(&p("d"), entries(&["only/", "file.txt"]));
    t.set_children(&p("x"), entries(&["one/", "two/"]));
    t
}

#[test]
fn compact_folders_shows_a_chain_of_single_child_folders_as_one_row() {
    let mut t = chains();
    t.set_compact(true);
    t.expand(&p("a/b/c"));
    let rows = t.rows();
    let a = &rows[0];
    assert_eq!(a.name, "a/b/c");
    assert_eq!(a.path, p("a/b/c"), "the row is the last folder");
    assert_eq!(a.compressed, [p("a"), p("a/b"), p("a/b/c")]);
    assert!(a.expanded);
    // Its children sit one level in; a folder with a file is not compressed.
    assert_eq!(rows[1].name, "leaf.txt");
    assert_eq!(rows[1].depth, 1);
    let d = rows.iter().find(|r| r.name == "d").unwrap();
    assert!(d.compressed.is_empty());
    t.expand(&p("d"));
    assert!(t.rows().iter().any(|r| r.name == "only"));
    // Two child folders: not a chain either.
    let x = t.rows().into_iter().find(|r| r.name == "x").unwrap();
    assert!(x.compressed.is_empty());
}

#[test]
fn compact_false_shows_one_row_per_folder() {
    let mut t = chains();
    t.set_compact(false);
    t.expand(&p("a"));
    t.expand(&p("a/b"));
    let names: Vec<String> = t.rows().iter().map(|r| r.name.clone()).collect();
    assert_eq!(&names[..3], ["a", "b", "c"]);
    assert!(t.rows().iter().all(|r| r.compressed.is_empty()));
}

#[test]
fn a_folder_that_is_not_loaded_is_not_compressed_further() {
    let mut t = tree();
    t.set_compact(true);
    t.set_children(&root(), entries(&["a/"]));
    t.set_children(&p("a"), entries(&["b/"]));
    // `b` has not been read: the chain is `a/b` until it is.
    assert_eq!(t.rows()[0].name, "a/b");
    t.set_children(&p("a/b"), entries(&["c/"]));
    assert_eq!(t.rows()[0].name, "a/b/c");
}

#[test]
fn selecting_a_part_of_a_chain_selects_that_folder_and_moves_with_the_row() {
    let mut t = chains();
    t.set_compact(true);
    t.select(&p("a/b"));
    assert_eq!(t.selected(), Some(p("a/b").as_path()));
    // Down goes to the row after the chain's.
    t.key_down();
    assert_eq!(t.selected(), Some(p("d").as_path()));
    t.select(&p("a/b"));
    t.key_up();
    assert_eq!(
        t.selected(),
        Some(p("a/b/c").as_path()),
        "the first row: nothing above"
    );
}

#[test]
fn set_sort_sorts_the_loaded_folders_again_without_reading() {
    let mut t = tree();
    let mut old = e("old.txt");
    old.mtime = Some(1);
    let mut new = e("new.rs");
    new.mtime = Some(9);
    t.set_children(&root(), vec![old, e("dir/"), new, e("B.md"), e("a.md")]);
    assert_eq!(
        listing(&t),
        ["▸ dir", "  a.md", "  B.md", "  new.rs", "  old.txt"]
    );
    assert!(t.set_sort(SortOptions {
        order: SortOrder::Modified,
        ..SortOptions::default()
    }));
    assert_eq!(
        listing(&t),
        ["▸ dir", "  new.rs", "  old.txt", "  a.md", "  B.md"]
    );
    assert!(!t.set_sort(t.sort_options()), "unchanged: nothing to do");
    assert!(t.set_sort(SortOptions {
        order: SortOrder::Mixed,
        lexicographic: Lexicographic::Upper,
        reverse: true,
    }));
    assert_eq!(
        listing(&t),
        ["  old.txt", "  new.rs", "▸ dir", "  a.md", "  B.md"]
    );
}

#[test]
fn a_listing_with_times_reads_them_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f.txt"), "x").unwrap();
    let plain = nv_workspace::read_dir_entries(dir.path()).unwrap();
    assert_eq!(plain[0].mtime, None);
    let timed = nv_workspace::read_dir_entries_with_times(dir.path()).unwrap();
    assert!(timed[0].mtime.is_some_and(|t| t > 1_000_000_000_000));
}

/// RAM bound: a compact, sorted tree's rows are built when the tree changes and shared
/// after that; a frame clones a reference, it does not walk or sort the tree again.
#[test]
fn compact_and_sorted_rows_are_built_once_per_change() {
    let mut t = chains();
    t.set_compact(true);
    t.expand(&p("a/b/c"));
    let first = t.rows_shared();
    for _ in 0..10 {
        assert!(std::rc::Rc::ptr_eq(&first, &t.rows_shared()));
    }
    // Setting what is already set builds nothing.
    t.set_compact(true);
    assert!(!t.set_sort(t.sort_options()));
    assert!(std::rc::Rc::ptr_eq(&first, &t.rows_shared()));
    // A real change builds once.
    t.set_compact(false);
    let second = t.rows_shared();
    assert!(!std::rc::Rc::ptr_eq(&first, &second));
    assert!(std::rc::Rc::ptr_eq(&second, &t.rows_shared()));
}

/// Excluded entries count as children: `a/` holding `b/` and a hidden `.DS_Store` is not a
/// chain (compression works on the data source's children, before the filter).
#[test]
fn a_folder_whose_other_entries_are_excluded_is_not_compressed() {
    let mut t = FileTree::new(
        &root(),
        ExcludeSet::new(&Settings::default().files.exclude),
        GitIgnore::new(&root(), false),
        false,
    );
    t.set_compact(true);
    t.set_children(&root(), entries(&["a/"]));
    t.set_children(&p("a"), entries(&["b/", ".DS_Store"]));
    t.set_children(&p("a/b"), entries(&["f.txt"]));
    t.expand(&p("a"));
    let rows = t.rows();
    assert_eq!(rows[0].name, "a");
    assert!(rows[0].compressed.is_empty());
    assert_eq!(rows[1].name, "b");
}

#[test]
fn an_expanded_folder_opens_its_single_child_folder_down_the_chain() {
    let mut t = tree();
    t.set_compact(true);
    t.set_children(&root(), entries(&["a/", "x/"]));
    t.expand(&p("a"));
    t.set_children(&p("a"), entries(&["b/"]));
    // `b` is not loaded: it is expanded and has to be read.
    assert_eq!(t.auto_expand_single_child(&p("a")), Some(p("a/b")));
    t.set_children(&p("a/b"), entries(&["c/"]));
    assert_eq!(t.auto_expand_single_child(&p("a/b")), Some(p("a/b/c")));
    t.set_children(&p("a/b/c"), entries(&["f.txt"]));
    assert_eq!(
        t.auto_expand_single_child(&p("a/b/c")),
        None,
        "a file ends it"
    );
    let names: Vec<String> = t.rows().iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["a/b/c", "f.txt", "x"]);
    // Two entries, the root and compact off never auto-expand.
    t.set_children(&p("x"), entries(&["one/", "two/"]));
    t.expand(&p("x"));
    assert_eq!(t.auto_expand_single_child(&p("x")), None);
    t.set_compact(false);
    t.set_children(&p("a/b"), entries(&["c/"]));
    assert_eq!(t.auto_expand_single_child(&p("a/b")), None);
    t.set_compact(true);
    assert_eq!(t.auto_expand_single_child(&root()), None);
}
