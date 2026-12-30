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

/// Dark 2026 colours the token through an enclosing `meta.block` / `meta.parens` scope
/// (#C9D1D9); a capture carries one scope, not the TextMate scope stack.
const META: &str = "Dark 2026 colours it through an enclosing meta scope";
/// VS Code's TextMate grammar leaves the identifier uncoloured; the tree-sitter query colours
/// it by its node (`variable`, `property`, `constant`, `type`).
const PLAIN: &str = "VS Code leaves this identifier uncoloured; the tree-sitter query colours it";

/// R2: every VS Code token of `src`, in order, must get VS Code's colour in both default dark
/// themes from the app's highlight names over the token's whole byte range: at every
/// non-whitespace character of it (uncaptured text takes `editor.foreground`), so a colour that
/// changes inside a token fails. Whitespace is skipped: a space shows no foreground, and VS Code
/// tokens often carry a trailing space the app leaves uncaptured (`"s "` in C, Go, Java and
/// Ruby). The `known` deviations must keep their app colours the same way.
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
        // The same colours at every other non-whitespace character of the token.
        let split = text.char_indices().skip(1).find_map(|(i, c)| {
            if c.is_whitespace() {
                return None;
            }
            let here = (colour(&themes[0], at + i), colour(&themes[1], at + i));
            (here != got).then_some((i, here))
        });
        if let Some((i, here)) = split {
            bad.push(format!(
                "{text:?}#{nth} ({name}): app {} {} at its first byte, {} {} from byte {i}",
                got.0, got.1, here.0, here.1
            ));
        }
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

/// Review M6: the golden checks a token's whole byte range. `int x` is one row here, but the
/// app colours `int` and `x` differently, which a first-byte check would pass.
#[test]
#[should_panic(expected = "from byte")]
fn the_colour_golden_checks_every_character_of_a_token() {
    colour_golden("c", "int x;\n", &[("int x", "#569CD6", "#FF7B72")], &[]);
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
    for id in [
        "rust",
        "python",
        "javascript",
        "typescript",
        "java",
        "c",
        "cpp",
        "ruby",
    ] {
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
        filename_patterns: &[],
        first_line: None,
        injections: None,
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

const YAML_SRC: &str = "# c\nname: test\nversion: 1.5\nok: true\nnothing: null\nlist:\n  - a\n  - \"b\"\nflow: {k: 1}\nanchors: &x\n  q: *x\nstr: 's'\nblock: |\n  text\n";

#[test]
fn yaml_tokens_get_dark_plus_names() {
    let spans = names(YAML_SRC, "yaml");
    for (text, name) in [
        ("# c", "comment"),
        ("name", "tag"),
        ("version", "tag"),
        ("ok", "tag"),
        ("list", "tag"),
        ("flow", "tag"),
        ("k", "tag"),
        ("test", "string"),
        ("a", "string"),
        ("1.5", "number"),
        ("true", "boolean"),
        ("null", "constant.builtin"),
        ("&", "keyword.control"),
        ("*", "keyword.control"),
        ("|", "keyword.control"),
        ("x", "variable"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
}

#[test]
fn yaml_colours_match_vs_code_in_both_dark_themes() {
    // Dark 2026 colours the dash through its enclosing `meta.block.sequence.yaml` scope
    // (`meta.block` #C9D1D9); a capture carries one scope, not the TextMate scope stack.
    const DASH: &str = "Dark 2026 colours it through the enclosing meta.block scope";
    colour_golden(
        "yaml",
        YAML_SRC,
        &[
            ("#", "#6A9955", "#8B949E"),       // punctuation.definition.comment.yaml
            ("c", "#6A9955", "#8B949E"),       // comment.line.number-sign.yaml
            ("name", "#569CD6", "#7EE787"),    // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("test", "#CE9178", "#A5D6FF"),    // string.unquoted.plain.out.yaml
            ("version", "#569CD6", "#7EE787"), // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("1.5", "#B5CEA8", "#B5CEA8"),     // constant.numeric.float.yaml
            ("ok", "#569CD6", "#7EE787"),      // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("true", "#569CD6", "#569CD6"),    // constant.language.boolean.yaml
            ("nothing", "#569CD6", "#7EE787"), // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("null", "#569CD6", "#569CD6"),    // constant.language.null.yaml
            ("list", "#569CD6", "#7EE787"),    // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("-", "#CCCCCC", "#C9D1D9"),       // punctuation.definition.block.sequence.item.yaml
            ("a", "#CE9178", "#A5D6FF"),       // string.unquoted.plain.out.yaml
            ("-", "#CCCCCC", "#C9D1D9"),       // punctuation.definition.block.sequence.item.yaml
            ("\"", "#CE9178", "#A5D6FF"),      // punctuation.definition.string.begin.yaml
            ("b", "#CE9178", "#A5D6FF"),       // string.quoted.double.yaml
            ("\"", "#CE9178", "#A5D6FF"),      // punctuation.definition.string.end.yaml
            ("flow", "#569CD6", "#7EE787"),    // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("{", "#CCCCCC", "#BBBEBF"),       // punctuation.definition.mapping.begin.yaml
            ("k", "#569CD6", "#7EE787"),       // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("1", "#B5CEA8", "#B5CEA8"),       // constant.numeric.integer.decimal.yaml
            ("}", "#CCCCCC", "#BBBEBF"),       // punctuation.definition.mapping.end.yaml
            ("anchors", "#569CD6", "#7EE787"), // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("&", "#C586C0", "#C586C0"),       // punctuation.definition.anchor.yaml
            ("x", "#9CDCFE", "#C9D1D9"),       // variable.other.anchor.yaml
            ("q", "#569CD6", "#7EE787"),       // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("*", "#C586C0", "#C586C0"),       // punctuation.definition.alias.yaml
            ("x", "#9CDCFE", "#C9D1D9"),       // variable.other.alias.yaml
            ("str", "#569CD6", "#7EE787"),     // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("'", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.begin.yaml
            ("s", "#CE9178", "#A5D6FF"),       // string.quoted.single.yaml
            ("'", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.end.yaml
            ("block", "#569CD6", "#7EE787"),   // entity.name.tag.yaml
            (":", "#CCCCCC", "#BBBEBF"),       // punctuation.separator.map.value.yaml
            ("|", "#C586C0", "#C586C0"),       // keyword.control.flow.block-scalar.literal.yaml
            ("text", "#CE9178", "#A5D6FF"),    // string.unquoted.block.yaml
        ],
        &[
            ("-", 0, "#CCCCCC", "#BBBEBF", DASH),
            ("-", 1, "#CCCCCC", "#BBBEBF", DASH),
        ],
    );
}

const SHELL_SRC: &str = "#!/bin/bash\n# c\nNAME=\"world\"\nfunction greet() {\n  echo \"hello $NAME\" | grep -n 'h' > /dev/null\n}\nif [ -f x ]; then\n  for i in 1 2; do ls -la; done\nfi\nwhile true; do break; done\ncase $1 in a) echo ${NAME} ;; esac\nexport X=1\n";

#[test]
fn shell_tokens_get_dark_plus_names() {
    let spans = names(SHELL_SRC, "shellscript");
    for (text, name) in [
        ("# c", "comment"),
        ("if", "keyword.control"),
        ("then", "keyword.control"),
        ("for", "keyword.control"),
        ("in", "keyword.control"),
        ("done", "keyword.control"),
        ("case", "keyword.control"),
        ("esac", "keyword.control"),
        ("break", "keyword.control"),
        ("function", "keyword"),
        ("export", "keyword.storage.modifier"),
        ("echo", "function.builtin"),
        ("true", "function.builtin"),
        ("grep", "function.command"),
        ("ls", "function.command"),
        ("greet", "function"),
        ("-n", "constant.option"),
        ("-la", "constant.option"),
        ("/dev/null", "string"),
        ("NAME", "variable"),
        ("-f", "operator"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    assert!(
        spans
            .spans
            .iter()
            .any(|(r, n)| *n == "string" && SHELL_SRC[r.clone()].contains("world")),
        "{spans:?}"
    );
    // Every argument, loop value and redirect target, not only the first of a repeated field.
    let src = "cp -r a -v b 2>c\nfor x in p q r; do :; done\ncase y in m|n) ;; esac\n";
    let spans = names(src, "shellscript");
    for (text, name) in [
        ("cp", "function.command"),
        ("-r", "constant.option"),
        ("-v", "constant.option"),
        ("a", "string"),
        ("b", "string"),
        ("c", "string"),
        ("p", "string"),
        ("q", "string"),
        ("r", "string"),
        ("m", "string.special"),
        ("n", "string.special"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
}

#[test]
fn shell_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "shellscript",
        SHELL_SRC,
        &[
            ("#!", "#6A9955", "#8B949E"), // punctuation.definition.comment.shebang.shell
            ("/bin/bash", "#6A9955", "#8B949E"), // meta.shebang.shell
            ("#", "#6A9955", "#8B949E"),  // punctuation.definition.comment.shell
            ("c", "#6A9955", "#8B949E"),  // comment.line.number-sign.shell
            ("NAME", "#9CDCFE", "#C9D1D9"), // variable.other.assignment.shell
            ("=", "#D4D4D4", "#D4D4D4"),  // keyword.operator.assignment.shell
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.shell
            ("world", "#CE9178", "#A5D6FF"), // string.quoted.double.shell
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.shell
            ("function", "#569CD6", "#FF7B72"), // storage.type.function.shell
            ("greet", "#DCDCAA", "#D2A8FF"), // entity.name.function.shell
            ("(", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.arguments.shell
            (")", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.arguments.shell
            ("{", "#CCCCCC", "#BBBEBF"),  // punctuation.section.function.definition.shell
            ("echo", "#DCDCAA", "#DCDCAA"), // support.function.builtin.shell
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.shell
            ("hello ", "#CE9178", "#A5D6FF"), // string.quoted.double.shell
            ("$", "#9CDCFE", "#C9D1D9"),  // variable.other.normal.shell
            ("NAME", "#9CDCFE", "#C9D1D9"), // variable.other.normal.shell
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.shell
            ("|", "#D4D4D4", "#D4D4D4"),  // keyword.operator.pipe.shell
            ("grep", "#DCDCAA", "#FFA657"), // entity.name.command.shell
            ("-", "#569CD6", "#569CD6"),  // constant.other.option.dash.shell
            ("n", "#569CD6", "#569CD6"),  // constant.other.option
            ("'", "#CE9178", "#A5D6FF"),  // punctuation.definition.string.begin.shell
            ("h", "#CE9178", "#A5D6FF"),  // string.quoted.single.shell
            ("'", "#CE9178", "#A5D6FF"),  // punctuation.definition.string.end.shell
            (">", "#D4D4D4", "#D4D4D4"),  // keyword.operator.redirect.shell
            ("/dev/null", "#CE9178", "#A5D6FF"), // string.unquoted.argument.shell
            ("}", "#CCCCCC", "#BBBEBF"),  // punctuation.section.function.definition.shell
            ("if", "#C586C0", "#C586C0"), // keyword.control.if.shell
            ("[", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.logical-expression.shell
            ("-f", "#D4D4D4", "#D4D4D4"), // keyword.operator.logical.shell
            ("x ", "#CCCCCC", "#BBBEBF"), // meta.scope.logical-expression.shell
            ("]", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.logical-expression.shell
            (";", "#CCCCCC", "#BBBEBF"),  // punctuation.terminator.statement.semicolon.shell
            ("then", "#C586C0", "#C586C0"), // keyword.control.then.shell
            ("for", "#C586C0", "#C586C0"), // keyword.control.for.shell
            ("i", "#9CDCFE", "#C9D1D9"),  // variable.other.for.shell
            ("in", "#C586C0", "#C586C0"), // keyword.control.in.shell
            ("1", "#CE9178", "#A5D6FF"),  // string.unquoted.shell
            ("2", "#CE9178", "#A5D6FF"),  // string.unquoted.shell
            (";", "#CCCCCC", "#BBBEBF"),  // punctuation.terminator.statement.semicolon.shell
            ("do", "#C586C0", "#C586C0"), // keyword.control.do.shell
            ("ls", "#DCDCAA", "#FFA657"), // entity.name.command.shell
            ("-", "#569CD6", "#569CD6"),  // constant.other.option.dash.shell
            ("la", "#569CD6", "#569CD6"), // constant.other.option
            (";", "#CCCCCC", "#BBBEBF"),  // punctuation.terminator.statement.semicolon.shell
            ("done", "#C586C0", "#C586C0"), // keyword.control.done.shell
            ("fi", "#C586C0", "#C586C0"), // keyword.control.fi.shell
            ("while", "#C586C0", "#C586C0"), // keyword.control.shell
            ("true", "#DCDCAA", "#DCDCAA"), // support.function.builtin.shell
            (";", "#CCCCCC", "#BBBEBF"),  // punctuation.terminator.statement.semicolon.shell
            ("do", "#C586C0", "#C586C0"), // keyword.control.do.shell
            ("break", "#C586C0", "#C586C0"), // keyword.control.break.shell
            (";", "#CCCCCC", "#BBBEBF"),  // punctuation.terminator.statement.semicolon.shell
            ("done", "#C586C0", "#C586C0"), // keyword.control.shell
            ("case", "#C586C0", "#C586C0"), // keyword.control.case.shell
            ("$", "#9CDCFE", "#FFA657"),  // variable.parameter.positional.shell
            ("1", "#9CDCFE", "#FFA657"),  // variable.parameter.positional.shell
            ("in", "#C586C0", "#C586C0"), // keyword.control.in.shell
            ("a", "#D16969", "#A5D6FF"),  // string.regexp.unquoted.shell
            (")", "#D4D4D4", "#D4D4D4"),  // keyword.operator.pattern.case.shell
            ("echo", "#DCDCAA", "#DCDCAA"), // support.function.builtin.shell
            ("$", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.variable.shell
            ("{", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.variable.shell
            ("NAME", "#9CDCFE", "#C9D1D9"), // variable.other.normal.shell
            ("}", "#CCCCCC", "#BBBEBF"),  // punctuation.definition.variable.shell
            (";;", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.statement.case.shell
            ("esac", "#C586C0", "#C586C0"), // keyword.control.esac.shell
            ("export", "#569CD6", "#569CD6"), // storage.modifier.export.shell
            ("X", "#9CDCFE", "#C9D1D9"),  // variable.other.assignment.shell
            ("=", "#D4D4D4", "#D4D4D4"),  // keyword.operator.assignment.shell
            ("1", "#B5CEA8", "#B5CEA8"),  // constant.numeric.integer.shell
        ],
        &[],
    );
}

const XML_SRC: &str = "<?xml version=\"1.0\"?>\n<!-- c -->\n<a xmlns:b=\"u\" b:c=\"d\">\n  <b:e f='g'>text &amp; <![CDATA[raw]]></b:e>\n  <empty/>\n</a>\n";

#[test]
fn xml_tokens_get_dark_plus_names() {
    let spans = names(XML_SRC, "xml");
    for (text, name) in [
        ("a", "tag"),
        ("b:e", "tag"),
        ("empty", "tag"),
        ("xml", "tag"),
        ("<", "punctuation.tag"),
        ("</", "punctuation.tag"),
        ("/>", "punctuation.tag"),
        ("<?", "punctuation.tag"),
        ("?>", "punctuation.tag"),
        ("f", "attribute"),
        ("b:c", "attribute"),
        ("version", "attribute"),
        ("<!-- c -->", "comment"),
        ("&amp;", "constant.character"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    for text in [r#""u""#, "1.0", "<![CDATA[raw]]>"] {
        assert!(
            spans
                .spans
                .iter()
                .any(|(r, n)| *n == "string" && XML_SRC[r.clone()].contains(text)),
            "{text}: {spans:?}"
        );
    }
}

#[test]
fn xml_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "xml",
        XML_SRC,
        &[
            ("<?", "#808080", "#808080"),        // punctuation.definition.tag.xml
            ("xml", "#569CD6", "#7EE787"),       // entity.name.tag.xml
            ("version", "#9CDCFE", "#9CDCFE"),   // entity.other.attribute-name.xml
            ("=", "#CCCCCC", "#BBBEBF"),         // meta.tag.preprocessor.xml
            ("\"", "#CE9178", "#A5D6FF"),        // punctuation.definition.string.begin.xml
            ("1.0", "#CE9178", "#A5D6FF"),       // string.quoted.double.xml
            ("\"", "#CE9178", "#A5D6FF"),        // punctuation.definition.string.end.xml
            ("?>", "#808080", "#808080"),        // punctuation.definition.tag.xml
            ("<!--", "#6A9955", "#8B949E"),      // punctuation.definition.comment.xml
            ("c ", "#6A9955", "#8B949E"),        // comment.block.xml
            ("-->", "#6A9955", "#8B949E"),       // punctuation.definition.comment.xml
            ("<", "#808080", "#808080"),         // punctuation.definition.tag.xml
            ("a", "#569CD6", "#7EE787"),         // entity.name.tag.localname.xml
            ("xmlns", "#9CDCFE", "#9CDCFE"),     // entity.other.attribute-name.namespace.xml
            (":", "#9CDCFE", "#9CDCFE"),         // punctuation.separator.namespace.xml
            ("b", "#9CDCFE", "#9CDCFE"),         // entity.other.attribute-name.localname.xml
            ("=", "#CCCCCC", "#BBBEBF"),         // meta.tag.xml
            ("\"", "#CE9178", "#A5D6FF"),        // punctuation.definition.string.begin.xml
            ("u", "#CE9178", "#A5D6FF"),         // string.quoted.double.xml
            ("\"", "#CE9178", "#A5D6FF"),        // punctuation.definition.string.end.xml
            ("b", "#9CDCFE", "#9CDCFE"),         // entity.other.attribute-name.namespace.xml
            (":", "#9CDCFE", "#9CDCFE"),         // punctuation.separator.namespace.xml
            ("c", "#9CDCFE", "#9CDCFE"),         // entity.other.attribute-name.localname.xml
            ("=", "#CCCCCC", "#BBBEBF"),         // meta.tag.xml
            ("\"", "#CE9178", "#A5D6FF"),        // punctuation.definition.string.begin.xml
            ("d", "#CE9178", "#A5D6FF"),         // string.quoted.double.xml
            ("\"", "#CE9178", "#A5D6FF"),        // punctuation.definition.string.end.xml
            (">", "#808080", "#808080"),         // punctuation.definition.tag.xml
            ("<", "#808080", "#808080"),         // punctuation.definition.tag.xml
            ("b", "#569CD6", "#7EE787"),         // entity.name.tag.namespace.xml
            (":", "#569CD6", "#7EE787"),         // punctuation.separator.namespace.xml
            ("e", "#569CD6", "#7EE787"),         // entity.name.tag.localname.xml
            ("f", "#9CDCFE", "#9CDCFE"),         // entity.other.attribute-name.localname.xml
            ("=", "#CCCCCC", "#BBBEBF"),         // meta.tag.xml
            ("'", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.begin.xml
            ("g", "#CE9178", "#A5D6FF"),         // string.quoted.single.xml
            ("'", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.end.xml
            (">", "#808080", "#808080"),         // punctuation.definition.tag.xml
            ("text ", "#CCCCCC", "#BBBEBF"),     // text.xml
            ("&", "#569CD6", "#FF7B72"),         // punctuation.definition.constant.xml
            ("amp", "#569CD6", "#FF7B72"),       // constant.character.entity.xml
            (";", "#569CD6", "#FF7B72"),         // punctuation.definition.constant.xml
            ("<![CDATA[", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.xml
            ("raw", "#CE9178", "#A5D6FF"),       // string.unquoted.cdata.xml
            ("]]>", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.end.xml
            ("</", "#808080", "#808080"),        // punctuation.definition.tag.xml
            ("b", "#569CD6", "#7EE787"),         // entity.name.tag.namespace.xml
            (":", "#569CD6", "#7EE787"),         // punctuation.separator.namespace.xml
            ("e", "#569CD6", "#7EE787"),         // entity.name.tag.localname.xml
            (">", "#808080", "#808080"),         // punctuation.definition.tag.xml
            ("<", "#808080", "#808080"),         // punctuation.definition.tag.xml
            ("empty", "#569CD6", "#7EE787"),     // entity.name.tag.localname.xml
            ("/>", "#808080", "#808080"),        // punctuation.definition.tag.xml
            ("</", "#808080", "#808080"),        // punctuation.definition.tag.xml
            ("a", "#569CD6", "#7EE787"),         // entity.name.tag.localname.xml
            (">", "#808080", "#808080"),         // punctuation.definition.tag.xml
        ],
        &[],
    );
}

#[test]
fn yaml_shell_and_xml_files_resolve_and_report_their_abi() {
    let reg = LanguageRegistry::builtin();
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    for p in ["ci.yml", "a.YAML", "x.yaml-tmLanguage"] {
        assert_eq!(id(p), Some("yaml"), "{p}");
    }
    for p in [
        "deploy.sh",
        ".bashrc",
        "PKGBUILD",
        ".zshrc",
        "my.zsh-theme",
        "a/.Xsession",
        "zshrc",
    ] {
        assert_eq!(id(p), Some("shellscript"), "{p}");
    }
    for p in ["a.svg", "x.csproj.user", "b.xaml", "c.XML"] {
        assert_eq!(id(p), Some("xml"), "{p}");
    }
    // Compose: the yaml extension's filename patterns win over the `.yml` extension.
    for p in [
        "compose.yml",
        "compose.prod.yaml",
        "docker-compose.yml",
        "a/my-docker.compose.x.yaml",
        "COMPOSE.YML",
    ] {
        assert_eq!(id(p), Some("dockercompose"), "{p}");
    }
    for p in ["composer.yml", "x.compose.yml", "docker-compose.json"] {
        assert_ne!(id(p), Some("dockercompose"), "{p}");
    }
    let compose = reg.by_id("dockercompose").unwrap();
    assert_eq!(compose.config.name, "Compose");
    assert_eq!(compose.config.line_comment, Some("#"));
    let abi = |id: &str| reg.by_id(id).unwrap().ts_language().abi_version();
    assert_eq!(abi("yaml"), 14);
    assert_eq!(abi("dockercompose"), 14);
    assert_eq!(abi("shellscript"), 15);
    assert_eq!(abi("xml"), 14);
}

#[test]
fn compose_files_colour_like_yaml() {
    let yaml = names(YAML_SRC, "yaml");
    let compose = names(YAML_SRC, "dockercompose");
    assert_eq!(yaml.spans, compose.spans);
}

const GO_SRC: &str = "package main\n\nimport \"fmt\"\n\n// c\ntype S struct { A int `json:\"a\"` }\n\nfunc (s *S) M(x string) (int, error) {\n\tfmt.Println(\"hi\\n\", 42, 'c', nil, true)\n\tfor i := 0; i < 3; i++ {\n\t\tif x != \"\" { return 1, nil }\n\t}\n\treturn 0, nil\n}\n";

#[test]
fn go_tokens_get_dark_plus_names() {
    let spans = names(GO_SRC, "go");
    for (text, name) in [
        ("// c", "comment"),
        ("package", "keyword"),
        ("func", "keyword"),
        ("struct", "keyword"),
        ("import", "keyword.control"),
        ("for", "keyword.control"),
        ("if", "keyword.control"),
        ("return", "keyword.control"),
        ("42", "number"),
        ("main", "type"),
        ("S", "type"),
        ("int", "type"),
        ("nil", "constant.builtin"),
        ("s", "variable.parameter"),
        ("x", "variable.parameter"),
        ("A", "property"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    assert!(has_prefix(&spans, "Println", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "M", "function"), "{spans:?}");
    assert!(
        spans
            .spans
            .iter()
            .any(|(r, n)| *n == "string" && GO_SRC[r.clone()].contains("hi")),
        "{spans:?}"
    );
    let spans = names(
        "const (\n\tA = iota\n)\ntype I interface { Do() }\nfunc f(xs ...int) { go g(); defer h() }\n",
        "go",
    );
    for (text, name) in [
        ("A", "constant"),
        ("iota", "constant.builtin"),
        ("Do", "function.method"),
        ("xs", "variable.parameter"),
        ("go", "keyword.control"),
        ("defer", "keyword.control"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
}

#[test]
fn go_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "go",
        GO_SRC,
        &[
            ("package", "#569CD6", "#FF7B72"),    // keyword.package.go
            ("main", "#4EC9B0", "#4EC9B0"),       // entity.name.type.package.go
            ("import", "#C586C0", "#C586C0"),     // keyword.control.import.go
            ("\"", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.begin.go
            ("fmt", "#CE9178", "#FFA657"),        // entity.name.import.go
            ("\"", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.end.go
            ("//", "#6A9955", "#8B949E"),         // punctuation.definition.comment.go
            ("c", "#6A9955", "#8B949E"),          // comment.line.double-slash.go
            ("type", "#569CD6", "#FF7B72"),       // keyword.type.go
            ("S", "#4EC9B0", "#4EC9B0"),          // entity.name.type.go
            ("struct", "#569CD6", "#FF7B72"),     // keyword.struct.go
            ("{", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.curly.go
            ("A", "#9CDCFE", "#C9D1D9"),          // variable.other.property.go
            ("int", "#4EC9B0", "#4EC9B0"),        // storage.type.numeric.go
            ("`", "#CE9178", "#A5D6FF"),          // punctuation.definition.string.begin.go
            ("json:\"a\"", "#CE9178", "#A5D6FF"), // string.quoted.raw.go
            ("`", "#CE9178", "#A5D6FF"),          // punctuation.definition.string.end.go
            ("}", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.curly.go
            ("func", "#569CD6", "#FF7B72"),       // keyword.function.go
            ("(", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.round.go
            ("s ", "#9CDCFE", "#FFA657"),         // variable.parameter.go
            ("*", "#D4D4D4", "#D4D4D4"),          // keyword.operator.address.go
            ("S", "#4EC9B0", "#4EC9B0"),          // entity.name.type.go
            (")", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.round.go
            ("M", "#DCDCAA", "#D2A8FF"),          // entity.name.function.go
            ("(", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.round.go
            ("x", "#9CDCFE", "#FFA657"),          // variable.parameter.go
            ("string", "#4EC9B0", "#4EC9B0"),     // storage.type.string.go
            (")", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.round.go
            ("(", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.round.go
            ("int", "#4EC9B0", "#4EC9B0"),        // storage.type.numeric.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("error", "#4EC9B0", "#4EC9B0"),      // storage.type.error.go
            (")", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.round.go
            ("{", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.curly.go
            ("fmt", "#9CDCFE", "#C9D1D9"),        // variable.other.go
            (".", "#CCCCCC", "#BBBEBF"),          // punctuation.other.period.go
            ("Println", "#DCDCAA", "#D2A8FF"),    // entity.name.function.support.go
            ("(", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.round.go
            ("\"", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.begin.go
            ("hi", "#CE9178", "#A5D6FF"),         // string.quoted.double.go
            ("\\n", "#D7BA7D", "#D7BA7D"),        // constant.character.escape.go
            ("\"", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.end.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("42", "#B5CEA8", "#B5CEA8"),         // constant.numeric.decimal.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("'", "#CE9178", "#A5D6FF"),          // punctuation.definition.string.begin.go
            ("c", "#CE9178", "#79C0FF"),          // constant.other.rune.go
            ("'", "#CE9178", "#A5D6FF"),          // punctuation.definition.string.end.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("nil", "#569CD6", "#569CD6"),        // constant.language.null.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("true", "#569CD6", "#569CD6"),       // constant.language.boolean.go
            (")", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.round.go
            ("for", "#C586C0", "#C586C0"),        // keyword.control.go
            ("i", "#9CDCFE", "#C9D1D9"),          // variable.other.assignment.go
            (":=", "#D4D4D4", "#D4D4D4"),         // keyword.operator.assignment.go
            ("0", "#B5CEA8", "#B5CEA8"),          // constant.numeric.decimal.go
            (";", "#CCCCCC", "#BBBEBF"),          // punctuation.terminator.go
            ("i", "#9CDCFE", "#C9D1D9"),          // variable.other.go
            ("<", "#D4D4D4", "#D4D4D4"),          // keyword.operator.comparison.go
            ("3", "#B5CEA8", "#B5CEA8"),          // constant.numeric.decimal.go
            (";", "#CCCCCC", "#BBBEBF"),          // punctuation.terminator.go
            ("i", "#9CDCFE", "#C9D1D9"),          // variable.other.go
            ("++", "#D4D4D4", "#D4D4D4"),         // keyword.operator.increment.go
            ("{", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.curly.go
            ("if", "#C586C0", "#C586C0"),         // keyword.control.go
            ("x", "#9CDCFE", "#C9D1D9"),          // variable.other.go
            ("!=", "#D4D4D4", "#D4D4D4"),         // keyword.operator.comparison.go
            ("\"", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.begin.go
            ("\"", "#CE9178", "#A5D6FF"),         // punctuation.definition.string.end.go
            ("{", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.begin.bracket.curly.go
            ("return", "#C586C0", "#C586C0"),     // keyword.control.go
            ("1", "#B5CEA8", "#B5CEA8"),          // constant.numeric.decimal.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("nil", "#569CD6", "#569CD6"),        // constant.language.null.go
            ("}", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.curly.go
            ("}", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.curly.go
            ("return", "#C586C0", "#C586C0"),     // keyword.control.go
            ("0", "#B5CEA8", "#B5CEA8"),          // constant.numeric.decimal.go
            (",", "#CCCCCC", "#BBBEBF"),          // punctuation.other.comma.go
            ("nil", "#569CD6", "#569CD6"),        // constant.language.null.go
            ("}", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.end.bracket.curly.go
        ],
        &[
            (
                "fmt",
                0,
                "#CE9178",
                "#A5D6FF",
                "Dark 2026 colours an import path `entity.name.import.go`; tree-sitter-go has no \
                 node for a string's contents",
            ),
            (
                "c",
                1,
                "#CE9178",
                "#A5D6FF",
                "Dark 2026 colours a rune's character `constant.other.rune.go`; the rune literal \
                 is one node",
            ),
        ],
    );
}

const JAVA_SRC: &str = "package a.b;\nimport java.util.List;\n/** doc */\n@Override\npublic class A<T> extends B implements C {\n  private static final int X = 1;\n  public void m(String s) { if (s == null) { throw new IllegalStateException(\"x\"); } System.out.println('c' + 1.5); }\n}\n";

#[test]
fn java_tokens_get_dark_plus_names() {
    let spans = names(JAVA_SRC, "java");
    for (text, name) in [
        ("package", "keyword"),
        ("import", "keyword"),
        ("class", "keyword.storage.modifier"),
        ("public", "keyword.storage.modifier"),
        ("extends", "keyword.storage.modifier"),
        ("final", "keyword.storage.modifier"),
        ("if", "keyword.control"),
        ("throw", "keyword.control"),
        ("new", "keyword.control"),
        ("int", "type.builtin"),
        ("void", "type.builtin"),
        ("A", "type"),
        ("T", "type"),
        ("Override", "type"),
        ("1.5", "number"),
        ("\"x\"", "string"),
        ("null", "constant.builtin"),
        ("s", "variable.parameter"),
        ("IllegalStateException", "function"),
        ("System", "variable"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    assert!(has_prefix(&spans, "/** doc */", "comment"), "{spans:?}");
    // These two pin `last_pattern_wins`: in the crate's order they are `variable`.
    assert!(has_prefix(&spans, "println", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "m", "function"), "{spans:?}");
}

#[test]
fn java_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "java",
        JAVA_SRC,
        &[
            ("package", "#569CD6", "#FF7B72"),    // keyword.other.package.java
            ("a", "#D4D4D4", "#D4D4D4"),          // storage.modifier.package.java
            (".", "#D4D4D4", "#D4D4D4"),          // punctuation.separator.java
            ("b", "#D4D4D4", "#D4D4D4"),          // storage.modifier.package.java
            (";", "#CCCCCC", "#BBBEBF"),          // punctuation.terminator.java
            ("import", "#569CD6", "#FF7B72"),     // keyword.other.import.java
            ("java", "#D4D4D4", "#D4D4D4"),       // storage.modifier.import.java
            (".", "#D4D4D4", "#D4D4D4"),          // punctuation.separator.java
            ("util", "#D4D4D4", "#D4D4D4"),       // storage.modifier.import.java
            (".", "#D4D4D4", "#D4D4D4"),          // punctuation.separator.java
            ("List", "#D4D4D4", "#D4D4D4"),       // storage.modifier.import.java
            (";", "#CCCCCC", "#BBBEBF"),          // punctuation.terminator.java
            ("/**", "#6A9955", "#8B949E"),        // punctuation.definition.comment.java
            ("doc ", "#6A9955", "#8B949E"),       // comment.block.javadoc.java
            ("*/", "#6A9955", "#8B949E"),         // punctuation.definition.comment.java
            ("@", "#CCCCCC", "#BBBEBF"),          // punctuation.definition.annotation.java
            ("Override", "#4EC9B0", "#4EC9B0"),   // storage.type.annotation.java
            ("public", "#569CD6", "#569CD6"),     // storage.modifier.java
            ("class", "#569CD6", "#569CD6"),      // storage.modifier.java
            ("A", "#4EC9B0", "#4EC9B0"),          // entity.name.type.class.java
            ("<", "#CCCCCC", "#BBBEBF"),          // punctuation.bracket.angle.java
            ("T", "#4EC9B0", "#4EC9B0"),          // storage.type.generic.java
            (">", "#CCCCCC", "#BBBEBF"),          // punctuation.bracket.angle.java
            ("extends", "#569CD6", "#569CD6"),    // storage.modifier.extends.java
            ("B", "#4EC9B0", "#4EC9B0"),          // entity.other.inherited-class.java
            ("implements", "#569CD6", "#569CD6"), // storage.modifier.implements.java
            ("C", "#4EC9B0", "#4EC9B0"),          // entity.other.inherited-class.java
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.class.begin.bracket.curly.java
            ("private", "#569CD6", "#569CD6"), // storage.modifier.java
            ("static", "#569CD6", "#569CD6"), // storage.modifier.java
            ("final", "#569CD6", "#569CD6"), // storage.modifier.java
            ("int", "#4EC9B0", "#4EC9B0"), // storage.type.primitive.java
            ("X", "#9CDCFE", "#C9D1D9"), // variable.other.definition.java
            ("=", "#D4D4D4", "#D4D4D4"), // keyword.operator.assignment.java
            ("1", "#B5CEA8", "#B5CEA8"), // constant.numeric.decimal.java
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.java
            ("public", "#569CD6", "#569CD6"), // storage.modifier.java
            ("void", "#4EC9B0", "#4EC9B0"), // storage.type.primitive.java
            ("m", "#DCDCAA", "#D2A8FF"), // entity.name.function.java
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.begin.bracket.round.java
            ("String", "#4EC9B0", "#C9D1D9"), // storage.type.java
            ("s", "#9CDCFE", "#FFA657"), // variable.parameter.java
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.end.bracket.round.java
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.method.begin.bracket.curly.java
            ("if", "#C586C0", "#C586C0"), // keyword.control.java
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.bracket.round.java
            ("s ", "#CCCCCC", "#BBBEBF"), // meta.method.body.java
            ("==", "#D4D4D4", "#D4D4D4"), // keyword.operator.comparison.java
            ("null", "#569CD6", "#569CD6"), // constant.language.java
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.bracket.round.java
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.block.begin.bracket.curly.java
            ("throw", "#C586C0", "#C586C0"), // keyword.control.throw.java
            ("new", "#C586C0", "#C586C0"), // keyword.control.new.java
            ("IllegalStateException", "#DCDCAA", "#D2A8FF"), // entity.name.function.java
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.begin.bracket.round.java
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.java
            ("x", "#CE9178", "#A5D6FF"), // string.quoted.double.java
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.java
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.end.bracket.round.java
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.java
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.block.end.bracket.curly.java
            ("System", "#9CDCFE", "#C9D1D9"), // variable.other.object.java
            (".", "#CCCCCC", "#BBBEBF"), // punctuation.separator.period.java
            ("out", "#9CDCFE", "#C9D1D9"), // variable.other.object.property.java
            (".", "#CCCCCC", "#BBBEBF"), // punctuation.separator.period.java
            ("println", "#DCDCAA", "#D2A8FF"), // entity.name.function.java
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.begin.bracket.round.java
            ("'", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.java
            ("c", "#CE9178", "#A5D6FF"), // string.quoted.single.java
            ("'", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.java
            ("+", "#D4D4D4", "#D4D4D4"), // keyword.operator.arithmetic.java
            ("1.5", "#B5CEA8", "#B5CEA8"), // constant.numeric.decimal.java
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.definition.parameters.end.bracket.round.java
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.java
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.method.end.bracket.curly.java
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.class.end.bracket.curly.java
        ],
        &[
            (
                "String",
                0,
                "#4EC9B0",
                "#4EC9B0",
                "Dark 2026 colours a declared type `storage.type.java` (#C9D1D9) and a class name \
                 #4EC9B0; the app colours every type reference `type`",
            ),
            (
                "s ",
                0,
                "#9CDCFE",
                "#C9D1D9",
                "VS Code's Java grammar leaves a bare local in an expression uncoloured; \
                 tree-sitter-java's query colours every identifier `variable`",
            ),
        ],
    );
}

#[test]
fn go_and_java_resolve_and_report_their_abi() {
    let reg = LanguageRegistry::builtin();
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    assert_eq!(id("main.go"), Some("go"));
    assert_eq!(id("A.java"), Some("java"));
    assert_eq!(id("b.JAV"), Some("java"));
    let abi = |id: &str| reg.by_id(id).unwrap().ts_language().abi_version();
    assert_eq!(abi("go"), 15);
    assert_eq!(abi("java"), 14);
    assert!(reg.by_id("java").unwrap().config.last_pattern_wins);
    assert!(!reg.by_id("go").unwrap().config.last_pattern_wins);
}

const C_SRC: &str = "#include <stdio.h>\n#define N 10\n/* c */\nstruct s { int a; };\nstatic int f(const char *x) {\n  printf(\"hi %d\\n\", 'c');\n  for (int i = 0; i < N; i++) { if (x) return 1; }\n  return NULL == 0;\n}\n";

#[test]
fn c_tokens_get_dark_plus_names() {
    let spans = names(C_SRC, "c");
    for (text, name) in [
        ("/* c */", "comment"),
        ("<stdio.h>", "string"),
        ("'c'", "string"),
        ("int", "keyword.storage.type"),
        ("char", "keyword.storage.type"),
        ("for", "keyword.control"),
        ("if", "keyword.control"),
        ("return", "keyword.control"),
        ("#include", "keyword.control"),
        ("#define", "keyword.control"),
        ("struct", "keyword"),
        ("static", "keyword.storage.modifier"),
        ("const", "keyword.storage.modifier"),
        ("NULL", "constant.builtin"),
        ("x", "variable.parameter"),
        ("\\n", "escape"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    // These two pin `last_pattern_wins`.
    assert!(has_prefix(&spans, "printf", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "f", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "s", "type"), "{spans:?}");
}

/// VS Code's C and C++ grammars scope both an object-like and a function-like macro's name
/// `entity.name.function.preprocessor` (#569CD6 in both dark themes; checked with VS Code
/// 1.143.0's tokenizer on this source), where tree-sitter-c gives an all-caps name `constant`
/// and a function-like one `function.special`.
#[test]
fn c_and_cpp_macro_names_are_preprocessor_functions() {
    let src = "#define N 10\n#define F(x) ((x) + 1)\nint y = F(N);\n";
    for lang in ["c", "cpp"] {
        let spans = names(src, lang);
        for text in ["N", "F"] {
            assert_eq!(
                names_of(&spans, text).next(),
                Some("function.preprocessor"),
                "{lang} {text}: {spans:?}"
            );
        }
    }
}

#[test]
fn c_colours_match_vs_code_in_both_dark_themes() {
    // Pre-audit T5-05.
    const PREPROC_ARG: &str = "a macro body is one opaque preproc_arg node";
    const PLACEHOLDER: &str = "VS Code colours a printf placeholder constant.other.placeholder; \
                               a string literal's contents are one node";
    colour_golden(
        "c",
        C_SRC,
        &[
            ("#", "#C586C0", "#C586C0"),       // punctuation.definition.directive.c
            ("include", "#C586C0", "#C586C0"), // keyword.control.directive.include.c
            ("<", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.begin.c
            ("stdio.h", "#CE9178", "#A5D6FF"), // string.quoted.other.lt-gt.include.c
            (">", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.end.c
            ("#", "#C586C0", "#C586C0"),       // punctuation.definition.directive.c
            ("define", "#C586C0", "#C586C0"),  // keyword.control.directive.define.c
            ("N", "#569CD6", "#569CD6"),       // entity.name.function.preprocessor.c
            ("10", "#B5CEA8", "#B5CEA8"),      // constant.numeric.decimal.c
            ("/*", "#6A9955", "#8B949E"),      // punctuation.definition.comment.begin.c
            ("c ", "#6A9955", "#8B949E"),      // comment.block.c
            ("*/", "#6A9955", "#8B949E"),      // punctuation.definition.comment.end.c
            ("struct", "#569CD6", "#FF7B72"),  // storage.type.struct.c
            ("s ", "#CCCCCC", "#BBBEBF"),      // source.c
            ("{", "#CCCCCC", "#C9D1D9"),       // punctuation.section.block.begin.bracket.curly.c
            ("int", "#569CD6", "#FF7B72"),     // storage.type.built-in.primitive.c
            ("a", "#CCCCCC", "#C9D1D9"),       // meta.block.c
            (";", "#CCCCCC", "#C9D1D9"),       // punctuation.terminator.statement.c
            ("}", "#CCCCCC", "#C9D1D9"),       // punctuation.section.block.end.bracket.curly.c
            (";", "#CCCCCC", "#BBBEBF"),       // punctuation.terminator.statement.c
            ("static", "#569CD6", "#569CD6"),  // storage.modifier.c
            ("int", "#569CD6", "#FF7B72"),     // storage.type.built-in.primitive.c
            ("f", "#DCDCAA", "#D2A8FF"),       // entity.name.function.c
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.section.parameters.begin.bracket.round.c
            ("const", "#569CD6", "#569CD6"), // storage.modifier.c
            ("char", "#569CD6", "#FF7B72"), // storage.type.built-in.primitive.c
            ("*", "#D4D4D4", "#D4D4D4"), // keyword.operator.c
            ("x", "#9CDCFE", "#FFA657"), // variable.parameter.probably.c
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.section.parameters.end.bracket.round.c
            ("{", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.begin.bracket.curly.c
            ("printf", "#DCDCAA", "#D2A8FF"), // entity.name.function.c
            ("(", "#CCCCCC", "#C9D1D9"), // punctuation.section.arguments.begin.bracket.round.c
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.c
            ("hi ", "#CE9178", "#A5D6FF"), // string.quoted.double.c
            ("%d", "#9CDCFE", "#FF7B72"), // constant.other.placeholder.c
            ("\\n", "#D7BA7D", "#D7BA7D"), // constant.character.escape.c
            ("\"", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.c
            (",", "#CCCCCC", "#C9D1D9"), // punctuation.separator.delimiter.c
            ("'", "#CE9178", "#A5D6FF"), // punctuation.definition.string.begin.c
            ("c", "#CE9178", "#A5D6FF"), // string.quoted.single.c
            ("'", "#CE9178", "#A5D6FF"), // punctuation.definition.string.end.c
            (")", "#CCCCCC", "#C9D1D9"), // punctuation.section.arguments.end.bracket.round.c
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.c
            ("for", "#C586C0", "#C586C0"), // keyword.control.c
            ("(", "#CCCCCC", "#C9D1D9"), // punctuation.section.parens.begin.bracket.round.c
            ("int", "#569CD6", "#FF7B72"), // storage.type.built-in.primitive.c
            ("i ", "#CCCCCC", "#C9D1D9"), // meta.parens.block.c
            ("=", "#D4D4D4", "#D4D4D4"), // keyword.operator.assignment.c
            ("0", "#B5CEA8", "#B5CEA8"), // constant.numeric.decimal.c
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.c
            ("i ", "#CCCCCC", "#C9D1D9"), // meta.parens.block.c
            ("<", "#D4D4D4", "#D4D4D4"), // keyword.operator.comparison.c
            ("N", "#CCCCCC", "#C9D1D9"), // meta.parens.block.c
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.c
            ("i", "#CCCCCC", "#C9D1D9"), // meta.parens.block.c
            ("++", "#D4D4D4", "#D4D4D4"), // keyword.operator.increment.c
            (")", "#CCCCCC", "#C9D1D9"), // punctuation.section.parens.end.bracket.round.c
            ("{", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.begin.bracket.curly.c
            ("if", "#C586C0", "#C586C0"), // keyword.control.c
            ("(", "#CCCCCC", "#C9D1D9"), // punctuation.section.parens.begin.bracket.round.c
            ("x", "#CCCCCC", "#C9D1D9"), // meta.parens.block.c
            (")", "#CCCCCC", "#C9D1D9"), // punctuation.section.parens.end.bracket.round.c
            ("return", "#C586C0", "#C586C0"), // keyword.control.c
            ("1", "#B5CEA8", "#B5CEA8"), // constant.numeric.decimal.c
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.c
            ("}", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.end.bracket.curly.c
            ("return", "#C586C0", "#C586C0"), // keyword.control.c
            ("NULL", "#569CD6", "#569CD6"), // constant.language.c
            ("==", "#D4D4D4", "#D4D4D4"), // keyword.operator.comparison.c
            ("0", "#B5CEA8", "#B5CEA8"), // constant.numeric.decimal.c
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.c
            ("}", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.end.bracket.curly.c
        ],
        &[
            ("10", 0, "#CCCCCC", "#BBBEBF", PREPROC_ARG),
            ("s ", 0, "#4EC9B0", "#4EC9B0", PLAIN),
            ("{", 0, "#CCCCCC", "#BBBEBF", META),
            ("a", 0, "#9CDCFE", "#C9D1D9", PLAIN),
            (";", 0, "#CCCCCC", "#BBBEBF", META),
            ("}", 0, "#CCCCCC", "#BBBEBF", META),
            ("{", 1, "#CCCCCC", "#BBBEBF", META),
            ("(", 1, "#CCCCCC", "#BBBEBF", META),
            ("%d", 0, "#CE9178", "#A5D6FF", PLACEHOLDER),
            (",", 0, "#CCCCCC", "#BBBEBF", META),
            (")", 1, "#CCCCCC", "#BBBEBF", META),
            (";", 2, "#CCCCCC", "#BBBEBF", META),
            ("(", 2, "#CCCCCC", "#BBBEBF", META),
            ("i ", 0, "#9CDCFE", "#C9D1D9", PLAIN),
            (";", 3, "#CCCCCC", "#BBBEBF", META),
            ("i ", 1, "#9CDCFE", "#C9D1D9", PLAIN),
            ("N", 1, "#4FC1FF", "#79C0FF", PLAIN),
            (";", 4, "#CCCCCC", "#BBBEBF", META),
            ("i", 0, "#9CDCFE", "#C9D1D9", PLAIN),
            (")", 2, "#CCCCCC", "#BBBEBF", META),
            ("{", 2, "#CCCCCC", "#BBBEBF", META),
            ("(", 3, "#CCCCCC", "#BBBEBF", META),
            ("x", 1, "#9CDCFE", "#C9D1D9", PLAIN),
            (")", 3, "#CCCCCC", "#BBBEBF", META),
            (";", 5, "#CCCCCC", "#BBBEBF", META),
            ("}", 1, "#CCCCCC", "#BBBEBF", META),
            (";", 6, "#CCCCCC", "#BBBEBF", META),
            ("}", 2, "#CCCCCC", "#BBBEBF", META),
        ],
    );
}

const CPP_SRC: &str = "#include <vector>\nnamespace n {\nclass A : public B {\npublic:\n  template <typename T> T f(const std::string &s) const { auto x = new T(); return nullptr; }\n};\n}\nint main() { std::vector<int> v; this->x; }\n";

#[test]
fn cpp_tokens_get_dark_plus_names() {
    let spans = names(CPP_SRC, "cpp");
    for (text, name) in [
        ("class", "keyword"),
        ("namespace", "keyword"),
        ("template", "keyword"),
        ("public", "keyword"),
        ("return", "keyword.control"),
        ("new", "keyword.control"),
        ("#include", "keyword.control"),
        ("int", "keyword.storage.type"),
        ("auto", "keyword.storage.type"),
        ("nullptr", "constant.builtin"),
        ("this", "variable.builtin"),
        ("n", "type"),
        ("std", "type"),
        ("s", "variable.parameter"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    assert!(has_prefix(&spans, "main", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "f", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "A", "type"), "{spans:?}");
    assert!(has_prefix(&spans, "string", "type"), "{spans:?}");
}

#[test]
fn cpp_colours_match_vs_code_in_both_dark_themes() {
    const MISPARSE: &str = "VS Code's C++ grammar reads `std::vector<int> v` as a comparison \
                            (`vector` a variable); tree-sitter parses a template type";
    colour_golden(
        "cpp",
        CPP_SRC,
        &[
            ("#", "#C586C0", "#C586C0"),       // punctuation.definition.directive.cpp
            ("include", "#C586C0", "#C586C0"), // keyword.control.directive.include.cpp
            ("<", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.begin.cpp
            ("vector", "#CE9178", "#A5D6FF"),  // string.quoted.other.lt-gt.include.cpp
            (">", "#CE9178", "#A5D6FF"),       // punctuation.definition.string.end.cpp
            ("namespace", "#569CD6", "#FF7B72"), // storage.type.namespace.definition.cpp
            ("n", "#4EC9B0", "#4EC9B0"),       // entity.name.namespace.cpp
            ("{", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.begin.bracket.curly.namespace.cpp
            ("class", "#569CD6", "#FF7B72"), // storage.type.class.cpp
            ("A", "#4EC9B0", "#4EC9B0"), // entity.name.type.class.cpp
            (":", "#CCCCCC", "#C9D1D9"), // punctuation.separator.colon.inheritance.cpp
            ("public", "#569CD6", "#FF7B72"), // storage.type.modifier.access.public.cpp
            ("B", "#4EC9B0", "#4EC9B0"), // entity.name.type.cpp
            ("{", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.begin.bracket.curly.class.cpp
            ("public", "#569CD6", "#FF7B72"), // storage.type.modifier.access.control.public.cpp
            (":", "#569CD6", "#FF7B72"), // punctuation.separator.colon.access.control.cpp
            ("template", "#569CD6", "#FF7B72"), // storage.type.template.cpp
            ("<", "#CCCCCC", "#C9D1D9"), // punctuation.section.angle-brackets.begin.template.definition.cpp
            ("typename", "#569CD6", "#FF7B72"), // storage.type.template.argument.typename.cpp
            ("T", "#4EC9B0", "#4EC9B0"), // entity.name.type.template.cpp
            (">", "#CCCCCC", "#C9D1D9"), // punctuation.section.angle-brackets.end.template.definition.cpp
            ("T", "#4EC9B0", "#4EC9B0"), // entity.name.type.cpp
            ("f", "#DCDCAA", "#D2A8FF"), // entity.name.function.definition.cpp
            ("(", "#CCCCCC", "#C9D1D9"), // punctuation.section.parameters.begin.bracket.round.cpp
            ("const", "#569CD6", "#569CD6"), // storage.modifier.specifier.const.cpp
            ("std", "#4EC9B0", "#4EC9B0"), // entity.name.scope-resolution.parameter.cpp
            ("::", "#CCCCCC", "#C9D1D9"), // punctuation.separator.scope-resolution.parameter.cpp
            ("string", "#4EC9B0", "#4EC9B0"), // entity.name.type.parameter.cpp
            ("&", "#569CD6", "#569CD6"), // storage.modifier.reference.cpp
            ("s", "#9CDCFE", "#FFA657"), // variable.parameter.cpp
            (")", "#CCCCCC", "#C9D1D9"), // punctuation.section.parameters.end.bracket.round.cpp
            ("const", "#569CD6", "#569CD6"), // storage.modifier.specifier.functional.post-parameters.const.cpp
            ("{", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.begin.bracket.curly.function.definition.cpp
            ("auto", "#569CD6", "#FF7B72"), // storage.type.built-in.primitive.cpp
            ("x", "#9CDCFE", "#C9D1D9"), // variable.other.unknown.x.cpp
            ("=", "#D4D4D4", "#D4D4D4"), // keyword.operator.assignment.cpp
            ("new", "#C586C0", "#C586C0"), // keyword.operator.new.cpp
            ("T", "#DCDCAA", "#D2A8FF"), // entity.name.function.call.cpp
            ("(", "#CCCCCC", "#C9D1D9"), // punctuation.section.arguments.begin.bracket.round.function.call.upper-case.cpp
            (")", "#CCCCCC", "#C9D1D9"), // punctuation.section.arguments.begin.bracket.round.function.call.upper-case.cpp
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.cpp
            ("return", "#C586C0", "#C586C0"), // keyword.control.return.cpp
            ("nullptr", "#569CD6", "#569CD6"), // constant.language.nullptr.cpp
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.cpp
            ("}", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.end.bracket.curly.function.definition.cpp
            ("}", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.end.bracket.curly.class.cpp
            (";", "#CCCCCC", "#C9D1D9"), // punctuation.terminator.statement.cpp
            ("}", "#CCCCCC", "#C9D1D9"), // punctuation.section.block.end.bracket.curly.namespace.cpp
            ("int", "#569CD6", "#FF7B72"), // storage.type.built-in.primitive.cpp
            ("main", "#DCDCAA", "#D2A8FF"), // entity.name.function.definition.cpp
            ("(", "#CCCCCC", "#BBBEBF"), // punctuation.section.parameters.begin.bracket.round.cpp
            (")", "#CCCCCC", "#BBBEBF"), // punctuation.section.parameters.end.bracket.round.cpp
            ("{", "#CCCCCC", "#BBBEBF"), // punctuation.section.block.begin.bracket.curly.function.definition.cpp
            ("std", "#4EC9B0", "#4EC9B0"), // entity.name.scope-resolution.cpp
            ("::", "#CCCCCC", "#BBBEBF"), // punctuation.separator.scope-resolution.cpp
            ("vector", "#9CDCFE", "#C9D1D9"), // variable.other.unknown.vector.cpp
            ("<", "#D4D4D4", "#D4D4D4"), // keyword.operator.comparison.cpp
            ("int", "#569CD6", "#FF7B72"), // storage.type.built-in.primitive.cpp
            (">", "#D4D4D4", "#D4D4D4"), // keyword.operator.comparison.cpp
            ("v", "#9CDCFE", "#C9D1D9"), // variable.other.unknown.v.cpp
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.statement.cpp
            ("this", "#569CD6", "#79C0FF"), // variable.language.this.cpp
            ("->", "#CCCCCC", "#BBBEBF"), // punctuation.separator.pointer-access.cpp
            ("x", "#9CDCFE", "#C9D1D9"), // variable.other.property.cpp
            (";", "#CCCCCC", "#BBBEBF"), // punctuation.terminator.statement.cpp
            ("}", "#CCCCCC", "#BBBEBF"), // punctuation.section.block.end.bracket.curly.function.definition.cpp
        ],
        &[
            ("{", 0, "#CCCCCC", "#BBBEBF", META),
            (":", 0, "#CCCCCC", "#BBBEBF", META),
            ("{", 1, "#CCCCCC", "#BBBEBF", META),
            ("<", 1, "#CCCCCC", "#BBBEBF", META),
            (">", 1, "#CCCCCC", "#BBBEBF", META),
            ("(", 0, "#CCCCCC", "#BBBEBF", META),
            ("::", 0, "#CCCCCC", "#BBBEBF", META),
            (")", 0, "#CCCCCC", "#BBBEBF", META),
            ("{", 2, "#CCCCCC", "#BBBEBF", META),
            ("(", 1, "#CCCCCC", "#BBBEBF", META),
            (")", 1, "#CCCCCC", "#BBBEBF", META),
            (";", 0, "#CCCCCC", "#BBBEBF", META),
            (";", 1, "#CCCCCC", "#BBBEBF", META),
            ("}", 0, "#CCCCCC", "#BBBEBF", META),
            ("}", 1, "#CCCCCC", "#BBBEBF", META),
            (";", 2, "#CCCCCC", "#BBBEBF", META),
            ("}", 2, "#CCCCCC", "#BBBEBF", META),
            ("vector", 1, "#4EC9B0", "#4EC9B0", MISPARSE),
        ],
    );
}

#[test]
fn c_and_cpp_resolve_and_report_their_abi() {
    let reg = LanguageRegistry::builtin();
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    // Extensions match ignoring case, as in VS Code.
    for p in ["a.c", "a.i", "a.C"] {
        assert_eq!(id(p), Some("c"), "{p}");
    }
    for p in [
        "a.h",
        "a.hpp",
        "a.cc",
        "a.cxx",
        "a.inl",
        "a.mpp",
        "cfg.h.in",
        "cfg.hpp.in",
        "A.HPP",
        "x.c++",
    ] {
        assert_eq!(id(p), Some("cpp"), "{p}");
    }
    let abi = |id: &str| reg.by_id(id).unwrap().ts_language().abi_version();
    assert_eq!(abi("c"), 15);
    assert_eq!(abi("cpp"), 14);
}

const RUBY_SRC: &str = "# c\nclass A < B\n  attr_reader :x\n  def initialize(a, b = 1)\n    @x = a\n    puts \"hi #{a}\" if a && b\n  end\nend\nx = [1, 2.5, nil, true].map { |i| i * 2 }\n";

#[test]
fn ruby_tokens_get_dark_plus_names() {
    let spans = names(RUBY_SRC, "ruby");
    for (text, name) in [
        ("# c", "comment"),
        ("class", "keyword.control"),
        ("def", "keyword.control"),
        ("end", "keyword.control"),
        ("if", "keyword.control"),
        ("A", "type"),
        ("B", "type"),
        ("attr_reader", "keyword"),
        (":x", "constant.builtin"),
        ("puts", "function.builtin"),
        ("1", "number"),
        ("2.5", "number"),
        ("nil", "constant.builtin"),
        ("true", "constant.builtin"),
        ("&&", "operator"),
        ("#{", "keyword"),
    ] {
        assert!(has(&spans, text, name), "{text} {name}: {spans:?}");
    }
    // These pin `last_pattern_wins`.
    assert!(has_prefix(&spans, "initialize", "function"), "{spans:?}");
    assert!(has_prefix(&spans, "map", "function"), "{spans:?}");
    assert!(
        spans
            .spans
            .iter()
            .any(|(r, n)| *n == "string" && RUBY_SRC[r.clone()].contains("hi")),
        "{spans:?}"
    );
    // Pre-audit T6-05: a read of a local is not a method call (the crate's `#is-not? local`
    // pattern is disabled), and an assignment target is `variable.ruby`.
    let spans = names("x = 1\nx\n", "ruby");
    assert!(has(&spans, "x", "variable.local"), "{spans:?}");
    assert!(
        !names_of(&spans, "x").any(|n| n.starts_with("function")),
        "{spans:?}"
    );
}

#[test]
fn ruby_colours_match_vs_code_in_both_dark_themes() {
    colour_golden(
        "ruby",
        RUBY_SRC,
        &[
            ("#", "#6A9955", "#8B949E"),     // punctuation.definition.comment.ruby
            ("c", "#6A9955", "#8B949E"),     // comment.line.number-sign.ruby
            ("class", "#C586C0", "#C586C0"), // keyword.control.class.ruby
            ("A", "#4EC9B0", "#4EC9B0"),     // entity.name.type.class.ruby
            ("<", "#CCCCCC", "#BBBEBF"),     // punctuation.separator.inheritance.ruby
            ("B", "#4EC9B0", "#4EC9B0"),     // entity.other.inherited-class.ruby
            ("attr_reader", "#569CD6", "#FF7B72"), // keyword.other.special-method.ruby
            (":", "#569CD6", "#569CD6"),     // punctuation.definition.constant.ruby
            ("x", "#569CD6", "#569CD6"),     // constant.language.symbol.ruby
            ("def", "#C586C0", "#C586C0"),   // keyword.control.def.ruby
            ("initialize", "#DCDCAA", "#D2A8FF"), // entity.name.function.ruby
            ("(", "#CCCCCC", "#BBBEBF"),     // punctuation.definition.parameters.ruby
            ("a", "#9CDCFE", "#C9D1D9"),     // variable.parameter.function.ruby
            (",", "#CCCCCC", "#BBBEBF"),     // punctuation.separator.object.ruby
            ("b", "#9CDCFE", "#C9D1D9"),     // variable.parameter.function.ruby
            ("=", "#D4D4D4", "#D4D4D4"),     // keyword.operator.assignment.ruby
            ("1", "#B5CEA8", "#B5CEA8"),     // constant.numeric.ruby
            (")", "#CCCCCC", "#BBBEBF"),     // punctuation.definition.parameters.ruby
            ("@", "#9CDCFE", "#C9D1D9"),     // punctuation.definition.variable.ruby
            ("x", "#9CDCFE", "#C9D1D9"),     // variable.other.readwrite.instance.ruby
            ("=", "#D4D4D4", "#D4D4D4"),     // keyword.operator.assignment.ruby
            ("a", "#CCCCCC", "#BBBEBF"),     // source.ruby
            ("puts", "#DCDCAA", "#DCDCAA"),  // support.function.kernel.ruby
            ("\"", "#CE9178", "#A5D6FF"),    // punctuation.definition.string.begin.ruby
            ("hi ", "#CE9178", "#A5D6FF"),   // string.quoted.double.interpolated.ruby
            ("#{", "#569CD6", "#FF7B72"),    // punctuation.section.embedded.begin.ruby
            ("a", "#D4D4D4", "#D4D4D4"),     // source.ruby
            ("}", "#569CD6", "#FF7B72"),     // punctuation.section.embedded.end.ruby
            ("\"", "#CE9178", "#A5D6FF"),    // punctuation.definition.string.end.ruby
            ("if", "#C586C0", "#C586C0"),    // keyword.control.ruby
            ("a ", "#CCCCCC", "#BBBEBF"),    // source.ruby
            ("&&", "#D4D4D4", "#D4D4D4"),    // keyword.operator.logical.ruby
            ("b", "#CCCCCC", "#BBBEBF"),     // source.ruby
            ("end", "#C586C0", "#C586C0"),   // keyword.control.ruby
            ("end", "#C586C0", "#C586C0"),   // keyword.control.ruby
            ("x", "#9CDCFE", "#FFA657"),     // variable.ruby
            ("=", "#D4D4D4", "#D4D4D4"),     // keyword.operator.assignment.ruby
            ("[", "#CCCCCC", "#BBBEBF"),     // punctuation.section.array.begin.ruby
            ("1", "#B5CEA8", "#B5CEA8"),     // constant.numeric.ruby
            (",", "#CCCCCC", "#BBBEBF"),     // punctuation.separator.object.ruby
            ("2.5", "#B5CEA8", "#B5CEA8"),   // constant.numeric.ruby
            (",", "#CCCCCC", "#BBBEBF"),     // punctuation.separator.object.ruby
            ("nil", "#569CD6", "#569CD6"),   // constant.language.nil.ruby
            (",", "#CCCCCC", "#BBBEBF"),     // punctuation.separator.object.ruby
            ("true", "#569CD6", "#569CD6"),  // constant.language.boolean.ruby
            ("]", "#CCCCCC", "#BBBEBF"),     // punctuation.section.array.end.ruby
            (".", "#CCCCCC", "#BBBEBF"),     // punctuation.separator.method.ruby
            ("map", "#DCDCAA", "#D2A8FF"),   // entity.name.function.ruby
            ("{", "#CCCCCC", "#BBBEBF"),     // punctuation.section.scope.begin.ruby
            ("|", "#CCCCCC", "#C9D1D9"),     // punctuation.separator.variable.ruby
            ("i", "#9CDCFE", "#C9D1D9"),     // variable.other.block.ruby
            ("|", "#CCCCCC", "#C9D1D9"),     // punctuation.separator.variable.ruby
            ("i ", "#CCCCCC", "#BBBEBF"),    // source.ruby
            ("*", "#D4D4D4", "#D4D4D4"),     // keyword.operator.arithmetic.ruby
            ("2", "#B5CEA8", "#B5CEA8"),     // constant.numeric.ruby
            ("}", "#CCCCCC", "#BBBEBF"),     // punctuation.section.scope.end.ruby
        ],
        &[
            ("a", 1, "#9CDCFE", "#C9D1D9", PLAIN),
            ("a ", 0, "#9CDCFE", "#C9D1D9", PLAIN),
            ("b", 1, "#9CDCFE", "#C9D1D9", PLAIN),
            ("|", 0, "#CCCCCC", "#BBBEBF", META),
            ("|", 1, "#CCCCCC", "#BBBEBF", META),
            ("i ", 0, "#9CDCFE", "#C9D1D9", PLAIN),
        ],
    );
}

#[test]
fn ruby_files_resolve_and_report_its_abi() {
    let reg = LanguageRegistry::builtin();
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    for p in [
        "a.rb",
        "x.gemspec",
        "Rakefile",
        "Gemfile",
        "Vagrantfile",
        "tasks.rake",
        "Berksfile.lock",
        "v.erb",
    ] {
        assert_eq!(id(p), Some("ruby"), "{p}");
    }
    assert_eq!(reg.by_id("ruby").unwrap().ts_language().abi_version(), 14);
    let first = |line: &str| reg.for_first_line(line).map(|l| l.config.id);
    assert_eq!(first("#!/usr/bin/env ruby"), Some("ruby"));
    assert_eq!(first("#! /usr/bin/ruby -w"), Some("ruby"));
    assert_eq!(first("#!ruby"), None, "the bundle wants a path after `#!`");
    assert_eq!(first("#!/usr/bin/rubyx"), None);
}

/// VS Code 1.143.0's C and C++ grammars scope the names in `#ifdef`, `#ifndef`, `#undef` and
/// `defined(...)` `entity.name.function.preprocessor` (#569CD6 in both dark themes), like
/// `#define` names (bundle tokenizer run: entity.name.function.preprocessor.c / .cpp).
#[test]
fn c_and_cpp_conditional_and_undef_macro_names_match_vs_code() {
    let src = "#ifndef GUARD_H\n#endif\n#ifdef lower_x\n#endif\n#undef UNDEF_NAME\n#if defined(COND_A) && defined lower_y\n#endif\n";
    for lang in ["c", "cpp"] {
        let spans = names(src, lang);
        for text in ["GUARD_H", "lower_x", "UNDEF_NAME", "COND_A", "lower_y"] {
            assert_eq!(
                names_of(&spans, text).next(),
                Some("function.preprocessor"),
                "{lang} {text}: {spans:?}"
            );
        }
        colour_golden(
            lang,
            src,
            &[
                ("GUARD_H", "#569CD6", "#569CD6"),
                ("lower_x", "#569CD6", "#569CD6"),
                ("UNDEF_NAME", "#569CD6", "#569CD6"),
                ("COND_A", "#569CD6", "#569CD6"),
                ("lower_y", "#569CD6", "#569CD6"),
            ],
            &[],
        );
    }
}

/// VS Code 1.143.0's JavaScript and TypeScript grammars scope regex flags (`ms`, `g`, `s`)
/// `keyword.other` (#569CD6 Dark Modern, #FF7B72 Dark 2026) and `\}` inside a regex
/// `constant.character.escape.backslash.regexp` inside `string.regexp` (#D7BA7D / #7EE787),
/// while the pattern itself is `string.regexp` (#D16969 / #A5D6FF).
#[test]
fn js_and_ts_regex_flags_and_escape_match_vs_code() {
    let src = "const a = /foo/ms;\nconst b = /\\}/g;\nconst c = /[a\\}]}/s;\n";
    for lang in [
        "javascript",
        "typescript",
        "javascriptreact",
        "typescriptreact",
    ] {
        colour_golden(
            lang,
            src,
            &[
                ("foo", "#D16969", "#A5D6FF"),
                ("ms", "#569CD6", "#FF7B72"),
                ("\\}", "#D7BA7D", "#7EE787"),
                ("g", "#569CD6", "#FF7B72"),
                ("\\}", "#D7BA7D", "#7EE787"),
                ("s", "#569CD6", "#FF7B72"),
            ],
            &[],
        );
    }
}
