use nv_syntax::{DisabledReason, LanguageRegistry, MAX_PARSE_BYTES, SyntaxState};
use nv_text::{Buffer, Rope, SelRange, Selections, UndoGroup};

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
    for c in b.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    let incremental = s.tree().unwrap().root_node().to_sexp();
    let mut fresh = SyntaxState::new(lang, b.rope());
    assert_eq!(incremental, fresh.tree().unwrap().root_node().to_sexp());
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
