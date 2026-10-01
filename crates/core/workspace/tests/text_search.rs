//! Workspace text search (the Search view) and replace, with VS Code's query semantics.
#![allow(clippy::single_range_in_vec_init)] // expected match lists
use nv_settings::Settings;
use nv_workspace::search::{
    FileResult, LineMatch, SearchError, SearchOptions, TextQuery, compile, expand_glob_list,
    replace_in_text, search, search_text,
};
use std::{
    path::Path,
    sync::{Mutex, atomic::AtomicBool},
};

/// Replace every match in the file at `path` on disk, as Replace All writes it: the file's
/// encoding and line endings are kept. Returns the number of replacements.
fn replace_in_file(
    path: &Path,
    re: &nv_workspace::search::TextPattern,
    replacement: &str,
    is_regex: bool,
) -> Result<usize, SearchError> {
    let loaded = nv_fs::load(path).map_err(|e| SearchError::Io(e.to_string()))?;
    let (text, count) = replace_in_text(&loaded.rope.to_string(), re, replacement, is_regex)?;
    if count > 0 {
        nv_fs::save(path, &nv_text::Rope::from_str(&text), &loaded.meta)
            .map_err(|e| SearchError::Io(e.to_string()))?;
    }
    Ok(count)
}

fn q(pattern: &str) -> TextQuery {
    TextQuery {
        pattern: pattern.into(),
        is_regex: false,
        match_case: false,
        whole_word: false,
    }
}

fn ranges(text: &str, query: &TextQuery) -> Vec<(u32, Vec<std::ops::Range<usize>>)> {
    let re = compile(query).unwrap();
    search_text(text, &re, 1000)
        .unwrap()
        .into_iter()
        .map(|m| (m.line, m.ranges))
        .collect()
}

#[test]
fn literal_search_is_case_insensitive_by_default() {
    let text = "Foo foo\nbar FOO\n";
    assert_eq!(
        ranges(text, &q("foo")),
        [(0, vec![0..3, 4..7]), (1, vec![4..7])]
    );
    let cs = TextQuery {
        match_case: true,
        ..q("foo")
    };
    assert_eq!(ranges(text, &cs), [(0, vec![4..7])]);
    // Regex metacharacters are literal unless the regex toggle is on.
    assert_eq!(ranges("a.b axb", &q("a.b")), [(0, vec![0..3])]);
}

#[test]
fn whole_word_wraps_word_characters_in_boundaries_like_create_reg_exp() {
    let ww = |p: &str| TextQuery {
        whole_word: true,
        ..q(p)
    };
    assert_eq!(
        ranges("foo foobar barfoo foo_x", &ww("foo")),
        [(0, vec![0..3])]
    );
    // A pattern starting with a non-word char gets no leading \b.
    assert_eq!(ranges("x-y -y", &ww("-y")), [(0, vec![1..3, 4..6])]);
}

#[test]
fn regex_search_with_line_anchors_and_crlf() {
    let re = |p: &str| TextQuery {
        is_regex: true,
        ..q(p)
    };
    let text = "fn a()\r\n  fn b()\r\nfn c()";
    assert_eq!(
        ranges(text, &re("^fn \\w")),
        [(0, vec![0..4]), (2, vec![0..4])]
    );
    assert_eq!(
        ranges(text, &re("\\)$")),
        [(0, vec![5..6]), (1, vec![7..8]), (2, vec![5..6])]
    );
    // A match across lines is reported on its first line, clipped to the line's end.
    assert_eq!(ranges("ab\ncd\n", &re("b\\ncd")), [(0, vec![1..2])]);
}

#[test]
fn bad_queries_are_errors_not_panics() {
    assert_eq!(compile(&q("")).unwrap_err(), SearchError::Empty);
    let bad = TextQuery {
        is_regex: true,
        ..q("(unclosed")
    };
    assert!(matches!(compile(&bad), Err(SearchError::Regex(_))));
}

#[test]
fn glob_lists_expand_like_the_query_builder() {
    assert_eq!(
        expand_glob_list("src, *.ts ,./docs/**"),
        ["**/src/**", "**/src", "**/*.ts/**", "**/*.ts", "docs/**"]
    );
    assert_eq!(expand_glob_list("{a,b}/c"), ["**/{a,b}/c/**", "**/{a,b}/c"]);
    assert!(expand_glob_list("  ").is_empty());
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    write(r, "src/main.rs", "fn main() {\n    todo!()\n}\n");
    write(r, "src/lib.rs", "// TODO: docs\npub fn f() {}\n");
    write(r, "docs/guide.md", "todo list\n");
    write(r, "target/out.rs", "todo\n");
    write(r, "node_modules/m/index.js", "todo\n");
    write(r, ".gitignore", "target/\n");
    std::fs::write(r.join("bin.dat"), b"todo\0binary").unwrap();
    dir
}

fn run(root: &Path, query: &TextQuery, opts: &SearchOptions) -> (Vec<FileResult>, bool) {
    let found = Mutex::new(Vec::new());
    let never = AtomicBool::new(false);
    let summary = search(root, query, opts, &never, &|f| {
        found.lock().unwrap().push(f)
    })
    .unwrap();
    let mut files = found.into_inner().unwrap();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(summary.files, files.len());
    assert_eq!(
        summary.matches,
        files
            .iter()
            .map(|f| f.matches.iter().map(|m| m.ranges.len()).sum::<usize>())
            .sum::<usize>()
    );
    (files, summary.limit_hit)
}

fn rels(root: &Path, files: &[FileResult]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.path.strip_prefix(root).unwrap().display().to_string())
        .collect()
}

fn defaults() -> SearchOptions {
    let s = Settings::default();
    SearchOptions::new(
        &s.files.exclude,
        &s.search.exclude,
        s.search.use_ignore_files,
    )
}

#[test]
fn workspace_search_honours_excludes_ignore_files_and_skips_binaries() {
    let dir = tree();
    let root = dir.path();
    let (files, limit) = run(root, &q("todo"), &defaults());
    assert!(!limit);
    assert_eq!(
        rels(root, &files),
        ["docs/guide.md", "src/lib.rs", "src/main.rs"]
    );
    let main = files.iter().find(|f| f.path.ends_with("main.rs")).unwrap();
    assert_eq!(
        main.matches,
        [LineMatch {
            line: 1,
            text: "    todo!()".into(),
            ranges: vec![4..8],
            preview_ranges: vec![4..8],
            tails: vec![],
        }]
    );
    // Includes narrow, excludes remove, and the settings toggle brings back ignored files.
    let only_src = SearchOptions {
        includes: expand_glob_list("src"),
        ..defaults()
    };
    assert_eq!(
        rels(root, &run(root, &q("todo"), &only_src).0),
        ["src/lib.rs", "src/main.rs"]
    );
    let no_md = SearchOptions {
        excludes: expand_glob_list("*.md"),
        ..defaults()
    };
    assert_eq!(
        rels(root, &run(root, &q("todo"), &no_md).0),
        ["src/lib.rs", "src/main.rs"]
    );
    let everything = SearchOptions {
        use_exclude_settings_and_ignore_files: false,
        ..defaults()
    };
    assert_eq!(
        rels(root, &run(root, &q("todo"), &everything).0),
        [
            "docs/guide.md",
            "node_modules/m/index.js",
            "src/lib.rs",
            "src/main.rs",
            "target/out.rs"
        ]
    );
}

#[test]
fn the_result_limit_stops_the_search() {
    let dir = tree();
    let opts = SearchOptions {
        max_results: 2,
        ..defaults()
    };
    let (files, limit) = run(dir.path(), &q("todo"), &opts);
    assert!(limit);
    let total: usize = files
        .iter()
        .map(|f| f.matches.iter().map(|m| m.ranges.len()).sum::<usize>())
        .sum();
    assert_eq!(total, 2);
}

#[test]
fn a_cancelled_search_reports_nothing() {
    let dir = tree();
    let cancel = AtomicBool::new(true);
    let summary = search(dir.path(), &q("todo"), &defaults(), &cancel, &|_| {}).unwrap();
    assert_eq!(summary.files, 0);
}

#[test]
fn replacements_expand_groups_and_escapes_in_regex_mode() {
    let re = |p: &str| {
        compile(&TextQuery {
            is_regex: true,
            match_case: true,
            ..q(p)
        })
        .unwrap()
    };
    assert_eq!(
        replace_in_text("a=1, b=2", &re("(\\w)=(\\d)"), "$2:$1", true).unwrap(),
        ("1:a, 2:b".to_string(), 2)
    );
    assert_eq!(
        replace_in_text("ab", &re("b"), "[$&]\\n\\t\\\\", true)
            .unwrap()
            .0,
        "a[b]\n\t\\"
    );
    // $9 without a group 9 stays literal, like VS Code.
    assert_eq!(
        replace_in_text("ab", &re("b"), "$9", true).unwrap().0,
        "a$9"
    );
    // Literal mode: the replacement is taken as is.
    let lit = compile(&q("a")).unwrap();
    assert_eq!(
        replace_in_text("Aa", &lit, "$1\\n", false).unwrap(),
        ("$1\\n$1\\n".to_string(), 2)
    );
}

#[test]
fn replace_in_file_keeps_crlf_and_the_bom() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("f.txt");
    std::fs::write(&p, b"\xEF\xBB\xBFold one\r\nold two\r\n").unwrap();
    let re = compile(&q("old")).unwrap();
    assert_eq!(replace_in_file(&p, &re, "new", false).unwrap(), 2);
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"\xEF\xBB\xBFnew one\r\nnew two\r\n"
    );
    assert_eq!(replace_in_file(&p, &re, "new", false).unwrap(), 0);
}

#[test]
fn lcut_keeps_the_end_at_a_word_boundary() {
    use nv_workspace::search::lcut;
    assert_eq!(lcut("   short", 26, "…"), "short");
    assert_eq!(
        lcut(
            "let result = compute_something(alpha, beta, gamma) + ",
            26,
            "…"
        ),
        "…compute_something(alpha, beta, gamma) + "
    );
    assert_eq!(
        lcut("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", 26, "…"),
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
}

/// Replace on disk replaces exactly what the search (and the open-buffer edits) show:
/// empty matches are skipped everywhere.
#[test]
fn replace_skips_empty_matches_like_the_search() {
    let re = compile(&TextQuery {
        is_regex: true,
        ..q("\\d*")
    })
    .unwrap();
    assert_eq!(
        search_text("ab12", &re, 100)
            .unwrap()
            .into_iter()
            .map(|m| m.ranges)
            .collect::<Vec<_>>(),
        [vec![2..4]]
    );
    assert_eq!(
        replace_in_text("ab12", &re, "#", true).unwrap(),
        ("ab#".to_string(), 1)
    );
    assert_eq!(
        nv_workspace::search::replacement_edits("ab12", &re, "#", true).unwrap(),
        [(2..4, "#".to_string())]
    );
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("f.txt");
    std::fs::write(&p, "ab12\ncd\n").unwrap();
    assert_eq!(replace_in_file(&p, &re, "#", true).unwrap(), 1);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "ab#\ncd\n");
}

/// A minified line: like VS Code's `TextSearchMatch` (`charsPerLine` 1000), each match
/// gets a window of the line from a fifth of that before it, and distant windows are
/// joined by `⟪ N characters skipped ⟫`. Every match maps into the preview, and ranges
/// stay line-relative so opening a match selects the right text.
#[test]
fn long_lines_give_every_match_its_own_preview_window() {
    use nv_workspace::search::PREVIEW_CHARS_PER_LINE;
    let mut line = "x".repeat(12_000);
    line.push_str("needle");
    line.push_str(&"é".repeat(10_000));
    line.push_str("needle needle\nnext needle\n");
    let re = compile(&q("needle")).unwrap();
    let found = search_text(&line, &re, 100).unwrap();
    assert_eq!(found.len(), 2);
    let m = &found[0];
    assert_eq!(m.ranges, [12_000..12_006, 32_006..32_012, 32_013..32_019]);
    for i in 0..3 {
        assert_eq!(&m.text[m.preview_range(i).unwrap()], "needle", "match {i}");
    }
    let lead = PREVIEW_CHARS_PER_LINE / 5;
    assert!(
        m.text.starts_with(&format!(
            "\u{27ea} {} characters skipped \u{27eb}",
            12_000 - lead
        )),
        "{}",
        &m.text[..40]
    );
    // The é run between the first two matches is skipped too (counted in characters).
    let skipped = (10_000 * 2 - (PREVIEW_CHARS_PER_LINE - 6) - lead) / 2;
    assert!(
        m.text
            .contains(&format!("\u{27ea} {skipped} characters skipped \u{27eb}")),
        "{}",
        m.text
    );
    assert!(m.text.len() < 4 * PREVIEW_CHARS_PER_LINE);
    // A short line is its own preview.
    assert_eq!(found[1].text, "next needle");
    assert_eq!(&found[1].text[found[1].preview_range(0).unwrap()], "needle");
}

/// Many matches on one long line cost one pass over the line, not one per match.
#[test]
fn many_matches_on_a_long_line_are_linear() {
    let line = "ab ".repeat(700_000);
    let re = compile(&q("ab")).unwrap();
    let t = std::time::Instant::now();
    let found = search_text(&line, &re, 20_000).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].ranges.len(), 20_000);
    assert!(
        t.elapsed() < std::time::Duration::from_secs(2),
        "{:?}",
        t.elapsed()
    );
}

/// Files are sniffed for binary content from their first 8 KiB before the rest is read,
/// and files over the size limit are skipped instead of read whole by every worker.
#[test]
fn files_are_sniffed_first_and_huge_files_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let mut long = "x".repeat(20_000);
    long.push_str("\nneedle\n");
    write(r, "long.txt", &long);
    let mut big = "y".repeat(5_000);
    big.push_str(" needle");
    write(r, "big.txt", &big);
    let mut bin = b"needle".to_vec();
    bin.extend([0u8; 16]);
    std::fs::write(r.join("bin.dat"), bin).unwrap();
    let opts = SearchOptions {
        max_file_size: 4_096,
        ..defaults()
    };
    let (files, _) = run(r, &q("needle"), &opts);
    assert_eq!(rels(r, &files), Vec::<String>::new());
    let opts = SearchOptions {
        max_file_size: 1 << 20,
        ..defaults()
    };
    let (files, _) = run(r, &q("needle"), &opts);
    assert_eq!(rels(r, &files), ["big.txt", "long.txt"]);
    assert_eq!(files[1].matches[0].line, 1);
}

/// VS Code `parseSearchPaths`: `./dir` is the folder and everything in it, trailing
/// slashes are trimmed, and a leading `.` segment gets a `*` (`.ts` means `*.ts`).
#[test]
fn search_paths_expand_like_parse_search_paths() {
    assert_eq!(expand_glob_list("./src"), ["src", "src/**"]);
    assert_eq!(expand_glob_list("./src/"), ["src", "src/**"]);
    assert_eq!(expand_glob_list("./src/*.rs"), ["src/*.rs", "src/*.rs/**"]);
    assert_eq!(expand_glob_list("./"), ["**"]);
    assert_eq!(expand_glob_list("src/"), ["**/src/**", "**/src"]);
    assert_eq!(expand_glob_list(".ts"), ["**/*.ts/**", "**/*.ts"]);
    assert_eq!(expand_glob_list("../other"), ["../other"]);
    let dir = tree();
    let root = dir.path();
    // A search path outside the folder only: nothing here is searched (it searched every
    // file when the dropped path left the include list empty).
    let outside = SearchOptions {
        includes: expand_glob_list("../other"),
        ..defaults()
    };
    assert!(run(root, &q("todo"), &outside).0.is_empty());
    let mixed = SearchOptions {
        includes: expand_glob_list("../other, ./src"),
        ..defaults()
    };
    assert_eq!(
        rels(root, &run(root, &q("todo"), &mixed).0),
        ["src/lib.rs", "src/main.rs"]
    );
    for include in ["./src", "src/", "./src/", ".rs"] {
        let opts = SearchOptions {
            includes: expand_glob_list(include),
            ..defaults()
        };
        assert_eq!(
            rels(root, &run(root, &q("todo"), &opts).0),
            ["src/lib.rs", "src/main.rs"],
            "{include}"
        );
    }
}

/// Reaching the limit exactly is not "limit hit": only a further match is.
#[test]
fn an_exact_limit_is_not_reported_as_hit() {
    let dir = tree();
    let root = dir.path();
    for i in 0..50 {
        write(root, &format!("other/f{i}.txt"), "nothing to see\n");
    }
    let opts = SearchOptions {
        max_results: 3,
        ..defaults()
    };
    let (files, limit) = run(root, &q("todo"), &opts);
    assert_eq!(files.len(), 3);
    assert!(!limit);
}

/// One file holding more matches than the limit hits it (the file's search is not cut at
/// exactly the limit, which would read as "all of them").
#[test]
fn one_file_over_the_limit_hits_it() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.txt", "todo todo todo todo\n");
    let opts = SearchOptions {
        max_results: 3,
        ..defaults()
    };
    let (files, limit) = run(dir.path(), &q("todo"), &opts);
    assert!(limit);
    assert_eq!(files[0].matches[0].ranges.len(), 3);
}

/// Look-around and backreferences work in the Search view too (VS Code falls back to
/// PCRE2; here a backtracking engine takes over when `regex` rejects the pattern).
#[test]
fn lookaround_and_backreferences_search_and_replace() {
    let re = |p: &str| {
        compile(&TextQuery {
            is_regex: true,
            match_case: true,
            ..q(p)
        })
        .unwrap()
    };
    let text = "let foo = 1;\nfoobar(foo);\n";
    assert_eq!(
        search_text(text, &re("foo(?!bar)"), 100)
            .unwrap()
            .into_iter()
            .map(|m| (m.line, m.ranges))
            .collect::<Vec<_>>(),
        [(0, vec![4..7]), (1, vec![7..10])]
    );
    assert_eq!(
        replace_in_text("aa bb ab", &re("(\\w)\\1"), "<$1>", true).unwrap(),
        ("<a> <b> ab".to_string(), 2)
    );
    assert!(
        compile(&TextQuery {
            is_regex: true,
            ..q("(?<=a")
        })
        .is_err()
    );
}

/// VS Code runs ripgrep line by line unless the pattern is multi-line
/// (`isMultilineRegexSource`, or a literal with a line break). `\s+$` trims each line's
/// end: over the whole file it also ate the blank lines after it, and CRLF endings.
#[test]
fn regexes_search_and_replace_line_by_line_unless_multiline() {
    let re = |p: &str| {
        compile(&TextQuery {
            is_regex: true,
            ..q(p)
        })
        .unwrap()
    };
    let text = "a  \n\n\t\nb \r\n\r\nc";
    assert_eq!(
        replace_in_text(text, &re(r"\s+$"), "", true).unwrap(),
        ("a\n\n\nb\r\n\r\nc".to_string(), 3)
    );
    assert_eq!(
        search_text(text, &re(r"\s+$"), 100)
            .unwrap()
            .into_iter()
            .map(|m| (m.line, m.ranges))
            .collect::<Vec<_>>(),
        [(0, vec![1..3]), (2, vec![0..1]), (3, vec![1..2])]
    );
    // `.*` stays on its line; `^` and `$` are the line's.
    assert_eq!(
        replace_in_text("ab\ncd\n", &re("^.*$"), "[$&]", true)
            .unwrap()
            .0,
        "[ab]\n[cd]\n"
    );
    // Multi-line patterns see the text whole, with CRLF read as LF.
    assert_eq!(
        replace_in_text("xa\r\nby", &re(r"a\nb"), "-", true).unwrap(),
        ("x-y".to_string(), 1)
    );
    assert_eq!(
        replace_in_text("xa\r\nby", &re(r"a\s+b"), "-", true)
            .unwrap()
            .1,
        0,
        "\\s alone is not multi-line"
    );
    assert_eq!(
        replace_in_text("xa\r\nby", &re(r"a\W+b"), "-", true)
            .unwrap()
            .1,
        1
    );
    assert_eq!(
        replace_in_text("xa\r\nby", &compile(&q("a\nb")).unwrap(), "-", false).unwrap(),
        ("x-y".to_string(), 1)
    );
    assert_eq!(
        search_text("1\r\n2 a\r\nb\r\n", &re(r"a\nb"), 100)
            .unwrap()
            .into_iter()
            .map(|m| (m.line, m.ranges))
            .collect::<Vec<_>>(),
        [(1, vec![2..3])]
    );
    // On disk too.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.txt");
    std::fs::write(&p, "keep  \n\n\nme\n").unwrap();
    assert_eq!(replace_in_file(&p, &re(r"\s+$"), "", true).unwrap(), 1);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "keep\n\n\nme\n");
}

/// A regex that backtracks too much gives up per file with one budget for all its lines:
/// the file is reported (`too_expensive`) instead of silently losing matches, other files
/// are still searched, and replace touches nothing in it. Whole-text (multi-line) searches
/// give up the same way instead of stopping at the first error.
#[test]
fn a_file_whose_regex_gives_up_is_reported_and_left_alone() {
    let re = |p: &str| {
        compile(&TextQuery {
            is_regex: true,
            ..q(p)
        })
        .unwrap()
    };
    let text = format!("{}\n", vec!["a".repeat(40); 200].join("\n"));
    for p in [r"(a|a)*\1b", r"(a|a)*\1b\n"] {
        assert_eq!(
            search_text(&text, &re(p), 100),
            Err(SearchError::TooExpensive),
            "{p}"
        );
        assert_eq!(
            replace_in_text(&text, &re(p), "x", true),
            Err(SearchError::TooExpensive)
        );
    }
    assert_eq!(
        SearchError::TooExpensive.to_string(),
        nv_regex::TOO_EXPENSIVE
    );
    let dir = tree();
    let root = dir.path();
    write(root, "src/aaa.txt", &text);
    write(root, "src/ok.txt", "b\n");
    let t = std::time::Instant::now();
    let found = Mutex::new(Vec::new());
    let summary = search(
        root,
        &TextQuery {
            is_regex: true,
            ..q(r"(a|a)*\1b|^b$")
        },
        &defaults(),
        &AtomicBool::new(false),
        &|f| found.lock().unwrap().push(f),
    )
    .unwrap();
    assert!(
        t.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(summary.too_expensive, 1);
    assert_eq!(rels(root, &found.into_inner().unwrap()), ["src/ok.txt"]);
    let p = root.join("src/aaa.txt");
    assert_eq!(
        replace_in_file(&p, &re(r"(a|a)*\1b"), "x", true),
        Err(SearchError::TooExpensive)
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
}

/// Replace All edits exactly the matches the Search view showed and the user confirmed:
/// a match that is new, has moved or reads differently since the search is left alone.
#[test]
fn only_the_confirmed_matches_are_replaced() {
    let re = compile(&TextQuery {
        is_regex: true,
        ..q("h(a)y")
    })
    .unwrap();
    let shown = search_text("needle hay hay\nhay\n", &re, 100).unwrap();
    // One more match on line 0, one moved on line 1, one past the shown ones.
    let now = "needle hay hay hay\n hay\nhay\n";
    let found = nv_workspace::search::confirmed_captures(now, &re, &shown).unwrap();
    assert_eq!(
        found.iter().map(|m| m.range.clone()).collect::<Vec<_>>(),
        [7..10, 11..14]
    );
    assert_eq!(found[0].groups[1].as_deref(), Some("a"));
    // The same position reading differently is not the match that was shown.
    let words = compile(&TextQuery {
        is_regex: true,
        ..q("\\w+")
    })
    .unwrap();
    let shown = search_text("foo bar\n", &words, 100).unwrap();
    let found = nv_workspace::search::confirmed_captures("foo baz\n", &words, &shown).unwrap();
    assert_eq!(
        found.iter().map(|m| m.range.clone()).collect::<Vec<_>>(),
        [0..3]
    );
}

/// A match that spans lines is confirmed on every line it covers, not only the first
/// one the result row shows: a file whose later lines changed since the search keeps them.
#[test]
fn a_multiline_match_is_confirmed_on_all_its_lines() {
    let re = compile(&TextQuery {
        is_regex: true,
        ..q("key\\n\\w+\\n")
    })
    .unwrap();
    assert!(re.is_multiline());
    let shown = search_text("key\nold\nkey\r\nsame\n", &re, 100).unwrap();
    assert_eq!(shown.len(), 2);
    let now = "key\nnew\nkey\r\nsame\n";
    let found = nv_workspace::search::confirmed_captures(now, &re, &shown).unwrap();
    assert_eq!(
        found.iter().map(|m| m.range.clone()).collect::<Vec<_>>(),
        [8..18]
    );
    let unchanged =
        nv_workspace::search::confirmed_captures("key\nold\nkey\r\nsame\n", &re, &shown).unwrap();
    assert_eq!(unchanged.len(), 2);
}

/// Open editors are searched from their buffers, so the walk never sees them: the same
/// include and exclude rules decide whether they count (VS Code `pathIncludedInQuery`).
#[test]
fn open_files_follow_the_include_and_exclude_rules() {
    use nv_settings::ExcludeValue;
    let root = Path::new("/ws");
    let mut opts = SearchOptions::new(
        &[("**/dist".to_string(), ExcludeValue::Enabled(true))],
        &[("**/node_modules".to_string(), ExcludeValue::Enabled(true))],
        true,
    );
    let filter = |opts: &SearchOptions, p: &str| {
        nv_workspace::search::PathFilter::new(opts).includes(Some(root), Path::new(p))
    };
    assert!(filter(&opts, "/ws/notes.md"));
    assert!(!filter(&opts, "/ws/node_modules/x/a.js"));
    assert!(!filter(&opts, "/ws/app/dist/a.js"));
    opts.use_exclude_settings_and_ignore_files = false;
    assert!(filter(&opts, "/ws/node_modules/x/a.js"));
    opts.includes = expand_glob_list("*.rs");
    assert!(!filter(&opts, "/ws/notes.md"));
    assert!(filter(&opts, "/ws/src/main.rs"));
    opts.includes.clear();
    opts.excludes = expand_glob_list("src");
    assert!(!filter(&opts, "/ws/src/main.rs"));
    assert!(filter(&opts, "/ws/notes.md"));
    // Without a folder the rules apply to the whole path.
    assert!(
        !nv_workspace::search::PathFilter::new(&opts).includes(None, Path::new("/tmp/src/a.rs"))
    );
}

/// The backtracker skips lines too long for it and the summary counts them; a search is
/// cancelled between the lines of a file too, not only between files.
#[test]
fn long_lines_are_skipped_and_counted_and_cancel_stops_inside_a_file() {
    let re = compile(&TextQuery {
        is_regex: true,
        ..q("(?=.*foo)bar")
    })
    .unwrap();
    let text = format!("bar foo\n{}\nfoo bar\n", "a".repeat(200_000));
    let found =
        nv_workspace::search::search_text_until(&text, &re, 100, &AtomicBool::new(false)).unwrap();
    assert_eq!(found.long_lines_skipped, 1);
    assert_eq!(
        found.matches.iter().map(|m| m.line).collect::<Vec<_>>(),
        [0]
    );
    let cancelled =
        nv_workspace::search::search_text_until(&text, &re, 100, &AtomicBool::new(true)).unwrap();
    assert!(cancelled.matches.is_empty());
    // Over a folder.
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "min.js", &text);
    let summary = search(
        dir.path(),
        &TextQuery {
            is_regex: true,
            ..q("(?=.*foo)bar")
        },
        &defaults(),
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert_eq!((summary.matches, summary.long_lines_skipped), (1, 1));
}

/// VS Code `comparePaths`: segment by segment with `compareFileNames` (case-insensitive,
/// numeric), a folder's files before its subfolders.
#[test]
fn result_paths_compare_like_vs_code() {
    use nv_workspace::compare_paths;
    use std::cmp::Ordering::*;
    let c = |a: &str, b: &str| compare_paths(Path::new(a), Path::new(b));
    assert_eq!(c("/w/a.txt", "/w/B.txt"), Less);
    assert_eq!(c("/w/z.txt", "/w/a/b.txt"), Less, "files before folders");
    assert_eq!(
        c("/w/a/b.txt", "/w/B/a.txt"),
        Less,
        "case-insensitive folders"
    );
    assert_eq!(c("/w/f2.txt", "/w/f10.txt"), Less);
    assert_eq!(c("/w/a.txt", "/w/a.txt"), Equal);
}

/// A multi-line backtracking search of a long text of short lines is not run (one call
/// the cancel flag cannot stop): the file is reported as too expensive.
#[test]
fn a_multiline_look_ahead_over_a_long_text_gives_up_and_says_so() {
    let query = TextQuery {
        is_regex: true,
        ..q("(?=.*foo)bar\\n")
    };
    let re = compile(&query).unwrap();
    assert!(re.is_multiline());
    let text = vec!["bar ".repeat(2_250); 50].join("\n");
    let t = std::time::Instant::now();
    assert_eq!(
        nv_workspace::search::search_text_until(&text, &re, 100, &AtomicBool::new(false)),
        Err(SearchError::TooExpensive)
    );
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        t.elapsed()
    );
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "big.txt", &text);
    let summary = search(
        dir.path(),
        &query,
        &defaults(),
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert_eq!((summary.matches, summary.too_expensive), (0, 1));
}
