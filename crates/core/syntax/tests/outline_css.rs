//! CSS document symbols, as VS Code's css-language-features server reports them
//! (cssServerMain.js `findDocumentSymbols` / `collectDocumentSymbols`, VS Code 1.143.0).
use nv_syntax::{LanguageRegistry, Symbol, SyntaxState, document_symbols, flatten};
use nv_text::Rope;

fn symbols(text: &str) -> Vec<Symbol> {
    let language = LanguageRegistry::builtin().by_id("css").unwrap();
    let mut state = SyntaxState::new(language, &Rope::from_str(text));
    document_symbols(&mut state)
}

fn outline(symbols: &[Symbol]) -> String {
    flatten(symbols)
        .iter()
        .map(|f| {
            format!(
                "{}{}:{:?}\n",
                "  ".repeat(f.depth),
                f.symbol.name,
                f.symbol.kind
            )
        })
        .collect()
}

#[test]
fn css_outline_lists_selectors_media_keyframes_and_font_face() {
    let syms = symbols(
        ".a, .b { }\n@media (min-width: 600px) { p { } }\n@keyframes spin { }\n@font-face { }\n",
    );
    assert_eq!(
        outline(&syms),
        ".a:Class
.b:Class
@media (min-width: 600px):Module
  p:Class
@keyframes spin:Class
@font-face:Class
"
    );
    // Each range runs from its selector to the end of the rule; the selection is the selector.
    assert_eq!(syms[0].range, 0..10);
    assert_eq!(syms[0].selection_range, 0..2);
    assert_eq!(syms[1].range, 4..10);
    assert_eq!(syms[1].selection_range, 4..6);
    // `@media`'s selection is its query list, `@keyframes`' its name; `@font-face` has none,
    // so it collapses to the start.
    let src = ".a, .b { }\n@media (min-width: 600px) { p { } }\n";
    assert_eq!(&src[syms[2].selection_range.clone()], "(min-width: 600px)");
    assert_eq!(syms[3].selection_range.len(), "spin".len());
    let ff = &syms[4];
    assert_eq!(ff.selection_range, ff.range.start..ff.range.start);
}

#[test]
fn css_outline_nests_rules_under_the_last_selector() {
    assert_eq!(
        outline(&symbols(".a { .b { } }\n")),
        ".a:Class\n  .b:Class\n"
    );
    // The stack pops `.a` when `.b` arrives (its range is not inside `.a`'s block), so the
    // nested rule is a child of `.b` only.
    assert_eq!(
        outline(&symbols(".a, .b { .c { } }\n")),
        ".a:Class\n.b:Class\n  .c:Class\n"
    );
    // Keyframe selectors are not rule sets: not listed.
    assert_eq!(
        outline(&symbols("@keyframes k { from { } 50% { } to { } }\n")),
        "@keyframes k:Class\n"
    );
    // Rules inside an at-rule without a symbol of its own stay at the top.
    assert_eq!(
        outline(&symbols("@supports (display: grid) { .g { } }\n")),
        ".g:Class\n"
    );
}

#[test]
fn css_scope_is_a_module_named_by_its_limits() {
    assert_eq!(
        outline(&symbols(
            "@scope (.card) to (.content) { img { } }\n@scope { p { } }\n"
        )),
        "@scope .card \u{2192} .content:Module\n  img:Class\n@scope:Module\n  p:Class\n"
    );
}
