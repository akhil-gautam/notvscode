use nv_syntax::{HIGHLIGHT_NAMES, HighlightId, LanguageRegistry, highlight_id_for_capture};
use std::path::Path;

#[test]
fn capture_names_map_by_longest_prefix() {
    let id = |n| highlight_id_for_capture(n).map(HighlightId::name);
    assert_eq!(id("function.method"), Some("function.method"));
    assert_eq!(id("function.method.call"), Some("function.method"));
    assert_eq!(id("keyword.coroutine"), Some("keyword"));
    assert_eq!(id("string.special.key"), Some("string.special.key"));
    assert_eq!(id("none"), None);
    assert_eq!(id("_private"), None);
    assert_eq!(id("spell"), None);
    assert_eq!(HighlightId(9999).name(), "");
    assert_eq!(HIGHLIGHT_NAMES.len(), 39);
}

#[test]
fn languages_resolve_by_filename_then_case_insensitive_extension() {
    let reg = LanguageRegistry::builtin();
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    assert_eq!(id("src/main.rs"), Some("rust"));
    assert_eq!(id("App.TSX"), Some("typescriptreact"));
    assert_eq!(id("a.ts"), Some("typescript"));
    assert_eq!(id("a.mjs"), Some("javascript"));
    assert_eq!(id("a.jsx"), Some("javascriptreact"));
    assert_eq!(id("package.json"), Some("json"));
    assert_eq!(id("README.md"), Some("markdown"));
    assert_eq!(id("x.py"), Some("python"));
    assert_eq!(id("Cargo.toml"), Some("toml"));
    assert_eq!(id("Cargo.lock"), Some("toml"));
    assert_eq!(id("notes.txt"), None);
    assert_eq!(id("Makefile"), None);
    assert_eq!(reg.by_id("python").unwrap().config.line_comment, Some("#"));
    assert_eq!(reg.by_id("markdown").unwrap().config.line_comment, None);
}

#[test]
fn every_builtin_query_compiles_and_grammar_abi_is_supported() {
    let reg = LanguageRegistry::builtin();
    for lang in reg.languages() {
        assert!(lang.ts_language().abi_version() >= 14, "{}", lang.config.id);
        let q = lang
            .highlight_query()
            .unwrap_or_else(|e| panic!("{}: {e}", lang.config.id));
        assert!(
            q.capture_ids.iter().any(Option::is_some),
            "{} maps no captures",
            lang.config.id
        );
    }
}

#[test]
fn vocabulary_matches_the_theme_scope_table() {
    let theme: Vec<&str> = nv_theme::known_captures().collect();
    assert_eq!(
        theme, HIGHLIGHT_NAMES,
        "nv_syntax and nv_theme must list the same captures"
    );
}

#[test]
fn a_shebang_names_the_language() {
    let reg = nv_syntax::LanguageRegistry::builtin();
    let id = |line: &str| reg.for_first_line(line).map(|l| l.config.id);
    assert_eq!(id("#!/usr/bin/env python3"), Some("python"));
    assert_eq!(id("#!/usr/bin/python"), Some("python"));
    assert_eq!(id("#!/usr/bin/env -S node --flag"), Some("javascript"));
    assert_eq!(id("#! /usr/local/bin/node"), Some("javascript"));
    assert_eq!(id("#!/bin/sh"), None);
    assert_eq!(id("print('#!/usr/bin/env python')"), None);
}
