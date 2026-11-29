//! The word at a position under a language's word definition (VS Code `getWordAtText`).
use nv_editor::word_definition::{DEFAULT_WORD_PATTERN, word_at, word_pattern};

fn word<'a>(line: &'a str, col: usize, lang: &str) -> Option<&'a str> {
    word_at(line, col, lang).map(|r| &line[r])
}

#[test]
fn the_default_definition_splits_on_the_usual_separators() {
    assert_eq!(word_pattern("rust"), DEFAULT_WORD_PATTERN);
    assert_eq!(word_pattern("plaintext"), DEFAULT_WORD_PATTERN);
    let line = "foo.bar(baz) $q";
    assert_eq!(word(line, 0, "rust"), Some("foo"));
    assert_eq!(
        word(line, 3, "rust"),
        Some("foo"),
        "a word ending at the position"
    );
    assert_eq!(word(line, 4, "rust"), Some("bar"));
    assert_eq!(word(line, 9, "rust"), Some("baz"));
    assert_eq!(word(line, 12, "rust"), None, "between `)` and a space");
    assert_eq!(word(line, 14, "rust"), Some("q"), "`$` separates");
    assert_eq!(word("x = -1.5e3;", 6, "rust"), Some("-1.5e3"));
    assert_eq!(word("naïve café", 8, "rust"), Some("café"));
    assert_eq!(word("", 0, "rust"), None);
}

#[test]
fn javascript_and_typescript_keep_dollar_and_hash_in_words() {
    for lang in ["javascript", "typescriptreact"] {
        assert_eq!(word("a.$foo + #bar", 3, lang), Some("$foo"), "{lang}");
        assert_eq!(word("a.$foo + #bar", 10, lang), Some("#bar"), "{lang}");
    }
}

#[test]
fn markdown_words_are_letters_digits_and_single_underscores() {
    assert_eq!(word("foo_bar baz", 2, "markdown"), Some("foo_bar"));
    assert_eq!(word("**bold**", 3, "markdown"), Some("bold"));
    assert_eq!(word("a-b", 0, "markdown"), Some("a"));
    assert_eq!(
        word("foo__bar", 0, "markdown"),
        Some("foo"),
        "one `_` at a time"
    );
    assert_eq!(word("foo__bar", 0, "rust"), Some("foo__bar"));
    assert_eq!(word("x~y", 2, "markdown"), Some("y"));
}

#[test]
fn a_long_line_is_searched_in_the_thousand_units_around_the_position() {
    let line = "a".repeat(5000);
    // VS Code: substring(column - 500, column + 500) with its one-based column.
    assert_eq!(word_at(&line, 2500, "rust"), Some(2001..3001));
    assert_eq!(word_at(&line, 10, "rust"), Some(0..511));
    assert_eq!(word_at(&line, 4990, "rust"), Some(4491..5000));
}

#[test]
fn any_offset_on_any_line_is_safe() {
    let line = "é😀 a\u{301}b.c\t";
    for col in 0..=line.len() + 2 {
        if let Some(r) = word_at(line, col, "markdown") {
            assert!(line.is_char_boundary(r.start) && line.is_char_boundary(r.end));
        }
        let _ = word_at(line, col, "css");
        let _ = word_at(line, col, "rust");
    }
}

/// Expected words from VS Code 1.143.0's `getWordAtText` run on the same lines
/// (notvscode-work/scratch/7a2-c1/wordcheck.js).
#[test]
fn css_words_keep_hyphens_hashes_units_and_pseudo_classes() {
    assert_eq!(word("  margin-top: 10px;", 4, "css"), Some("margin-top"));
    assert_eq!(word("color: #fff;", 9, "css"), Some("#fff"));
    assert_eq!(word(".a:hover {", 4, "css"), Some(":hover"));
    assert_eq!(word(".a:hover {", 1, "css"), Some(".a"));
    assert_eq!(word("width: .5em", 8, "css"), Some(".5em"));
    assert_eq!(word("@media screen", 2, "css"), Some("@media"));
    // `:hover` is a word only before a `{` or `,` (the look-ahead).
    assert_eq!(word("a:hover;", 3, "css"), Some("hover"));
}

#[test]
fn html_words_keep_hyphens_hashes_and_percent() {
    assert_eq!(word("<div class=\"a-b\">", 13, "html"), Some("a-b"));
    assert_eq!(word("x &amp; #id 50%", 4, "html"), Some("amp"));
    assert_eq!(word("x &amp; #id 50%", 10, "html"), Some("#id"));
    assert_eq!(word("x &amp; #id 50%", 13, "html"), Some("50%"));
}

/// Checked against VS Code 1.143.0's `getWordAtText` (scratch/7a2-c1/wordcheck.js).
#[test]
fn xml_words_keep_hyphens_and_stop_at_colons() {
    assert_eq!(word("<my-tag a:b=\"x_y\">", 3, "xml"), Some("my-tag"));
    assert_eq!(word("<my-tag a:b=\"x_y\">", 8, "xml"), Some("a"));
    assert_eq!(word("<my-tag a:b=\"x_y\">", 10, "xml"), Some("b"));
    assert_eq!(word("<my-tag a:b=\"x_y\">", 14, "xml"), Some("x_y"));
    assert_eq!(word("v -1.5e3 #id", 4, "xml"), Some("-1.5e3"));
    assert_eq!(word("v -1.5e3 #id", 11, "xml"), Some("id"));
    assert_eq!(word("50%", 1, "xml"), Some("50"));
}

/// Checked against VS Code 1.143.0's `getWordAtText` (scratch/7a2-c1/wordcheck.js).
#[test]
fn c_and_cpp_words_keep_dollar_signs() {
    for lang in ["c", "cpp"] {
        assert_eq!(word("int $x = a->b;", 5, lang), Some("$x"), "{lang}");
        assert_eq!(word("int $x = a->b;", 12, lang), Some("b"), "{lang}");
        assert_eq!(word("std::vector", 7, lang), Some("vector"), "{lang}");
        assert_eq!(word("x = 1.5f;", 5, lang), Some("1.5f"), "{lang}");
    }
    assert_eq!(
        word("int $x", 5, "rust"),
        Some("x"),
        "the default splits at `$`"
    );
}
