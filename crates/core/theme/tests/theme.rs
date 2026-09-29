use nv_theme::{Rgba, Theme, ThemeError, ThemeKind};

#[test]
fn rgba_parse_forms() {
    assert_eq!(Rgba::parse("#1F1F1F"), Some(Rgba::rgb(0x1f, 0x1f, 0x1f)));
    assert_eq!(Rgba::parse("#fff"), Some(Rgba::rgb(255, 255, 255)));
    let half = Rgba::parse("#00000080").unwrap();
    assert!((half.a - 128.0 / 255.0).abs() < 1e-6);
    assert_eq!(Rgba::parse("#0f08").unwrap().r, 0.0);
    assert_eq!(Rgba::parse("red"), None);
    assert_eq!(Rgba::parse("#12345"), None);
}

#[test]
fn dark_modern_resolves_include_chain() {
    let t = Theme::dark_modern();
    assert_eq!(t.kind, ThemeKind::Dark);
    // defined in dark_modern.json
    assert_eq!(
        t.color("editor.background"),
        Some(Rgba::rgb(0x1f, 0x1f, 0x1f))
    );
    assert_eq!(
        t.color("activityBar.background"),
        Some(Rgba::rgb(0x18, 0x18, 0x18))
    );
    // token rules come from dark_plus.json / dark_vs.json via include
    assert_eq!(
        t.style_for_scopes(&["comment.line.rust"]).foreground,
        Some(Rgba::rgb(0x6a, 0x99, 0x55))
    );
    assert_eq!(
        t.style_for_scopes(&["entity.name.function.rust"])
            .foreground,
        Some(Rgba::rgb(0xdc, 0xdc, 0xaa))
    );
    assert_eq!(
        t.style_for_scopes(&["keyword.control.rust"]).foreground,
        Some(Rgba::rgb(0xc5, 0x86, 0xc0))
    );
}

#[test]
fn light_modern_loads() {
    let t = Theme::light_modern();
    assert_eq!(t.kind, ThemeKind::Light);
    assert!(t.color("editor.background").is_some());
}

#[test]
fn color_or_fallback() {
    let t = Theme::dark_modern();
    let fb = Rgba::rgb(1, 2, 3);
    assert_eq!(t.color_or("no.such.key", fb), fb);
}

#[test]
fn child_overrides_included_colors_and_rules() {
    let base = r##"{ "colors": { "a": "#000000", "b": "#111111" },
                    "tokenColors": [ { "scope": "keyword", "settings": { "foreground": "#010101" } } ] }"##;
    let child = r##"{ "include": "./base.json", "colors": { "a": "#ffffff" },
                     "tokenColors": [ { "scope": ["keyword.control", "storage"], "settings": { "foreground": "#020202", "fontStyle": "bold italic" } } ] }"##;
    let resolve = |name: &str| (name == "./base.json").then(|| base.to_string());
    let t = Theme::from_json("t", child, &resolve).unwrap();
    assert_eq!(t.color("a"), Some(Rgba::rgb(255, 255, 255)));
    assert_eq!(t.color("b"), Some(Rgba::rgb(0x11, 0x11, 0x11)));
    let s = t.style_for_scopes(&["keyword.control.flow"]);
    assert_eq!(s.foreground, Some(Rgba::rgb(2, 2, 2)));
    assert!(s.bold && s.italic && !s.underline);
    assert_eq!(
        t.style_for_scopes(&["keyword.other"]).foreground,
        Some(Rgba::rgb(1, 1, 1))
    );
    assert_eq!(
        t.style_for_scopes(&["storage.type"]).foreground,
        Some(Rgba::rgb(2, 2, 2))
    );
    assert_eq!(t.style_for_scopes(&["variable"]).foreground, None);
}

#[test]
fn more_specific_scope_wins_over_later_general_rule() {
    let json = r##"{ "tokenColors": [
        { "scope": "entity.name.function", "settings": { "foreground": "#aaaaaa" } },
        { "scope": "entity", "settings": { "foreground": "#bbbbbb" } } ] }"##;
    let t = Theme::from_json("t", json, &|_| None).unwrap();
    assert_eq!(
        t.style_for_scopes(&["entity.name.function.rust"])
            .foreground,
        Some(Rgba::rgb(0xaa, 0xaa, 0xaa))
    );
    assert_eq!(
        t.style_for_scopes(&["entity.name.type"]).foreground,
        Some(Rgba::rgb(0xbb, 0xbb, 0xbb))
    );
}

#[test]
fn comma_separated_scope_string_is_split() {
    let json = r##"{ "tokenColors": [ { "scope": "string, constant.numeric", "settings": { "foreground": "#123456" } } ] }"##;
    let t = Theme::from_json("t", json, &|_| None).unwrap();
    assert_eq!(
        t.style_for_scopes(&["constant.numeric.integer"]).foreground,
        Some(Rgba::rgb(0x12, 0x34, 0x56))
    );
}

#[test]
fn missing_include_is_an_error() {
    let err = Theme::from_json("t", r##"{ "include": "./nope.json" }"##, &|_| None).unwrap_err();
    assert!(matches!(err, ThemeError::MissingInclude(ref n) if n == "./nope.json"));
}

#[test]
fn cyclic_include_is_an_error() {
    let a = r##"{ "include": "./b.json" }"##;
    let b = r##"{ "include": "./a.json" }"##;
    let resolve = move |name: &str| match name {
        "./a.json" => Some(a.to_string()),
        "./b.json" => Some(b.to_string()),
        _ => None,
    };
    let err = Theme::from_json("./a.json", a, &resolve).unwrap_err();
    assert!(matches!(err, ThemeError::CyclicInclude(_)));
}

#[test]
fn invalid_json_is_an_error_not_a_panic() {
    assert!(matches!(
        Theme::from_json("t", "{ nope", &|_| None),
        Err(ThemeError::Json(_))
    ));
}
