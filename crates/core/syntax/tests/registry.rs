use nv_syntax::{
    HIGHLIGHT_NAMES, HighlightId, LanguageConfig, LanguageRegistry, highlight_id_for_capture,
};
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
    assert_eq!(HIGHLIGHT_NAMES.len(), 47);
    assert_eq!(id("selector.keyframe"), Some("selector.keyframe"));
    assert_eq!(id("property.name"), Some("property.name"));
    assert_eq!(id("constant.character"), Some("constant.character"));
    assert_eq!(id("punctuation.tag"), Some("punctuation.tag"));
    assert_eq!(id("selector.class.pseudo"), Some("selector.class"));
    assert_eq!(id("constant.value"), Some("constant.value"));
    assert_eq!(id("number.unit"), Some("number.unit"));
    assert_eq!(id("number.float"), Some("number"));
    assert_eq!(id("selector"), None);
}

fn config(
    id: &'static str,
    extensions: &'static [&'static str],
    filenames: &'static [&'static str],
) -> LanguageConfig {
    LanguageConfig {
        id,
        name: id,
        extensions,
        filenames,
        line_comment: None,
        grammar: || tree_sitter_json::LANGUAGE.into(),
        highlights: String::new,
        block_comment: None,
        last_pattern_wins: false,
    }
}

/// Bundle: extensions/cpp/package.json lists `.hpp.in` and `.h.in`, extensions/xml
/// `.csproj.user`, extensions/shellscript `.bashrc` and the file names `PKGBUILD` and
/// `.envrc`; VS Code matches an extension against the end of the lowercased file name and a
/// file name ignoring case (WB `bin`).
#[test]
fn compound_extensions_dotfiles_and_filename_case_resolve() {
    let mut reg = LanguageRegistry::new();
    reg.add(config("A", &["h.in", "bashrc"], &["PKGBUILD"]));
    reg.add(config("B", &["in"], &[]));
    let id = |p: &str| reg.for_path(Path::new(p)).map(|l| l.config.id);
    assert_eq!(id("d/a.h.in"), Some("A"), "the longest dotted suffix wins");
    assert_eq!(id("x.in"), Some("B"));
    assert_eq!(
        id(".bashrc"),
        Some("A"),
        "a dotfile named like the extension"
    );
    assert_eq!(id("foo.bashrc"), Some("A"));
    assert_eq!(id("A.H.IN"), Some("A"));
    assert_eq!(id("PKGBUILD"), Some("A"));
    assert_eq!(id("pkgbuild"), Some("A"), "file names match ignoring case");
    assert_eq!(id("bashrc"), None);
    assert_eq!(id("pkgbuild.txt"), None);
}

/// Bundle: `comments` in extensions/{rust,typescript-basics,json,markdown-basics,python}/
/// language-configuration.json and extensions/javascript/javascript-language-configuration.json.
#[test]
fn builtin_languages_carry_the_bundle_comment_tokens() {
    let reg = LanguageRegistry::builtin();
    let block = |id: &str| reg.by_id(id).unwrap().config.block_comment;
    for id in [
        "rust",
        "typescript",
        "typescriptreact",
        "javascript",
        "javascriptreact",
        "json",
    ] {
        assert_eq!(block(id), Some(("/*", "*/")), "{id}");
    }
    assert_eq!(block("markdown"), Some(("<!--", "-->")));
    assert_eq!(reg.by_id("markdown").unwrap().config.line_comment, None);
    assert_eq!(block("python"), Some(("\"\"\"", "\"\"\"")));
    assert_eq!(reg.by_id("python").unwrap().config.line_comment, Some("#"));
    assert_eq!(block("toml"), None);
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
