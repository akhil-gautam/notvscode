use nv_theme::{Rgba, Theme, ThemeKind};

fn theme(json: &str) -> Theme {
    Theme::from_json("t", json, &|_| None).unwrap()
}

fn hex(c: Option<Rgba>) -> Option<String> {
    c.map(|c| c.to_hex())
}

#[test]
fn a_font_style_only_rule_keeps_the_less_specific_foreground() {
    let t = theme(
        r##"{ "tokenColors": [
            { "scope": "markup.heading", "settings": { "foreground": "#a6e22e" } },
            { "scope": "markup.heading.markdown", "settings": { "fontStyle": "bold" } } ] }"##,
    );
    let s = t.style_for_scopes(&["markup.heading.markdown"]);
    assert_eq!(hex(s.foreground).as_deref(), Some("#a6e22e"));
    assert!(s.bold);
}

#[test]
fn a_foreground_only_rule_keeps_the_less_specific_font_style() {
    let t = theme(
        r##"{ "tokenColors": [
            { "scope": "storage", "settings": { "fontStyle": "italic", "foreground": "#010101" } },
            { "scope": "storage.type", "settings": { "foreground": "#020202" } } ] }"##,
    );
    let s = t.style_for_scopes(&["storage.type.rust"]);
    assert_eq!(hex(s.foreground).as_deref(), Some("#020202"));
    assert!(s.italic);
}

#[test]
fn an_empty_font_style_clears_an_inherited_one() {
    let t = theme(
        r##"{ "tokenColors": [
            { "scope": "entity", "settings": { "fontStyle": "bold underline" } },
            { "scope": "entity.name", "settings": { "fontStyle": "" } } ] }"##,
    );
    let s = t.style_for_scopes(&["entity.name.function"]);
    assert!(!s.bold && !s.underline);
    assert!(t.style_for_scopes(&["entity.other"]).bold);
}

#[test]
fn scope_less_rules_are_the_default_for_every_token() {
    let t = theme(
        r##"{ "tokenColors": [
            { "settings": { "foreground": "#f8f8f2" } },
            { "scope": "", "settings": { "fontStyle": "italic" } },
            { "scope": "comment", "settings": { "foreground": "#88846f" } } ] }"##,
    );
    let plain = t.style_for_scopes(&["source.rust"]);
    assert_eq!(hex(plain.foreground).as_deref(), Some("#f8f8f2"));
    assert!(plain.italic);
    assert_eq!(
        hex(t.style_for_scopes(&[]).foreground).as_deref(),
        Some("#f8f8f2"),
        "no scopes at all still gets the default"
    );
    let comment = t.style_for_scopes(&["comment.line"]);
    assert_eq!(hex(comment.foreground).as_deref(), Some("#88846f"));
    assert!(
        comment.italic,
        "font style still comes from the default rule"
    );
}

#[test]
fn malformed_entries_are_skipped_not_fatal() {
    let t = theme(
        r##"{
          "colors": {
            "editor.background": "#101010",
            "a": null, "b": 7, "c": "not-a-color", "d": ["#ffffff"]
          },
          "tokenColors": [
            "just a string",
            { "scope": "keyword", "settings": { "foreground": 12 } },
            { "scope": "string", "settings": { "foreground": "#123456" } },
            { "scope": ["comment", 5], "settings": { "foreground": "#654321" } },
            { "scope": "number" }
          ]
        }"##,
    );
    assert_eq!(t.skipped_entries(), 7);
    assert_eq!(
        hex(t.color("editor.background")).as_deref(),
        Some("#101010")
    );
    assert_eq!(t.color("a"), None);
    assert_eq!(
        hex(t.style_for_scopes(&["string.quoted"]).foreground).as_deref(),
        Some("#123456")
    );
    assert_eq!(
        hex(t.style_for_scopes(&["comment"]).foreground).as_deref(),
        Some("#654321")
    );
    assert_eq!(t.style_for_scopes(&["keyword"]).foreground, None);
}

#[test]
fn a_token_colors_file_path_is_skipped_with_the_colors_kept() {
    let t = theme(r##"{ "colors": { "foreground": "#abcdef" }, "tokenColors": "./x.tmTheme" }"##);
    assert_eq!(t.skipped_entries(), 1);
    assert_eq!(hex(t.color("foreground")).as_deref(), Some("#abcdef"));
}

#[test]
fn skipped_entries_add_up_through_includes() {
    let base = r##"{ "colors": { "x": null } }"##;
    let child = r##"{ "include": "./base.json", "colors": { "y": false } }"##;
    let t = Theme::from_json("t", child, &|n| (n == "./base.json").then(|| base.into())).unwrap();
    assert_eq!(t.skipped_entries(), 2);
}

#[test]
fn monokai_imports_like_vs_code() {
    let t = Theme::from_json(
        "Monokai",
        include_str!("fixtures/monokai-color-theme.json"),
        &|_| None,
    )
    .unwrap();
    assert_eq!(t.kind, ThemeKind::Dark);
    assert_eq!(t.skipped_entries(), 0);
    let color = |k: &str| hex(t.color(k));
    assert_eq!(color("editor.background").as_deref(), Some("#272822"));
    assert_eq!(color("tab.inactiveBackground").as_deref(), Some("#34352f"));
    // Not in the theme: registry defaults resolved against Monokai's own colors.
    assert_eq!(color("tab.activeBackground").as_deref(), Some("#272822"));
    assert_eq!(color("statusBar.foreground").as_deref(), Some("#ffffff"));

    let style = |scope: &str| t.style_for_scopes(&[scope]);
    assert_eq!(
        hex(style("comment.line.double-slash").foreground).as_deref(),
        Some("#88846f")
    );
    assert_eq!(
        hex(style("keyword.control").foreground).as_deref(),
        Some("#f92672")
    );
    let storage_type = style("storage.type.rust");
    assert_eq!(hex(storage_type.foreground).as_deref(), Some("#66d9ef"));
    assert!(storage_type.italic);
    // "User-defined constant" uses a comma-separated scope string.
    assert_eq!(
        hex(style("constant.other.caps").foreground).as_deref(),
        Some("#ae81ff")
    );
    // The scope-less first rule colours everything else.
    assert_eq!(
        hex(style("source.rust").foreground).as_deref(),
        Some("#f8f8f2")
    );
    // "Markup Headings" (fontStyle only) keeps "markup.heading"'s green.
    let heading = style("markup.heading.markdown");
    assert_eq!(hex(heading.foreground).as_deref(), Some("#a6e22e"));
    assert!(heading.bold);
}
