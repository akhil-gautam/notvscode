//! Semantic token styles (VS Code `ColorThemeData.getTokenStyle`): the theme's
//! `semanticTokenColors` by selector score, then the registry's default TextMate scopes
//! probed in the theme's `tokenColors`.
use nv_theme::{Rgba, SemanticStyle, Theme};

fn theme(json: &str) -> Theme {
    Theme::from_json("t", json, &|_| None).unwrap()
}

fn hex(s: SemanticStyle) -> Option<String> {
    s.foreground.map(|c: Rgba| c.to_hex())
}

#[test]
fn a_type_takes_its_default_scopes_colour_from_the_token_rules() {
    let t = Theme::dark_modern();
    // `function` probes `entity.name.function` (Dark+ #DCDCAA).
    assert_eq!(
        hex(t.semantic_style("function", &[], "rust")).as_deref(),
        Some("#dcdcaa")
    );
    // `variable.readonly` probes `variable.other.constant` (#4FC1FF) over `variable`.
    assert_eq!(
        hex(t.semantic_style("variable", &["readonly"], "rust")).as_deref(),
        Some("#4fc1ff")
    );
    // No rule for the scope, nor for an unknown type: nothing.
    assert_eq!(
        t.semantic_style("label", &[], "rust"),
        SemanticStyle::default()
    );
    assert_eq!(
        t.semantic_style("lifetime", &[], "rust"),
        SemanticStyle::default()
    );
    assert!(t.semantic_highlighting());
}

#[test]
fn the_themes_semantic_rules_win_by_score() {
    let t = theme(
        r##"{
            "semanticHighlighting": true,
            "tokenColors": [
                { "scope": "entity.name.function", "settings": { "foreground": "#111111", "fontStyle": "italic" } }
            ],
            "semanticTokenColors": {
                "function": "#222222",
                "function.declaration": { "foreground": "#333333" },
                "function:rust": { "fontStyle": "bold" },
                "*.deprecated": { "strikethrough": true },
                "member": "#444444"
            }
        }"##,
    );
    let plain = t.semantic_style("function", &[], "go");
    assert_eq!(hex(plain).as_deref(), Some("#222222"));
    // The font style the semantic rules leave open comes from the default scope.
    assert_eq!((plain.bold, plain.italic), (Some(false), Some(true)));
    assert_eq!(
        hex(t.semantic_style("function", &["declaration"], "go")).as_deref(),
        Some("#333333")
    );
    let rust = t.semantic_style("function", &[], "rust");
    assert_eq!((rust.bold, rust.italic), (Some(true), Some(false)));
    assert_eq!(
        t.semantic_style("variable", &["deprecated"], "go")
            .strikethrough,
        Some(true)
    );
    // `method` is `member`'s super type, not the other way round: it probes
    // `entity.name.function.member`, which the `entity.name.function` rule matches.
    assert_eq!(
        hex(t.semantic_style("member", &[], "go")).as_deref(),
        Some("#444444")
    );
    assert_eq!(
        hex(t.semantic_style("method", &[], "go")).as_deref(),
        Some("#111111")
    );
}

#[test]
fn semantic_highlighting_and_rules_come_through_includes() {
    let base =
        r##"{ "semanticHighlighting": true, "semanticTokenColors": { "type": "#010101" } }"##;
    let t = Theme::from_json(
        "child",
        r##"{ "include": "./base.json", "semanticTokenColors": { "type": "#020202" } }"##,
        &|name| (name == "./base.json").then(|| base.to_string()),
    )
    .unwrap();
    assert!(t.semantic_highlighting());
    assert_eq!(
        hex(t.semantic_style("type", &[], "rust")).as_deref(),
        Some("#020202")
    );
    let off =
        theme(r##"{ "semanticTokenColors": { "type": 5, "*.": "#010101", "enum": "nope" } }"##);
    assert!(!off.semantic_highlighting());
    assert_eq!(off.skipped_entries(), 3);
}

/// The bundle takes whatever follows the last `:` as the language, so `c++` and `c#` are
/// selectors like any other.
#[test]
fn a_selector_may_name_a_language_like_c_plus_plus_or_c_sharp() {
    let t = theme(
        r##"{
            "semanticHighlighting": true,
            "semanticTokenColors": {
                "function:c++": "#111111",
                "class:c#": "#222222"
            }
        }"##,
    );
    assert_eq!(
        hex(t.semantic_style("function", &[], "c++")).as_deref(),
        Some("#111111")
    );
    assert_eq!(
        hex(t.semantic_style("class", &[], "c#")).as_deref(),
        Some("#222222")
    );
    assert_eq!(hex(t.semantic_style("function", &[], "rust")), None);
}
