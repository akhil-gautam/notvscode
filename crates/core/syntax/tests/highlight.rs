mod common;

use common::shape;
use nv_syntax::{
    DisabledReason, Language, LanguageConfig, LanguageRegistry, MAX_PARSE_BYTES, PARSE_TIMEOUT,
    SyntaxState,
};
use nv_text::{Buffer, Rope, SelRange, Selections, UndoGroup};
use std::{sync::Arc, time::Duration};

fn names(src: &str, lang: &str) -> Vec<(String, &'static str)> {
    let reg = LanguageRegistry::builtin();
    let rope = Rope::from_str(src);
    let mut s = SyntaxState::new(reg.by_id(lang).unwrap(), &rope);
    s.highlights(0..src.len())
        .into_iter()
        .map(|(r, id)| (src[r].to_string(), id.name()))
        .collect()
}

fn has(spans: &[(String, &str)], text: &str, name: &str) -> bool {
    spans.iter().any(|(t, n)| t == text && *n == name)
}

#[test]
fn rust_tokens_get_vocabulary_names() {
    let spans = names(
        "fn main() {\n    // hi\n    if x { return 42; }\n    let s = \"a\";\n}\n",
        "rust",
    );
    assert!(has(&spans, "fn", "keyword"), "{spans:?}");
    assert!(has(&spans, "main", "function"), "{spans:?}");
    assert!(has(&spans, "// hi", "comment"), "{spans:?}");
    assert!(
        has(&spans, "if", "keyword.control"),
        "prepended pattern wins: {spans:?}"
    );
    assert!(has(&spans, "return", "keyword.control"), "{spans:?}");
    assert!(has(&spans, "42", "number"), "{spans:?}");
    assert!(has(&spans, "\"a\"", "string"), "{spans:?}");
}

#[test]
fn rust_storage_keywords_get_the_storage_captures() {
    // VS Code's Rust grammar: let/mod/extern/struct/enum/trait/type are storage.type,
    // const/static/pub/mut storage.modifier, fn/impl/use stay keyword.other.
    let spans = names(
        "pub struct S;\nenum E {}\ntrait T {}\ntype A = u8;\nmod m {}\nextern \"C\" {}\n\
         const C: u8 = 0;\nstatic X: u8 = 0;\nimpl S { fn f(&mut self) { let mut y = 1; } }\nuse a;\n",
        "rust",
    );
    for kw in ["struct", "enum", "trait", "type", "mod", "extern", "let"] {
        assert!(has(&spans, kw, "keyword.storage.type"), "{kw}: {spans:?}");
    }
    for kw in ["pub", "const", "static", "mut"] {
        assert!(
            has(&spans, kw, "keyword.storage.modifier"),
            "{kw}: {spans:?}"
        );
    }
    for kw in ["fn", "impl", "use"] {
        assert!(has(&spans, kw, "keyword"), "{kw}: {spans:?}");
    }
}

#[test]
fn javascript_storage_keywords_get_the_storage_captures() {
    // VS Code's JavaScript grammar: var/let/const, function, class, get/set and `=>` are
    // storage.type; static, async and extends storage.modifier; export stays
    // keyword.control.export.
    let src = "export const a = 1;\nlet b; var c;\nfunction f() {}\n\
               class K extends B { static s = 1; get g() {} set g(v) {} async m() {} }\n\
               const h = () => 0;\n";
    for lang in ["javascript", "typescript", "typescriptreact"] {
        let spans = names(src, lang);
        for kw in [
            "const", "let", "var", "function", "class", "get", "set", "=>",
        ] {
            assert!(
                has(&spans, kw, "keyword.storage.type"),
                "{lang} {kw}: {spans:?}"
            );
        }
        for kw in ["static", "async", "extends"] {
            assert!(
                has(&spans, kw, "keyword.storage.modifier"),
                "{lang} {kw}: {spans:?}"
            );
        }
        assert!(
            has(&spans, "export", "keyword.control"),
            "{lang}: {spans:?}"
        );
    }
}

#[test]
fn typescript_storage_keywords_get_the_storage_captures() {
    // VS Code's TypeScript grammar: interface, type (aliases), enum, namespace/module are
    // storage.type; abstract/declare/override/public/protected/private/readonly and
    // implements storage.modifier.
    let src = "interface I {}\ntype T = number;\nenum E { A }\nnamespace N {}\n\
               declare const d: number;\n\
               abstract class C implements I { private readonly x = 1; public y = 2; \
               protected z = 3; override w = 4; }\n";
    for lang in ["typescript", "typescriptreact"] {
        let spans = names(src, lang);
        for kw in ["interface", "type", "enum", "namespace"] {
            assert!(
                has(&spans, kw, "keyword.storage.type"),
                "{lang} {kw}: {spans:?}"
            );
        }
        for kw in [
            "abstract",
            "declare",
            "implements",
            "private",
            "readonly",
            "public",
            "protected",
            "override",
        ] {
            assert!(
                has(&spans, kw, "keyword.storage.modifier"),
                "{lang} {kw}: {spans:?}"
            );
        }
    }
}

#[test]
fn python_storage_keywords_get_the_storage_captures() {
    // MagicPython: `(async )def`, class and lambda are storage.type; global/nonlocal
    // storage.modifier.declaration.
    let spans = names(
        "async def f():\n    global g\n    nonlocal n\n    return lambda: 0\nclass K: pass\n",
        "python",
    );
    for kw in ["def", "async", "class", "lambda"] {
        assert!(has(&spans, kw, "keyword.storage.type"), "{kw}: {spans:?}");
    }
    for kw in ["global", "nonlocal"] {
        assert!(
            has(&spans, kw, "keyword.storage.modifier"),
            "{kw}: {spans:?}"
        );
    }
}

#[test]
fn spans_are_sorted_disjoint_and_clamped_to_the_range() {
    let src = "let a = \"hello world\"; // c\n";
    let reg = LanguageRegistry::builtin();
    let mut s = SyntaxState::new(reg.by_id("rust").unwrap(), &Rope::from_str(src));
    let spans = s.highlights(10..15);
    assert!(!spans.is_empty());
    assert!(spans.iter().all(|(r, _)| r.start >= 10 && r.end <= 15));
    assert!(spans.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    assert!(
        s.highlights(500..900).is_empty(),
        "out of range is empty, not a panic"
    );
}

#[test]
fn other_languages_highlight() {
    assert!(has(
        &names("{\"k\": 1}", "json"),
        "\"k\"",
        "string.special.key"
    ));
    assert!(has(
        &names("def f():\n    return 1\n", "python"),
        "return",
        "keyword.control"
    ));
    assert!(has(&names("[a]\nb = true\n", "toml"), "true", "boolean"));
    assert!(has(
        &names("const x: number = 1;\n", "typescript"),
        "number",
        "type.builtin"
    ));
    assert!(has(&names("# Title\n", "markdown"), "Title", "text.title"));
}

fn edit(b: &mut Buffer, range: std::ops::Range<usize>, text: &str) {
    let sel = Selections::single(SelRange::cursor(range.start));
    b.edit(&[(range, text)], &sel, UndoGroup::Break).unwrap();
}

#[test]
fn incremental_edits_match_a_fresh_parse() {
    let reg = LanguageRegistry::builtin();
    let lang = reg.by_id("rust").unwrap();
    let mut b = Buffer::new("fn a() {}\r\nfn b() { let x = 1; }\n");
    let mut s = SyntaxState::new(lang.clone(), b.rope());
    edit(&mut b, 3..3, "_long_name");
    edit(&mut b, 0..0, "// c\r\n");
    edit(&mut b, 10..14, "é");
    b.undo();
    // Two ranges in one change set, on different rows, one of them adding a row.
    let sel = Selections::single(SelRange::cursor(0));
    b.edit(
        &[(0..2, "fn z()\r\n{}"), (20..20, "\n// x")],
        &sel,
        UndoGroup::Break,
    )
    .unwrap();
    for c in b.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    let incremental = shape(s.tree().unwrap());
    let mut fresh = SyntaxState::new(lang, b.rope());
    assert_eq!(incremental, shape(fresh.tree().unwrap()), "{:?}", b.text());
}

fn big_rust() -> String {
    "fn f() { let x = [1, 2, 3]; if x.len() > 2 { return; } }\n".repeat(2000)
}

#[test]
fn a_timeout_disables_syntax_until_the_next_edit() {
    let reg = LanguageRegistry::builtin();
    let lang = reg.by_id("rust").unwrap();
    let mut b = Buffer::new(&big_rust());
    let mut s = SyntaxState::with_parse_timeout(lang, b.rope(), Duration::ZERO);
    assert_eq!(s.disabled(), Some(&DisabledReason::Timeout));
    assert!(s.tree().is_none());
    assert!(s.highlights(0..100).is_empty());
    // The legs that must succeed never race a wall clock.
    s.set_parse_timeout(Duration::MAX);
    assert!(s.tree().is_none(), "no retry without an edit");
    edit(&mut b, 0..0, " ");
    for c in b.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    assert!(s.tree().is_some(), "the next edit retries");
    assert_eq!(s.disabled(), None);
}

#[test]
fn repeated_timeouts_back_off_before_retrying() {
    let reg = LanguageRegistry::builtin();
    let lang = reg.by_id("rust").unwrap();
    let mut b = Buffer::new(&big_rust());
    let mut s = SyntaxState::with_parse_timeout(lang, b.rope(), Duration::ZERO);
    let type_one = |b: &mut Buffer, s: &mut SyntaxState| {
        edit(b, 0..0, " ");
        for c in b.take_changes() {
            s.edit(&c.changes, &c.text_after);
        }
        s.tree().is_some()
    };
    assert!(!type_one(&mut b, &mut s), "first retry times out again");
    s.set_parse_timeout(Duration::MAX);
    assert!(
        !type_one(&mut b, &mut s),
        "after two timeouts, wait two edits"
    );
    assert!(type_one(&mut b, &mut s));
    assert_eq!(s.disabled(), None);
}

#[test]
fn a_timeout_too_large_for_the_clock_means_no_deadline() {
    let reg = LanguageRegistry::builtin();
    let lang = reg.by_id("rust").unwrap();
    let rope = Rope::from_str("fn main() {}\n");
    let mut s = SyntaxState::with_parse_timeout(lang, &rope, Duration::MAX);
    assert!(s.tree().is_some());
    s.set_parse_timeout(PARSE_TIMEOUT);
    assert!(s.tree().is_some());
}

#[test]
fn a_query_that_does_not_compile_disables_syntax_for_good() {
    let lang = Arc::new(Language::new(LanguageConfig {
        id: "broken",
        name: "Broken",
        extensions: &[],
        filenames: &[],
        line_comment: None,
        grammar: || tree_sitter_rust::LANGUAGE.into(),
        highlights: || "(no_such_node) @keyword".to_string(),
        block_comment: None,
        last_pattern_wins: false,
        filename_patterns: &[],
        first_line: None,
        injections: None,
    }));
    let mut b = Buffer::new("fn a() {}");
    let mut s = SyntaxState::new(lang, b.rope());
    assert!(matches!(s.disabled(), Some(DisabledReason::Query(_))));
    assert!(s.tree().is_none());
    assert!(s.highlights(0..9).is_empty());
    edit(&mut b, 0..0, " ");
    for c in b.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    assert!(s.tree().is_none(), "a broken query stays broken");
    assert!(matches!(s.disabled(), Some(DisabledReason::Query(_))));
}

#[test]
fn oversized_text_disables_syntax_and_recovers_when_it_shrinks() {
    let reg = LanguageRegistry::builtin();
    let big = "a".repeat(MAX_PARSE_BYTES + 1);
    let mut b = Buffer::new(&big);
    let mut s = SyntaxState::new(reg.by_id("rust").unwrap(), b.rope());
    assert_eq!(s.disabled(), Some(&DisabledReason::TooLarge));
    assert!(s.highlights(0..10).is_empty());
    edit(&mut b, 0..big.len(), "fn x() {}");
    for c in b.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    assert!(s.tree().is_some());
    assert_eq!(s.disabled(), None);
}
