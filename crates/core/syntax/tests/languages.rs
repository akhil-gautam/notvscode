//! The language table: pattern reversal, and per grammar the highlight names and the colours
//! they resolve to in VS Code's default dark themes.
use nv_syntax::{Language, LanguageConfig, LanguageRegistry, SyntaxState, reverse_patterns};
use nv_text::Rope;
use proptest::prelude::*;
use std::sync::Arc;

/// Every highlight span of `src` as (text, vocabulary name).
#[allow(dead_code)]
fn names(src: &str, lang: &str) -> Vec<(String, &'static str)> {
    let reg = LanguageRegistry::builtin();
    spans_of(src, reg.by_id(lang).unwrap())
}

fn spans_of(src: &str, lang: Arc<Language>) -> Vec<(String, &'static str)> {
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(lang, &rope);
    s.highlights(0..src.len())
        .into_iter()
        .map(|(r, id)| (src[r].to_string(), id.name()))
        .collect()
}

#[allow(dead_code)]
fn has(spans: &[(String, &str)], text: &str, name: &str) -> bool {
    spans.iter().any(|(t, n)| t == text && *n == name)
}

#[test]
fn reverse_patterns_reverses_top_level_blocks_and_keeps_each_block_intact() {
    assert_eq!(reverse_patterns("(a) @x\n(b) @y\n"), "(b) @y\n(a) @x\n");
    assert_eq!(
        reverse_patterns("(a\n  (b) @in) @out\n\n(c) @z\n"),
        "(c) @z\n(a\n  (b) @in) @out\n"
    );
    // Brackets in strings and comments do not count; the comment above `(b)` goes with it.
    assert_eq!(
        reverse_patterns("(a \"(\") @p\n; ) tail\n(b) @q\n"),
        "; ) tail\n(b) @q\n(a \"(\") @p\n"
    );
    // An escaped quote does not end the string.
    assert_eq!(
        reverse_patterns("(x \"a\\\"(\") @s\n(y) @t\n"),
        "(y) @t\n(x \"a\\\"(\") @s\n"
    );
    assert_eq!(
        reverse_patterns("[\"a\" \"b\"] @k\n\"c\" @d\n"),
        "\"c\" @d\n[\"a\" \"b\"] @k\n"
    );
    // A capture on the next line belongs to the pattern above it.
    assert_eq!(
        reverse_patterns("(a)\n  @cap\n(b) @y\n"),
        "(b) @y\n(a)\n  @cap\n"
    );
    assert_eq!(reverse_patterns(""), "");
    assert_eq!(reverse_patterns("; only a comment\n"), "");
    assert!(reverse_patterns("(a (b)").contains("(a (b)"));
}

#[test]
fn reversing_a_real_query_keeps_pattern_and_capture_counts() {
    let reg = LanguageRegistry::builtin();
    for id in ["rust", "python", "javascript", "typescript"] {
        let lang = reg.by_id(id).unwrap();
        let text = (lang.config.highlights)();
        let ts = lang.ts_language();
        let fwd = tree_sitter::Query::new(&ts, &text).unwrap();
        let rev = tree_sitter::Query::new(&ts, &reverse_patterns(&text))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(fwd.pattern_count(), rev.pattern_count(), "{id}");
        fn sorted(q: &tree_sitter::Query) -> Vec<&str> {
            let mut v = q.capture_names().to_vec();
            v.sort_unstable();
            v
        }
        assert_eq!(sorted(&fwd), sorted(&rev), "{id}");
    }
}

proptest! {
    #[test]
    fn any_text_reverses_without_panicking(src in "[()\\[\\]\";@?*+ \n#abc\\\\]{0,200}") {
        let out = reverse_patterns(&src);
        prop_assert!(out.len() <= 2 * src.len() + 1);
    }
}

fn json_config(highlights: fn() -> String, last_pattern_wins: bool) -> Arc<Language> {
    Arc::new(Language::new(LanguageConfig {
        id: "t",
        name: "T",
        extensions: &[],
        filenames: &[],
        line_comment: None,
        grammar: || tree_sitter_json::LANGUAGE.into(),
        highlights,
        block_comment: None,
        last_pattern_wins,
    }))
}

#[test]
fn last_pattern_wins_reverses_the_query_once() {
    let query = || "(string) @string\n(string) @property".to_string();
    let src = "\"a\"";
    assert_eq!(
        spans_of(src, json_config(query, true)),
        [("\"a\"".to_string(), "property")]
    );
    assert_eq!(
        spans_of(src, json_config(query, false)),
        [("\"a\"".to_string(), "string")]
    );
}

/// `tree_sitter::Query` leaves `#is?`/`#is-not?` unevaluated (they need a locals query), so
/// a pattern carrying one would match every node of its kind; it is disabled instead.
#[test]
fn a_pattern_with_an_is_not_predicate_is_disabled() {
    let query = || "(string) @string\n((string) @property (#is-not? local))".to_string();
    let src = "\"a\"";
    assert_eq!(
        spans_of(src, json_config(query, true)),
        [("\"a\"".to_string(), "string")]
    );
    let is = || "((string) @property (#is? local))\n(string) @string".to_string();
    assert_eq!(
        spans_of(src, json_config(is, false)),
        [("\"a\"".to_string(), "string")]
    );
}
