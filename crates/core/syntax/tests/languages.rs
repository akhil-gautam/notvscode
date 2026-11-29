//! The language table: pattern reversal, and per grammar the highlight names and the colours
//! they resolve to in VS Code's default dark themes.
use nv_syntax::{Language, LanguageConfig, LanguageRegistry, SyntaxState, reverse_patterns};
use nv_text::Rope;
use nv_theme::Theme;
use proptest::prelude::*;
use std::{path::Path, sync::Arc};

/// The highlight spans of a text: byte range and vocabulary name. Adjacent tokens with the
/// same name come back as one span (`SyntaxState::highlights` merges them).
struct Spans {
    src: String,
    spans: Vec<(std::ops::Range<usize>, &'static str)>,
}

impl std::fmt::Debug for Spans {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.spans.iter().map(|(r, n)| (&self.src[r.clone()], n)))
            .finish()
    }
}

fn names(src: &str, lang: &str) -> Spans {
    let reg = LanguageRegistry::builtin();
    spans_of(src, reg.by_id(lang).unwrap())
}

fn spans_of(src: &str, lang: Arc<Language>) -> Spans {
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(lang, &rope);
    Spans {
        src: src.to_string(),
        spans: s
            .highlights(0..src.len())
            .into_iter()
            .map(|(r, id)| (r, id.name()))
            .collect(),
    }
}

/// The names covering some whole-token occurrence of `text` (not inside a longer word).
fn names_of<'a>(spans: &'a Spans, text: &'a str) -> impl Iterator<Item = &'static str> + 'a {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphabetic() || c == '_');
    let edge_ok = move |at: usize| {
        let before = spans.src[..at].chars().next_back();
        let after = spans.src[at + text.len()..].chars().next();
        let first = text.chars().next();
        let last = text.chars().next_back();
        !(word(before) && word(first)) && !(word(after) && word(last))
    };
    spans
        .src
        .match_indices(text)
        .filter(move |(at, _)| edge_ok(*at))
        .filter_map(move |(at, _)| {
            spans
                .spans
                .iter()
                .find(|(r, _)| r.start <= at && at + text.len() <= r.end)
                .map(|(_, n)| *n)
        })
}

fn has(spans: &Spans, text: &str, name: &str) -> bool {
    names_of(spans, text).any(|n| n == name)
}

/// Some whole-token occurrence of `text` has a name starting with `prefix`.
#[allow(dead_code)]
fn has_prefix(spans: &Spans, text: &str, prefix: &str) -> bool {
    names_of(spans, text).any(|n| n.starts_with(prefix))
}

/// A VS Code token: its text and foreground in Dark Modern and Dark 2026, as VS Code
/// 1.143.0's own vscode-textmate, onig.wasm, bundled grammar and themes give it (run by
/// notvscode-work/scratch/7a2-c1/tokenize.js over the same source).
type Row = (&'static str, &'static str, &'static str);

/// A token the app colours differently: (text, which occurrence among the rows with that
/// text, the app's Dark Modern and Dark 2026 colours, why). Pinned, so a fix flips it.
type Known = (
    &'static str,
    usize,
    &'static str,
    &'static str,
    &'static str,
);

/// R2: every VS Code token of `src`, in order, must get VS Code's colour in both default dark
/// themes from the app's highlight name at the token's first byte (uncaptured text takes
/// `editor.foreground`), except the `known` deviations, which must keep their app colours.
fn colour_golden(lang: &str, src: &str, rows: &[Row], known: &[Known]) {
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id(lang).unwrap(), &rope);
    let spans = s.highlights(0..src.len());
    let themes = [Theme::dark_modern(), Theme::dark_2026()];
    let colour = |t: &Theme, at: usize| {
        let name = spans
            .iter()
            .find(|(r, _)| r.contains(&at))
            .map(|(_, id)| id.name());
        let fg = name.and_then(|n| t.style_for_capture(n).foreground);
        fg.or_else(|| t.color("editor.foreground"))
            .map(|c| c.to_hex().to_ascii_uppercase())
            .unwrap_or_default()
    };
    let mut cursor = 0;
    let mut seen: Vec<&str> = Vec::new();
    let mut used = vec![false; known.len()];
    let mut bad = Vec::new();
    for &(text, dm, d26) in rows {
        let at = cursor
            + src[cursor..]
                .find(text)
                .unwrap_or_else(|| panic!("{lang}: {text:?} not found after byte {cursor}"));
        cursor = at + text.len();
        let nth = seen.iter().filter(|t| **t == text).count();
        seen.push(text);
        let name = spans
            .iter()
            .find(|(r, _)| r.contains(&at))
            .map_or("-", |(_, id)| id.name());
        let got = (colour(&themes[0], at), colour(&themes[1], at));
        let want = match known.iter().position(|k| k.0 == text && k.1 == nth) {
            Some(k) => {
                used[k] = true;
                (known[k].2, known[k].3)
            }
            None => (dm, d26),
        };
        if got.0 != want.0 || got.1 != want.1 {
            bad.push(format!(
                "{text:?}#{nth} ({name}): app {} {}, want {} {} (VS Code {dm} {d26})",
                got.0, got.1, want.0, want.1
            ));
        }
    }
    for (k, u) in known.iter().zip(&used) {
        assert!(u, "{lang}: known deviation {k:?} matches no row");
    }
    assert!(bad.is_empty(), "{lang} colours:\n{}", bad.join("\n"));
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
        spans_of(src, json_config(query, true)).spans,
        [(0..3, "property")]
    );
    assert_eq!(
        spans_of(src, json_config(query, false)).spans,
        [(0..3, "string")]
    );
}

/// `tree_sitter::Query` leaves `#is?`/`#is-not?` unevaluated (they need a locals query), so
/// a pattern carrying one would match every node of its kind; it is disabled instead.
#[test]
fn a_pattern_with_an_is_not_predicate_is_disabled() {
    let query = || "(string) @string\n((string) @property (#is-not? local))".to_string();
    let src = "\"a\"";
    assert_eq!(
        spans_of(src, json_config(query, true)).spans,
        [(0..3, "string")]
    );
    let is = || "((string) @property (#is? local))\n(string) @string".to_string();
    assert_eq!(
        spans_of(src, json_config(is, false)).spans,
        [(0..3, "string")]
    );
}

const HTML_SRC: &str = "<!DOCTYPE html>\n<div class=\"a\" hidden>hi &amp; <b>x</b><br/></div>\n<!-- c -->\n<p id='q'>t</p>\n";

#[test]
fn html_tokens_get_dark_plus_names() {
    let spans = names(HTML_SRC, "html");
    for (text, name) in [
        ("div", "tag"),
        ("b", "tag"),
        ("class", "attribute"),
        ("hidden", "attribute"),
        ("<", "punctuation.tag"),
        ("</", "punctuation.tag"),
        (">", "punctuation.tag"),
        ("/>", "punctuation.tag"),
        ("<!", "punctuation.tag"),
        ("<!-- c -->", "comment"),
        ("\"a\"", "string"),
        ("&amp;", "constant.character"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
}

#[test]
fn html_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "html",
        HTML_SRC,
        &[
            ("<!", "#808080", "#808080"), // punctuation.definition.tag.begin.html
            ("DOCTYPE", "#569CD6", "#7EE787"), // entity.name.tag.html
            ("html", "#9CDCFE", "#9CDCFE"), // entity.other.attribute-name.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
            ("<", "#808080", "#808080"),  // punctuation.definition.tag.begin.html
            ("div", "#569CD6", "#7EE787"), // entity.name.tag.html
            ("class", "#9CDCFE", "#9CDCFE"), // entity.other.attribute-name.html
            ("=", "#CCCCCC", "#BBBEBF"),  // punctuation.separator.key-value.html
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.html
            ("a", "#CE9178", "#A5D6FF"),  // string.quoted.double.html
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.html
            ("hidden", "#9CDCFE", "#9CDCFE"), // entity.other.attribute-name.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
            ("hi ", "#CCCCCC", "#BBBEBF"), // text.html.basic
            ("&", "#569CD6", "#FF7B72"),  // punctuation.definition.entity.html
            ("amp", "#569CD6", "#FF7B72"), // constant.character.entity.named.amp.html
            (";", "#569CD6", "#FF7B72"),  // punctuation.definition.entity.html
            ("<", "#808080", "#808080"),  // punctuation.definition.tag.begin.html
            ("b", "#569CD6", "#7EE787"),  // entity.name.tag.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
            ("x", "#CCCCCC", "#BBBEBF"),  // text.html.basic
            ("</", "#808080", "#808080"), // punctuation.definition.tag.begin.html
            ("b", "#569CD6", "#7EE787"),  // entity.name.tag.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
            ("<", "#808080", "#808080"),  // punctuation.definition.tag.begin.html
            ("br", "#569CD6", "#7EE787"), // entity.name.tag.html
            ("/>", "#808080", "#808080"), // punctuation.definition.tag.end.html
            ("</", "#808080", "#808080"), // punctuation.definition.tag.begin.html
            ("div", "#569CD6", "#7EE787"), // entity.name.tag.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
            ("<!--", "#6A9955", "#8B949E"), // punctuation.definition.comment.html
            (" c ", "#6A9955", "#8B949E"), // comment.block.html
            ("-->", "#6A9955", "#8B949E"), // punctuation.definition.comment.html
            ("<", "#808080", "#808080"),  // punctuation.definition.tag.begin.html
            ("p", "#569CD6", "#7EE787"),  // entity.name.tag.html
            ("id", "#9CDCFE", "#9CDCFE"), // entity.other.attribute-name.html
            ("=", "#CCCCCC", "#BBBEBF"),  // punctuation.separator.key-value.html
            ("'", "#CE9178", "#A5D6FF"),  // punctuation.definition.string.begin.html
            ("q", "#CE9178", "#A5D6FF"),  // string.quoted.single.html
            ("'", "#CE9178", "#A5D6FF"),  // punctuation.definition.string.end.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
            ("t", "#CCCCCC", "#BBBEBF"),  // text.html.basic
            ("</", "#808080", "#808080"), // punctuation.definition.tag.begin.html
            ("p", "#569CD6", "#7EE787"),  // entity.name.tag.html
            (">", "#808080", "#808080"),  // punctuation.definition.tag.end.html
        ],
        &[],
    );
}

const CSS_SRC: &str = "a.b#c:hover, p > i {\n  color: red;\n  margin: 10px;\n}\n@media (min-width: 600px) { p { } }\n/* c */\n@import url(\"x.css\");\n:root { --main: #fff; }\n.a::before { content: \"x\"; width: calc(100% - 2em) !important; }\n@keyframes spin { from { opacity: 0; } to { opacity: 1.5; } }\n@font-face { font-family: Foo; }\n[type=\"a\"] { display: block; }\n";

#[test]
fn css_tokens_get_dark_plus_names() {
    let spans = names(CSS_SRC, "css");
    for (text, name) in [
        ("a", "selector.tag"),
        ("p", "selector.tag"),
        ("i", "selector.tag"),
        ("b", "selector.class"),
        ("c", "selector.class"),
        ("hover", "selector.class"),
        ("color", "property.name"),
        ("margin", "property.name"),
        ("red", "constant.value"),
        ("px", "number.unit"),
        ("10", "number"),
        ("/* c */", "comment"),
        // VS Code: keyword.control.at-rule.media.css (#C586C0), pre-audit T2-05.
        ("@media", "keyword.control"),
        ("@keyframes", "keyword.control"),
        ("@font-face", "keyword.control"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
}

#[test]
fn css_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "css",
        CSS_SRC,
        &[
            ("a", "#D7BA7D", "#D7BA7D"),           // entity.name.tag.css
            (".", "#D7BA7D", "#D7BA7D"),           // punctuation.definition.entity.css
            ("b", "#D7BA7D", "#D7BA7D"),           // entity.other.attribute-name.class.css
            ("#", "#D7BA7D", "#D7BA7D"),           // punctuation.definition.entity.css
            ("c", "#D7BA7D", "#D7BA7D"),           // entity.other.attribute-name.id.css
            (":", "#D7BA7D", "#D7BA7D"),           // punctuation.definition.entity.css
            ("hover", "#D7BA7D", "#D7BA7D"),       // entity.other.attribute-name.pseudo-class.css
            (",", "#CCCCCC", "#BBBEBF"),           // punctuation.separator.list.comma.css
            ("p", "#D7BA7D", "#D7BA7D"),           // entity.name.tag.css
            (">", "#D4D4D4", "#D4D4D4"),           // keyword.operator.combinator.css
            ("i", "#D7BA7D", "#D7BA7D"),           // entity.name.tag.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("color", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("red", "#CE9178", "#CE9178"), // support.constant.color.w3c-standard-color-name.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("margin", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("10", "#B5CEA8", "#B5CEA8"), // constant.numeric.css
            ("px", "#B5CEA8", "#B5CEA8"), // keyword.other.unit.px.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            ("@", "#C586C0", "#C586C0"), // punctuation.definition.keyword.css
            ("media", "#C586C0", "#C586C0"), // keyword.control.at-rule.media.css
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.begin.bracket.round.css
            ("min-width", "#9CDCFE", "#9CDCFE"), // support.type.property-name.media.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("600", "#B5CEA8", "#B5CEA8"), // constant.numeric.css
            ("px", "#B5CEA8", "#B5CEA8"), // keyword.other.unit.px.css
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.end.bracket.round.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.media.begin.bracket.curly.css
            ("p", "#D7BA7D", "#D7BA7D"), // entity.name.tag.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.media.end.bracket.curly.css
            ("/*", "#6A9955", "#8B949E"), // punctuation.definition.comment.begin.css
            (" c ", "#6A9955", "#8B949E"), // comment.block.css
            ("*/", "#6A9955", "#8B949E"), // punctuation.definition.comment.end.css
            ("@", "#C586C0", "#C586C0"), // punctuation.definition.keyword.css
            ("import", "#C586C0", "#C586C0"), // keyword.control.at-rule.import.css
            ("url", "#DCDCAA", "#DCDCAA"), // support.function.url.css
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.section.function.begin.bracket.round.css
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.css
            ("x.css", "#CE9178", "#A5D6FF"), // string.quoted.double.css
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.css
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.section.function.end.bracket.round.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            (":", "#D7BA7D", "#D7BA7D"), // punctuation.definition.entity.css
            ("root", "#D7BA7D", "#D7BA7D"), // entity.other.attribute-name.pseudo-class.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("--main", "#9CDCFE", "#9CDCFE"), // variable.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("#", "#CE9178", "#CE9178"), // punctuation.definition.constant.css
            ("fff", "#CE9178", "#CE9178"), // constant.other.color.rgb-value.hex.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            (".", "#D7BA7D", "#D7BA7D"), // punctuation.definition.entity.css
            ("a", "#D7BA7D", "#D7BA7D"), // entity.other.attribute-name.class.css
            ("::", "#D7BA7D", "#D7BA7D"), // punctuation.definition.entity.css
            ("before", "#D7BA7D", "#D7BA7D"), // entity.other.attribute-name.pseudo-element.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("content", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.css
            ("x", "#CE9178", "#A5D6FF"), // string.quoted.double.css
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("width", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("calc", "#DCDCAA", "#DCDCAA"), // support.function.calc.css
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.section.function.begin.bracket.round.css
            ("100", "#B5CEA8", "#B5CEA8"), // constant.numeric.css
            ("%", "#B5CEA8", "#B5CEA8"), // keyword.other.unit.percentage.css
            ("-", "#D4D4D4", "#D4D4D4"), // keyword.operator.arithmetic.css
            ("2", "#B5CEA8", "#B5CEA8"), // constant.numeric.css
            ("em", "#B5CEA8", "#B5CEA8"), // keyword.other.unit.em.css
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.section.function.end.bracket.round.css
            ("!important", "#569CD6", "#FF7B72"), // keyword.other.important.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            ("@", "#C586C0", "#C586C0"), // punctuation.definition.keyword.css
            ("keyframes", "#C586C0", "#C586C0"), // keyword.control.at-rule.keyframes.css
            ("spin", "#9CDCFE", "#9CDCFE"), // variable.parameter.keyframe-list.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.keyframes.begin.bracket.curly.css
            ("from", "#CCCCCC", "#79C0FF"), // entity.other.keyframe-offset.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("opacity", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("0", "#B5CEA8", "#B5CEA8"), // constant.numeric.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            ("to", "#CCCCCC", "#79C0FF"), // entity.other.keyframe-offset.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("opacity", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("1.5", "#B5CEA8", "#B5CEA8"), // constant.numeric.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.keyframes.end.bracket.curly.css
            ("@", "#C586C0", "#C586C0"), // punctuation.definition.keyword.css
            ("font-face", "#C586C0", "#C586C0"), // keyword.control.at-rule.font-face.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("font-family", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("Foo", "#CCCCCC", "#BBBEBF"), // meta.property-value.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
            ("[", "#CCCCCC", "#BBBEBF"), // punctuation.definition.entity.begin.bracket.square.css
            ("type", "#9CDCFE", "#9CDCFE"), // entity.other.attribute-name.css
            ("=", "#D4D4D4", "#D4D4D4"), // keyword.operator.pattern.css
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.css
            ("a", "#CE9178", "#A5D6FF"), // string.quoted.double.css
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.css
            ("]", "#CCCCCC", "#BBBEBF"), // punctuation.definition.entity.end.bracket.square.css
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.begin.bracket.curly.css
            ("display", "#9CDCFE", "#9CDCFE"), // support.type.property-name.css
            (":", "#CCCCCC", "#BBBEBF"), // punctuation.separator.key-value.css
            ("block", "#CE9178", "#CE9178"), // support.constant.property-value.css
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.rule.css
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.property-list.end.bracket.curly.css
        ],
        &[(
            "Foo",
            0,
            "#CE9178",
            "#CE9178",
            "VS Code's grammar colours only the CSS value keywords it lists; tree-sitter \
             cannot tell `Foo` from `block`",
        )],
    );
}

#[test]
fn html_and_css_files_resolve_and_report_their_abi() {
    let reg = LanguageRegistry::builtin();
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    for p in ["index.html", "a.htm", "a.xhtml", "t.EJS"] {
        assert_eq!(id(p), Some("html"), "{p}");
    }
    assert_eq!(id("s.css"), Some("css"));
    let abi = |id: &str| reg.by_id(id).unwrap().ts_language().abi_version();
    assert_eq!(abi("html"), 14);
    assert_eq!(abi("css"), 15);
}
