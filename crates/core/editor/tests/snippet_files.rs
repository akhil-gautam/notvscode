//! Snippet files, lazy loading (R1), unknown-variable rewrite (T15-15), include/exclude
//! globs (T15-11), kebabcase/snakecase (SV-02), and bounded completion matcher (R3).
use nv_editor::language_config::bracket_config;
use nv_editor::snippet::Snippet;
use nv_editor::snippet_files::{
    FileSnippet, SnippetCompletion, SnippetFileKind, SnippetSet, SnippetSource, parse_snippet_file,
    rewrite_unknown_variables, snippet_completions,
};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

fn js() -> Vec<Arc<FileSnippet>> {
    SnippetSet::builtin().snippets_for("javascript", false)
}

fn comp(
    snippets: &[Arc<FileSnippet>],
    line: &str,
    cursor: usize,
    trigger: Option<char>,
) -> Vec<SnippetCompletion> {
    snippet_completions(
        snippets,
        line,
        cursor,
        trigger,
        "javascript",
        bracket_config("rust"),
    )
}

#[test]
fn parses_the_vscode_format() {
    let src = r#"// a comment
{
  "Log": { "prefix": ["log", "cl"], "body": ["console.log($1);", "$0"], "description": ["a", "b"], "scope": "javascript, typescript ", },
  "Group": { "Nested": { "prefix": "n", "body": "x" } },
  "NoPrefix": { "body": "y" },
  "Tpl": { "prefix": "tpl", "isFileTemplate": true, "body": "t" },
}"#;
    let out = parse_snippet_file(src, &SnippetFileKind::UserGlobal);
    assert_eq!(out.len(), 5);
    assert_eq!(out[0].name, "Log");
    assert_eq!(out[0].prefix, "log");
    assert_eq!(out[0].body, "console.log($1);\n$0");
    assert_eq!(out[0].description, "a\nb");
    assert_eq!(out[0].scopes, vec!["javascript", "typescript"]);
    assert_eq!(out[0].source, SnippetSource::User);
    assert_eq!(out[0].source_label, "Global User Snippet");
    assert_eq!(out[1].name, "Log");
    assert_eq!(out[1].prefix, "cl");
    assert_eq!(out[2].name, "Nested");
    assert_eq!(out[2].prefix, "n");
    assert_eq!(out[2].body, "x");
    assert!(out[2].scopes.is_empty());
    assert_eq!(out[3].name, "NoPrefix");
    assert_eq!(out[3].prefix, "");
    assert_eq!(out[4].name, "Tpl");
    assert!(out[4].is_file_template);
}

#[test]
fn bad_entries_are_skipped_and_the_rest_load() {
    let src = r#"{"a": null, "b": 5, "c": "text", "d": {"prefix": "ok", "body": "b"}, "e": {"prefix": "x", "body": ["a", 1]}, "f": {"prefix": "y", "body": {"k": 1}}}"#;
    let out = parse_snippet_file(src, &SnippetFileKind::UserGlobal);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].name, "d");

    assert!(parse_snippet_file("{ not json", &SnippetFileKind::UserGlobal).is_empty());
    assert!(parse_snippet_file("[1,2]", &SnippetFileKind::UserGlobal).is_empty());
    assert!(parse_snippet_file("", &SnippetFileKind::UserGlobal).is_empty());

    let bom = "\u{feff}{\"Ok\": {\"prefix\": \"o\", \"body\": \"b\"}}";
    assert_eq!(
        parse_snippet_file(bom, &SnippetFileKind::UserGlobal).len(),
        1
    );
}

#[test]
fn source_labels() {
    let src = r#"{"S": {"prefix": "s", "body": "b"}}"#;
    let u = parse_snippet_file(
        src,
        &SnippetFileKind::UserLanguage {
            language: "rust".into(),
        },
    );
    assert_eq!(u[0].source, SnippetSource::User);
    assert_eq!(u[0].source_label, "User Snippet");
    assert_eq!(u[0].scopes, vec!["rust"]);

    let w = parse_snippet_file(src, &SnippetFileKind::Workspace);
    assert_eq!(w[0].source, SnippetSource::Workspace);
    assert_eq!(w[0].source_label, "Workspace Snippet");

    let b = parse_snippet_file(
        src,
        &SnippetFileKind::Builtin {
            scopes: &["c"],
            display_name: "C/C++ Language Basics",
        },
    );
    assert_eq!(b[0].source, SnippetSource::Extension);
    assert_eq!(b[0].source_label, "C/C++ Language Basics");
}

#[test]
fn scope_and_file_selection() {
    let mut set = SnippetSet::builtin();
    set.set_file(
        "rust.json",
        SnippetFileKind::UserLanguage {
            language: "rust".into(),
        },
        r#"{"R": {"prefix": "r", "body": "r"}}"#,
    );
    set.set_file(
        "g.code-snippets",
        SnippetFileKind::UserGlobal,
        r#"{
            "GAll": {"prefix": "g_all", "body": "a"},
            "GRP": {"prefix": "g_rp", "body": "rp", "scope": "rust,python"},
            "GJS": {"prefix": "g_js", "body": "js", "scope": "javascript"},
            "GTS": {"prefix": "g_ts", "body": "ts", "scope": "typescript"}
        }"#,
    );
    let prefixes = |lang: &str| -> Vec<String> {
        set.snippets_for(lang, false)
            .into_iter()
            .map(|s| s.prefix.clone())
            .collect()
    };
    let rust = prefixes("rust");
    assert!(rust.contains(&"r".into()));
    assert!(rust.contains(&"g_all".into()));
    assert!(rust.contains(&"g_rp".into()));
    assert_eq!(rust.len(), 3);

    let py = prefixes("python");
    assert!(py.contains(&"g_all".into()));
    assert!(py.contains(&"g_rp".into()));
    assert!(!py.contains(&"r".into()));

    let js_p = prefixes("javascript");
    assert!(js_p.contains(&"g_all".into()));
    assert!(js_p.contains(&"g_js".into()));
    assert_eq!(js_p.len(), 2 + 28);

    let ts_test = prefixes("typescript.test");
    assert_eq!(ts_test.iter().filter(|p| *p == "g_all").count(), 1);
    assert!(!ts_test.contains(&"g_js".into()));
    assert!(ts_test.contains(&"g_ts".into()));
}

#[test]
fn builtin_files_are_embedded_and_loaded_lazily() {
    // R1: SnippetSet::builtin() parses nothing up front.
    let set = SnippetSet::builtin();
    assert_eq!(set.parse_count(), 0);
    assert_eq!(set.snippets_for("rust", false).len(), 0);
    assert_eq!(set.parse_count(), 0);

    // Asking for javascript parses one file; javascriptreact shares it (T15-04).
    let js_snips = set.snippets_for("javascript", false);
    assert_eq!(js_snips.len(), 28);
    assert_eq!(set.parse_count(), 1);
    assert_eq!(set.snippets_for("javascriptreact", false).len(), 28);
    assert_eq!(set.parse_count(), 1);

    assert_eq!(set.snippets_for("c", false).len(), 2);
    assert_eq!(set.snippets_for("cpp", false).len(), 2);
    assert_eq!(set.snippets_for("java", false).len(), 2);
    assert_eq!(set.snippets_for("typescript", false).len(), 33);
    assert_eq!(set.snippets_for("typescriptreact", false).len(), 33);
    assert_eq!(set.snippets_for("markdown", false).len(), 19);
    assert_eq!(set.snippets_for("html", false).len(), 0);
    let html_all = set.snippets_for("html", true);
    assert_eq!(html_all.len(), 1);
    assert_eq!(html_all[0].name, "html doc");
    assert!(html_all[0].is_file_template);
    assert_eq!(html_all[0].prefix, "");

    let log = js_snips.iter().find(|s| s.prefix == "log").unwrap();
    assert_eq!(log.body, "console.log($1);\n$0");
    assert_eq!(log.description, "Log to the console");
    assert_eq!(log.source_label, "JavaScript Language Basics");
    assert!(js_snips.iter().any(|s| s.prefix == "foreach =>"));
    assert!(js_snips.iter().any(|s| s.prefix == "async function"));

    let md = set.snippets_for("markdown", false);
    let math = md.iter().find(|s| s.name == "Insert inline math").unwrap();
    assert_eq!(math.prefix, "inline math");
}

#[test]
fn order_is_source_then_label_then_name() {
    let mut set = SnippetSet::builtin();
    set.set_file(
        "u.code-snippets",
        SnippetFileKind::UserGlobal,
        r#"{"Zed": {"prefix": "z", "body": "z"}}"#,
    );
    set.set_file(
        "w.code-snippets",
        SnippetFileKind::Workspace,
        r#"{"Alpha": {"prefix": "a", "body": "a"}}"#,
    );
    let ts = set.snippets_for("typescript", false);
    assert_eq!(ts[0].name, "Zed");
    assert_eq!(ts[1].name, "Alpha");
    assert_eq!(ts[2].name, "Async Function Expression");
    assert_eq!(ts.last().unwrap().name, "new Promise");
}

#[test]
fn completes_by_subsequence_and_ignores_case() {
    let items = comp(&js(), "lo", 2, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "log");
    assert_eq!(items[0].name, "Log to the console");
    assert_eq!(
        items[0].detail,
        "Log to the console (JavaScript Language Basics)"
    );
    assert_eq!(items[0].sort_text, "z-log");
    assert_eq!(items[0].insert, 0..2);
    assert_eq!(items[0].replace, 0..2);

    assert_eq!(comp(&js(), "LO", 2, None).len(), 1);
    assert!(comp(&js(), "zz", 2, None).is_empty());
    assert_eq!(comp(&js(), "lo", 2, Some('l')).len(), 1);
    assert!(comp(&js(), "lo", 2, Some('z')).is_empty());
}

#[test]
fn replace_covers_the_rest_of_the_prefix() {
    let items = comp(&js(), "log()", 2, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "log");
    assert_eq!(items[0].insert, 0..2);
    assert_eq!(items[0].replace, 0..3);

    assert!(comp(&js(), "lox()", 2, None).is_empty());
}

#[test]
fn prefixes_with_spaces_and_symbols() {
    let items = comp(&js(), "foreach =", 9, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "foreach =>");
    assert_eq!(items[0].insert, 0..9);
    assert_eq!(items[0].replace, 0..9);

    let items = comp(&js(), "  async fu", 10, None);
    let pairs: Vec<(&str, std::ops::Range<usize>)> = items
        .iter()
        .map(|i| (i.label.as_str(), i.insert.clone()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("async arrow function", 2..10),
            ("async function", 2..10),
            ("function", 8..10),
        ]
    );
}

#[test]
fn candidates_start_at_earlier_words_too() {
    let items = comp(&js(), "x = lo", 6, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "log");
    assert_eq!(items[0].insert, 4..6);

    let mut set = SnippetSet::builtin();
    set.set_file(
        "g.code-snippets",
        SnippetFileKind::UserGlobal,
        r#"{"X": {"prefix": "x = log", "body": "x"}}"#,
    );
    let snips = set.snippets_for("javascript", false);
    let items = comp(&snips, "x = lo", 6, None);
    let x = items.iter().find(|i| i.label == "x = log").unwrap();
    assert_eq!(x.insert, 0..6);

    assert!(comp(&js(), "xlo", 3, None).is_empty());

    let labels: Vec<String> = comp(&js(), "a", 1, None)
        .into_iter()
        .map(|i| i.label)
        .collect();
    assert_eq!(
        labels,
        vec![
            "async arrow function",
            "async function",
            "class",
            "forawaitof",
            "foreach =>",
            "setinterval",
            "trycatch",
            "warn",
        ]
    );
}

#[test]
fn auto_closing_pair_is_consumed() {
    let snips: Vec<Arc<FileSnippet>> = parse_snippet_file(
        r#"{"B": {"prefix": "[x]", "body": "[x]"}}"#,
        &SnippetFileKind::UserGlobal,
    )
    .into_iter()
    .map(Arc::new)
    .collect();
    let items = comp(&snips, "[]", 1, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].insert, 0..1);
    assert_eq!(items[0].replace, 0..2);

    let items = comp(&snips, "[]", 0, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].insert, 0..0);
    assert_eq!(items[0].replace, 0..0);
}

#[test]
fn all_snippets_after_whitespace_or_on_an_empty_line() {
    let empty = comp(&js(), "", 0, None);
    assert_eq!(empty.len(), 28);
    assert!(
        empty
            .iter()
            .all(|i| i.insert == (0..0) && i.replace == (0..0))
    );

    let after_ws = comp(&js(), "a ", 2, None);
    assert_eq!(after_ws.len(), 28);
    let ctor = after_ws.iter().find(|i| i.label == "ctor").unwrap();
    assert_eq!(ctor.insert, 2..2);
    assert_eq!(ctor.replace, 2..2);

    assert!(comp(&js(), "a ", 2, Some('.')).is_empty());
}

#[test]
fn multibyte_lines_use_byte_ranges() {
    let items = comp(&js(), "éa lo", 6, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "log");
    assert_eq!(items[0].insert, 4..6);
}

#[test]
fn same_prefix_from_two_files_both_show() {
    let mut set = SnippetSet::builtin();
    set.set_file(
        "u.code-snippets",
        SnippetFileKind::UserGlobal,
        r#"{"A": {"prefix": "log", "body": "a"}}"#,
    );
    set.set_file(
        "w.code-snippets",
        SnippetFileKind::Workspace,
        r#"{"B": {"prefix": "log", "body": "b"}}"#,
    );
    let items = comp(&set.snippets_for("javascript", false), "lo", 2, None);
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|i| i.label == "log"));
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, vec!["A", "B", "Log to the console"]);
    let sorts: Vec<&str> = items.iter().map(|i| i.sort_text.as_str()).collect();
    assert_eq!(sorts, vec!["a-log", "a-log", "z-log"]);
}

#[test]
fn set_file_replaces_and_clear_source_removes() {
    let mut set = SnippetSet::builtin();
    set.set_file(
        "k",
        SnippetFileKind::UserGlobal,
        r#"{"One": {"prefix": "one", "body": "1"}}"#,
    );
    set.set_file(
        "k",
        SnippetFileKind::UserGlobal,
        r#"{"Two": {"prefix": "two", "body": "2"}}"#,
    );
    let rust = set.snippets_for("rust", false);
    assert_eq!(rust.len(), 1);
    assert_eq!(rust[0].prefix, "two");

    set.remove_file("k");
    assert!(set.snippets_for("rust", false).is_empty());

    set.set_file(
        "u",
        SnippetFileKind::UserGlobal,
        r#"{"U": {"prefix": "u", "body": "u"}}"#,
    );
    set.set_file(
        "w",
        SnippetFileKind::Workspace,
        r#"{"W": {"prefix": "w", "body": "w"}}"#,
    );
    set.clear_source(SnippetSource::User);
    let rust = set.snippets_for("rust", false);
    assert_eq!(rust.len(), 1);
    assert_eq!(rust[0].prefix, "w");
    assert_eq!(set.snippets_for("javascript", false).len(), 29);
}

#[test]
fn unknown_variables_become_placeholders() {
    // T15-15: unknown variables without default become placeholders starting after max index.
    assert_eq!(rewrite_unknown_variables("$FOO"), "${1:FOO}");
    assert_eq!(
        rewrite_unknown_variables("$1 $FOO $BAR $FOO"),
        "$1 ${2:FOO} ${3:BAR} ${2:FOO}"
    );
    // Known variables and variables with defaults are left alone.
    assert_eq!(rewrite_unknown_variables("$CURRENT_YEAR"), "$CURRENT_YEAR");
    assert_eq!(rewrite_unknown_variables("${FOO:def}"), "${FOO:def}");

    // Completion body and documentation use the rewritten codeSnippet.
    let snips: Vec<Arc<FileSnippet>> = parse_snippet_file(
        r#"{"U": {"prefix": "uu", "body": "let $MY_VAR = $1;"}}"#,
        &SnippetFileKind::UserGlobal,
    )
    .into_iter()
    .map(Arc::new)
    .collect();
    let items = comp(&snips, "uu", 2, None);
    assert_eq!(items[0].body, "let ${2:MY_VAR} = $1;");
    assert_eq!(items[0].documentation, "let MY_VAR = ;");
}

#[test]
fn rewrite_unknown_variables_matches_to_textmate_string() {
    // I1: known variables stay braced so they do not merge into following identifier text.
    let rewritten = rewrite_unknown_variables("class ${TM_FILENAME_BASE}Spec extends ${Base} {}");
    assert_eq!(
        rewritten,
        r"class ${TM_FILENAME_BASE}Spec extends ${1:Base} {\}"
    );
    let mut parsed = Snippet::parse(&rewritten, false);
    parsed.resolve_variables(&|n| (n == "TM_FILENAME_BASE").then(|| "Foo".into()));
    assert_eq!(parsed.text(), "class FooSpec extends Base {}");

    // I1: `/` in transform regexes is re-escaped as `\/`.
    let slash = rewrite_unknown_variables(r"${TM_DIRECTORY/^.*\/(.*)$/$1/} $X");
    assert_eq!(slash, r"${TM_DIRECTORY/^.*\/(.*)$/${1}/} ${1:X}");
    let mut parsed_slash = Snippet::parse(&slash, false);
    parsed_slash.resolve_variables(&|n| (n == "TM_DIRECTORY").then(|| "/a/b/dir".into()));
    assert_eq!(parsed_slash.text(), "dir X");

    // I1: synthetic placeholder does not carry the unknown variable's transform.
    assert_eq!(
        rewrite_unknown_variables("${X/(.*)/${1:/upcase}/}"),
        "${1:X}"
    );

    // I1: rewrite does not descend into Variable children (default values).
    assert_eq!(
        rewrite_unknown_variables("${TM_FILENAME:$UNKNOWN}"),
        "${TM_FILENAME:$UNKNOWN}"
    );
    assert_eq!(
        rewrite_unknown_variables("${TM_FILENAME:$UNKNOWN} $OTHER"),
        "${TM_FILENAME:${UNKNOWN}} ${1:OTHER}"
    );
}

#[test]
fn rewrite_unknown_variables_numbers_breadth_first() {
    // P7A2-C3-F2: VS Code 1.143.0 `uao` (WB 5542156) walks markers with a BFS queue,
    // so top-level unknown variables are numbered before variables nested in placeholders.
    assert_eq!(
        rewrite_unknown_variables("${1:$TM_FULLNAME} wrote $TM_DATE"),
        "${1:${3:TM_FULLNAME}} wrote ${2:TM_DATE}"
    );
    assert_eq!(
        rewrite_unknown_variables("${1:a ${2:$FOO}} $BAR $FOO"),
        "${1:a ${2:${4:FOO}}} ${3:BAR} ${4:FOO}"
    );
}

#[test]
fn kebabcase_and_snakecase_format_modifiers() {
    // SV-02: kebabcase and snakecase in snippet.rs FormatPart::resolve.
    let mut s = Snippet::parse("${TM_FILENAME_BASE/(.*)/${1:/kebabcase}/}", false);
    s.resolve_variables(&|n| (n == "TM_FILENAME_BASE").then(|| "XMLHttpRequest".into()));
    assert_eq!(s.text(), "xml-http-request");

    let mut s = Snippet::parse("${TM_FILENAME_BASE/(.*)/${1:/snakecase}/}", false);
    s.resolve_variables(&|n| (n == "TM_FILENAME_BASE").then(|| "fooBar baz-qux".into()));
    assert_eq!(s.text(), "foo_bar_baz_qux");
}

#[test]
fn include_and_exclude_globs_filter_by_path() {
    // T15-11: exclude first; glob with `/` matches full path, else basename; case-insensitive.
    let mut set = SnippetSet::builtin();
    set.set_file(
        "g.code-snippets",
        SnippetFileKind::UserGlobal,
        r#"{
            "Tests": {"prefix": "tt", "body": "t", "include": "*.test.js", "exclude": "ignore/*"},
            "Src": {"prefix": "ss", "body": "s", "include": "src/*.js"}
        }"#,
    );
    let get = |p: Option<&str>| -> Vec<String> {
        set.snippets_for_path("rust", p.map(Path::new), false)
            .into_iter()
            .map(|s| s.prefix.clone())
            .collect()
    };
    assert_eq!(get(None), vec!["ss", "tt"]);
    assert_eq!(get(Some("/proj/src/A.TEST.JS")), vec!["ss", "tt"]);
    assert_eq!(get(Some("/proj/ignore/a.test.js")), Vec::<String>::new());
    assert_eq!(get(Some("/proj/other/a.js")), Vec::<String>::new());
}

#[test]
fn matcher_on_three_megabyte_line_is_bounded() {
    // R3: 3 MB line with `lo` at its end completes `log` in under 50 ms.
    let js_snips = js();
    let mut line = "x ".repeat(1_500_000);
    line.push_str("lo");
    let cursor = line.len();
    let t0 = Instant::now();
    let items = comp(&js_snips, &line, cursor, None);
    let elapsed = t0.elapsed();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "log");
    assert_eq!(items[0].insert, cursor - 2..cursor);
    assert!(elapsed.as_millis() < 50, "took {elapsed:?}");
}
