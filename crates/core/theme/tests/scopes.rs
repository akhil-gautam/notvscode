use nv_theme::{Rgba, Theme, known_captures, scopes_for_capture};

fn fg(t: &Theme, capture: &str) -> Option<Rgba> {
    t.style_for_capture(capture).foreground
}

#[test]
fn dark_modern_colours_captures_like_vs_code() {
    let t = Theme::dark_modern();
    let hex = |s| Rgba::parse(s);
    assert_eq!(fg(&t, "keyword"), hex("#569CD6"));
    assert_eq!(fg(&t, "keyword.control"), hex("#C586C0"));
    assert_eq!(fg(&t, "function"), hex("#DCDCAA"));
    assert_eq!(fg(&t, "function.macro"), hex("#DCDCAA"));
    assert_eq!(fg(&t, "string"), hex("#CE9178"));
    assert_eq!(fg(&t, "comment"), hex("#6A9955"));
    assert_eq!(fg(&t, "type"), hex("#4EC9B0"));
    assert_eq!(fg(&t, "number"), hex("#B5CEA8"));
    assert_eq!(fg(&t, "variable"), hex("#9CDCFE"));
    assert_eq!(fg(&t, "string.special.key"), hex("#9CDCFE"));
    assert_eq!(fg(&t, "constant"), hex("#4FC1FF"));
    assert_eq!(fg(&t, "boolean"), hex("#569CD6"));
    assert_eq!(
        fg(&t, "punctuation.bracket"),
        None,
        "falls back to editor.foreground"
    );
}

#[test]
fn dark_2026_overrides_apply() {
    let t = Theme::dark_2026();
    assert_eq!(fg(&t, "keyword"), Rgba::parse("#FF7B72"));
    assert_eq!(fg(&t, "string"), Rgba::parse("#A5D6FF"));
}

/// Bundle: extensions/theme-defaults/themes/dark_vs.json (`punctuation.definition.tag`
/// #808080) and dark_plus.json (`entity.name.tag.css`, `entity.other.attribute-name.class.css`
/// #d7ba7d, `support.constant.property-value` #ce9178, `keyword.other.unit` #b5cea8); Dark 2026
/// changes none of them.
#[test]
fn html_and_css_captures_get_dark_plus_colours() {
    for t in [Theme::dark_modern(), Theme::dark_2026()] {
        let hex = |s| Rgba::parse(s);
        assert_eq!(fg(&t, "punctuation.tag"), hex("#808080"), "{}", t.name);
        assert_eq!(fg(&t, "selector.tag"), hex("#D7BA7D"), "{}", t.name);
        assert_eq!(fg(&t, "selector.class"), hex("#D7BA7D"), "{}", t.name);
        assert_eq!(fg(&t, "constant.value"), hex("#CE9178"), "{}", t.name);
        assert_eq!(fg(&t, "number.unit"), hex("#B5CEA8"), "{}", t.name);
    }
}

/// A C/C++ macro name is `entity.name.function.preprocessor`: #569CD6 in both dark themes
/// (Dark Modern's `entity.name.function.preprocessor` rule; Dark 2026 inherits it).
#[test]
fn macro_names_colour_like_vs_code_preprocessor_functions() {
    for t in [Theme::dark_modern(), Theme::dark_2026()] {
        assert_eq!(
            fg(&t, "function.preprocessor"),
            Rgba::parse("#569CD6"),
            "{}",
            t.name
        );
    }
}

/// VS Code's grammars scope ordinary identifiers `variable.other.*` (`variable.other.readwrite.js`,
/// `variable.other.go`, …): Dark 2026 colours `variable` #FFA657 but `variable.other`
/// #C9D1D9, and Dark Modern colours both #9CDCFE (7A2 pre-audit G-03, checked with VS Code
/// 1.143.0's tokenizer on `let y = foo(x)`).
#[test]
fn variables_colour_like_vs_code_readwrite_identifiers() {
    assert_eq!(fg(&Theme::dark_2026(), "variable"), Rgba::parse("#C9D1D9"));
    assert_eq!(
        fg(&Theme::dark_modern(), "variable"),
        Rgba::parse("#9CDCFE")
    );
}

#[test]
fn every_capture_has_scopes_and_unknown_is_empty() {
    assert_eq!(known_captures().count(), 53);
    for c in known_captures() {
        assert!(!scopes_for_capture(c).is_empty(), "{c}");
    }
    assert!(scopes_for_capture("nope").is_empty());
    assert_eq!(
        Theme::dark_modern().style_for_capture("nope").foreground,
        None
    );
}

#[test]
fn storage_captures_colour_like_vs_code_rust_tokens() {
    let monokai = Theme::from_json(
        "Monokai",
        include_str!("fixtures/monokai-color-theme.json"),
        &|_| None,
    )
    .unwrap();
    // Monokai: keyword and storage pink, storage.type cyan italic.
    let st = monokai.style_for_capture("keyword.storage.type");
    assert_eq!(
        st.foreground,
        Rgba::parse("#66D9EF"),
        "let → storage.type.rust"
    );
    assert!(st.italic);
    let sm = monokai.style_for_capture("keyword.storage.modifier");
    assert_eq!(
        sm.foreground,
        Rgba::parse("#F92672"),
        "pub → storage.modifier"
    );
    assert!(!sm.italic, "Monokai's storage rule clears fontStyle");
    assert_eq!(fg(&monokai, "keyword"), Rgba::parse("#F92672"));
    let dm = Theme::dark_modern();
    assert_eq!(fg(&dm, "keyword.storage.type"), Rgba::parse("#569CD6"));
    assert_eq!(fg(&dm, "keyword.storage.modifier"), Rgba::parse("#569CD6"));
}

#[test]
fn regex_escape_capture_colours_like_vs_code_regexp_escape() {
    assert_eq!(
        scopes_for_capture("string.regexp.escape"),
        &["constant.character.escape", "string.regexp"]
    );
    assert_eq!(
        fg(&Theme::dark_modern(), "string.regexp.escape"),
        Rgba::parse("#D7BA7D")
    );
    assert_eq!(
        fg(&Theme::dark_2026(), "string.regexp.escape"),
        Rgba::parse("#7EE787")
    );
}
