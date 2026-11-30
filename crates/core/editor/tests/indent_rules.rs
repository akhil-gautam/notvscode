use nv_editor::indent_rules::{
    IndentConfig, IndentPatterns, indent_config, indent_metadata, js_pattern_to_rust,
};

#[test]
fn every_builtin_pattern_compiles_and_the_counts_match_the_bundle() {
    let langs = [
        ("rust", 1, true),
        ("typescript", 11, true),
        ("typescriptreact", 11, true),
        ("javascript", 11, true),
        ("javascriptreact", 11, true),
        ("json", 1, true),
        ("jsonc", 1, true),
        ("markdown", 0, false),
        ("python", 1, false),
        ("toml", 0, false),
        ("html", 2, true),
        ("css", 0, true),
        ("yaml", 0, true),
        ("dockercompose", 0, true),
        ("shellscript", 0, false),
        ("go", 1, true),
        ("c", 2, true),
        ("cpp", 2, true),
        ("java", 7, false),
        ("ruby", 0, true),
        ("xml", 0, false),
    ];
    for (id, expected_on_enter, expected_patterns) in langs {
        let cfg = indent_config(id);
        assert_eq!(cfg.uncompilable(), 0, "{id} had uncompilable patterns");
        assert_eq!(
            cfg.on_enter_len(),
            expected_on_enter,
            "{id} on_enter count mismatch"
        );
        assert_eq!(
            cfg.has_patterns(),
            expected_patterns,
            "{id} has_patterns mismatch"
        );
    }

    let unknown = indent_config("nosuchlang");
    assert_eq!(unknown.uncompilable(), 0);
    assert_eq!(unknown.on_enter_len(), 0);
    assert!(!unknown.has_patterns());
}

#[test]
fn pattern_translation_follows_javascript() {
    assert_eq!(
        js_pattern_to_rust(r"[_:\w][_:\w-.\d]*"),
        r"[_:\w][_:\w\-.\d]*"
    );
    assert_eq!(js_pattern_to_rust(r"a{[^}]*|{+x|}"), r"a\{[^}]*|\{+x|\}");
    assert_eq!(js_pattern_to_rust("a{2}b{1,3}c{2,}"), "a{2}b{1,3}c{2,}");
    assert_eq!(js_pattern_to_rust(r"\)[]?"), r"\)[^\s\S]?");
    assert_eq!(js_pattern_to_rust("[^]"), r"[\s\S]");
    assert_eq!(js_pattern_to_rust(r"[a-z\]-]"), r"[a-z\]-]");
    assert_eq!(js_pattern_to_rust("[a{b-c}]"), "[a{b-c}]");
    assert_eq!(js_pattern_to_rust(""), "");
    let _ = js_pattern_to_rust("(");
}

#[test]
fn indent_metadata_matches_the_bundle_rules() {
    let cases = [
        // rust
        ("rust", "fn f() {", 1),
        ("rust", "}", 2),
        ("rust", "    }", 2),
        ("rust", "} else {", 3),
        ("rust", "foo(", 1),
        ("rust", "let x = 1;", 0),
        // javascript
        ("javascript", "if (a)", 4),
        ("javascript", "} else {", 3),
        ("javascript", "foo(", 1),
        ("javascript", " * doc", 8),
        ("javascript", "const f = () =>", 4),
        ("javascript", "x = 1;", 0),
        // typescript
        ("typescript", "if (a)", 4),
        ("typescript", "} else {", 3),
        ("typescript", " * doc", 8),
        ("typescript", "const f = () =>", 4),
        // json & jsonc (T21-06)
        ("json", r#""a": {"#, 1),
        ("json", "},", 2),
        ("json", r#""a": "{""#, 0),
        ("jsonc", r#""a": {"#, 1),
        ("jsonc", "},", 2),
        // html
        ("html", "<div>", 1),
        ("html", "</div>", 2),
        ("html", "<br>", 0),
        ("html", "<div>text</div>", 0),
        ("html", "<!--", 1),
        ("html", "-->", 2),
        // css
        ("css", "a {", 1),
        ("css", "}", 2),
        ("css", "a { color: red }", 0),
        // yaml & dockercompose (T21-06)
        ("yaml", "key:", 1),
        ("yaml", "key: value", 0),
        ("yaml", "key: {", 1),
        ("yaml", "  }", 2),
        ("dockercompose", "services:", 1),
        ("dockercompose", "  }", 2),
        // go
        ("go", "func main() {", 1),
        ("go", "}", 2),
        ("go", "case 1:", 3),
        ("go", "default:", 3),
        // ruby
        ("ruby", "def f", 1),
        ("ruby", "end", 2),
        ("ruby", "else", 3),
        ("ruby", "foo do |x|", 1),
        ("ruby", "puts 1", 0),
        ("ruby", r#"if x == "a;b""#, 1),
        ("ruby", "  foo = case x", 1),
        // T21-08: recorded deviation with `\4` removed (JS is 0, ours is 1).
        ("ruby", r#"items.each do |x| puts "a;b""#, 1),
        // python & shellscript
        ("python", "def f():", 0),
        ("shellscript", "def f():", 0),
    ];
    for (lang, line, expected) in cases {
        assert_eq!(
            indent_metadata(lang, line),
            expected,
            "lang={lang} line={line:?}"
        );
    }
}

#[test]
fn a_pattern_that_cannot_compile_never_matches() {
    let cfg = IndentConfig::new(
        Some(IndentPatterns {
            increase: Some("("),
            decrease: None,
            indent_next_line: None,
            unindented_line: None,
        }),
        &[],
    );
    assert_eq!(cfg.uncompilable(), 1);
    assert_eq!(cfg.metadata("foo("), 0);
}
