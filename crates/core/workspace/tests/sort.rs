//! The explorer's sort orders (`explorer.sortOrder`, `explorer.sortOrderLexicographicOptions`,
//! `explorer.sortOrderReverse`): the bundle's `V4e.compare` and its name comparators.
use nv_workspace::{Lexicographic, SortKey, SortOptions, SortOrder, compare_entries};

type Entry = (&'static str, bool, Option<i64>);

fn dir(name: &'static str) -> Entry {
    (name, true, None)
}
fn file(name: &'static str) -> Entry {
    (name, false, None)
}
fn at(name: &'static str, mtime: i64) -> Entry {
    (name, false, Some(mtime))
}

fn sorted(entries: &[Entry], options: SortOptions) -> Vec<&'static str> {
    let mut v = entries.to_vec();
    v.sort_by(|a, b| {
        compare_entries(
            SortKey {
                name: a.0,
                is_dir: a.1,
                mtime: a.2,
            },
            SortKey {
                name: b.0,
                is_dir: b.1,
                mtime: b.2,
            },
            options,
        )
    });
    v.into_iter().map(|e| e.0).collect()
}

fn with(order: SortOrder) -> SortOptions {
    SortOptions {
        order,
        ..SortOptions::default()
    }
}

#[test]
fn default_puts_folders_first_then_names_naturally() {
    let entries = [
        file("b.txt"),
        dir("zed"),
        file("a10.txt"),
        file("a2.txt"),
        dir("Alpha"),
    ];
    assert_eq!(
        sorted(&entries, SortOptions::default()),
        ["Alpha", "zed", "a2.txt", "a10.txt", "b.txt"]
    );
}

#[test]
fn mixed_interleaves_files_and_folders() {
    let entries = [file("b.txt"), dir("c"), file("a.txt"), dir("a2")];
    assert_eq!(
        sorted(&entries, with(SortOrder::Mixed)),
        ["a.txt", "a2", "b.txt", "c"]
    );
}

#[test]
fn files_first() {
    let entries = [dir("a"), file("z.txt"), dir("b"), file("y.txt")];
    assert_eq!(
        sorted(&entries, with(SortOrder::FilesFirst)),
        ["y.txt", "z.txt", "a", "b"]
    );
}

#[test]
fn folders_nests_files_is_default_without_file_nesting() {
    let entries = [file("b"), dir("c"), file("a"), dir("d")];
    assert_eq!(
        sorted(&entries, with(SortOrder::FoldersNestsFiles)),
        sorted(&entries, SortOptions::default())
    );
}

#[test]
fn type_orders_by_extension_then_name_with_folders_first() {
    let entries = [
        file("b.rs"),
        file("a.txt"),
        file("c.md"),
        file("a.rs"),
        dir("src"),
        file("Makefile"),
        file(".env"),
        file(".eslintrc.json"),
        file(".env.local"),
    ];
    // Folders first (by name); files by extension (none first), then name. A dotfile has no
    // extension, whatever follows its later dots.
    assert_eq!(
        sorted(&entries, with(SortOrder::Type)),
        [
            "src",
            ".env",
            ".env.local",
            ".eslintrc.json",
            "Makefile",
            "c.md",
            "a.rs",
            "b.rs",
            "a.txt"
        ]
    );
}

#[test]
fn modified_is_newest_first_with_name_as_the_tiebreak() {
    let entries = [
        at("old", 1),
        at("new", 9),
        at("same-b", 5),
        at("same-a", 5),
        dir("d"),
        file("unknown"),
    ];
    assert_eq!(
        sorted(&entries, with(SortOrder::Modified)),
        ["d", "new", "same-a", "same-b", "old", "unknown"],
        "folders first, a file without a time last"
    );
}

#[test]
fn reverse_swaps() {
    let entries = [file("b"), dir("z"), file("a"), dir("y")];
    let reversed = SortOptions {
        reverse: true,
        ..SortOptions::default()
    };
    // Everything reversed, folders included: files last-to-first, then folders.
    assert_eq!(sorted(&entries, reversed), ["b", "a", "z", "y"]);
    let mut forward = sorted(&entries, SortOptions::default());
    forward.reverse();
    assert_eq!(sorted(&entries, reversed), forward);
}

#[test]
fn upper_lower_and_unicode_orders() {
    let entries = [file("a"), file("B")];
    let lex = |lexicographic| SortOptions {
        lexicographic,
        ..SortOptions::default()
    };
    assert_eq!(sorted(&entries, lex(Lexicographic::Default)), ["a", "B"]);
    assert_eq!(sorted(&entries, lex(Lexicographic::Upper)), ["B", "a"]);
    assert_eq!(sorted(&entries, lex(Lexicographic::Lower)), ["a", "B"]);
    assert_eq!(sorted(&entries, lex(Lexicographic::Unicode)), ["B", "a"]);
    // Upper puts every capitalised name before the lowercase ones; the rest is the default.
    let more = [file("b"), file("A"), file("a"), file("C")];
    assert_eq!(
        sorted(&more, lex(Lexicographic::Upper)),
        ["A", "C", "a", "b"]
    );
    assert_eq!(
        sorted(&more, lex(Lexicographic::Lower)),
        ["a", "b", "A", "C"]
    );
    assert_eq!(
        sorted(&more, lex(Lexicographic::Unicode)),
        ["A", "C", "a", "b"]
    );
}

#[test]
fn type_with_the_lexicographic_options_compares_extensions_by_them() {
    let entries = [file("x.b"), file("y.A"), file("z.a")];
    let opts = |lexicographic| SortOptions {
        order: SortOrder::Type,
        lexicographic,
        ..SortOptions::default()
    };
    // The default collator ignores case in the extension: `.A` and `.a` tie, names decide.
    assert_eq!(
        sorted(&entries, opts(Lexicographic::Default)),
        ["y.A", "z.a", "x.b"]
    );
    assert_eq!(
        sorted(&entries, opts(Lexicographic::Unicode)),
        ["y.A", "z.a", "x.b"]
    );
}

#[test]
fn the_setting_values_parse() {
    assert_eq!(SortOrder::from_setting("filesFirst"), SortOrder::FilesFirst);
    assert_eq!(SortOrder::from_setting("nonsense"), SortOrder::Default);
    assert_eq!(
        Lexicographic::from_setting("unicode"),
        Lexicographic::Unicode
    );
    assert_eq!(Lexicographic::from_setting(""), Lexicographic::Default);
}

#[test]
fn an_order_is_total_so_a_large_sort_never_panics() {
    // Inconsistent comparators panic in Rust's sort; every option set must be a total order.
    let names: Vec<String> = (0..200)
        .map(|i| match i % 5 {
            0 => format!("f{i}.rs"),
            1 => format!("F{i}.TXT"),
            2 => format!("é{i}"),
            3 => format!(".{i}"),
            _ => format!("{i}"),
        })
        .collect();
    for order in [
        SortOrder::Default,
        SortOrder::Mixed,
        SortOrder::FilesFirst,
        SortOrder::Type,
        SortOrder::Modified,
    ] {
        for lexicographic in [
            Lexicographic::Default,
            Lexicographic::Upper,
            Lexicographic::Lower,
            Lexicographic::Unicode,
        ] {
            let mut v: Vec<(&str, bool, Option<i64>)> = names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    (
                        n.as_str(),
                        i % 7 == 0,
                        (i % 3 != 0).then_some((i % 11) as i64),
                    )
                })
                .collect();
            let options = SortOptions {
                order,
                lexicographic,
                reverse: false,
            };
            v.sort_by(|a, b| {
                compare_entries(
                    SortKey {
                        name: a.0,
                        is_dir: a.1,
                        mtime: a.2,
                    },
                    SortKey {
                        name: b.0,
                        is_dir: b.1,
                        mtime: b.2,
                    },
                    options,
                )
            });
        }
    }
}
