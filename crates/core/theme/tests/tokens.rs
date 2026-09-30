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
    // 4 colors + string rule + non-string fg + the `5` scope item + missing settings.
    assert_eq!(t.skipped_entries(), 8);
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

#[test]
fn non_string_scope_items_and_font_styles_are_skipped_and_counted() {
    let t = theme(
        r##"{ "tokenColors": [
            { "scope": ["comment", 5, null], "settings": { "foreground": "#654321" } },
            { "scope": "keyword", "settings": { "foreground": "#111111", "fontStyle": 3 } },
            { "scope": "keyword.control", "settings": { "fontStyle": "italic" } },
            { "scope": "keyword.control.rust", "settings": { "fontStyle": ["bold"] } } ] }"##,
    );
    assert_eq!(t.skipped_entries(), 4);
    assert_eq!(
        hex(t.style_for_scopes(&["comment.line"]).foreground).as_deref(),
        Some("#654321")
    );
    let k = t.style_for_scopes(&["keyword"]);
    assert_eq!(hex(k.foreground).as_deref(), Some("#111111"));
    assert!(!k.bold && !k.italic, "a non-string fontStyle sets nothing");
    let kc = t.style_for_scopes(&["keyword.control.rust"]);
    assert!(kc.italic, "the less specific fontStyle still applies");
}

#[test]
fn a_non_string_non_array_scope_is_a_default_rule_like_vscode_textmate() {
    // vscode-textmate parseTheme: `i = Array.isArray(o.scope) ? o.scope : [""]`.
    let t = theme(
        r##"{ "tokenColors": [ { "scope": 5, "settings": { "foreground": "#222222" } } ] }"##,
    );
    assert_eq!(t.skipped_entries(), 0);
    assert_eq!(
        hex(t.style_for_scopes(&["anything"]).foreground).as_deref(),
        Some("#222222")
    );
}

#[test]
fn scopes_resolve_leaf_first_per_property_like_the_textmate_scope_stack() {
    // A token whose scopes are, most specific first, storage.type.rust then keyword.other.rust
    // (VS Code's Rust `let`): any rule on the leaf beats a deeper rule on the parent.
    let t = theme(
        r##"{ "tokenColors": [
            { "settings": { "foreground": "#000000" } },
            { "scope": "keyword.other.rust", "settings": { "foreground": "#111111", "fontStyle": "italic" } },
            { "scope": "storage", "settings": { "foreground": "#222222" } } ] }"##,
    );
    let s = t.style_for_scopes(&["storage.type.rust", "keyword.other.rust"]);
    assert_eq!(hex(s.foreground).as_deref(), Some("#222222"));
    assert!(s.italic, "fontStyle falls back to the parent's rule");
    let s = t.style_for_scopes(&["variable.other", "keyword.other.rust"]);
    assert_eq!(hex(s.foreground).as_deref(), Some("#111111"));
    let s = t.style_for_scopes(&["variable.other", "entity.name"]);
    assert_eq!(
        hex(s.foreground).as_deref(),
        Some("#000000"),
        "the scope-less rule is the last resort"
    );
}

#[test]
fn capture_styles_equal_resolving_their_scopes() {
    let monokai = theme(include_str!("fixtures/monokai-color-theme.json"));
    for t in [
        Theme::dark_modern(),
        Theme::dark_2026(),
        Theme::light_2026(),
        monokai,
    ] {
        for c in nv_theme::known_captures() {
            assert_eq!(
                t.style_for_capture(c),
                t.style_for_scopes(nv_theme::scopes_for_capture(c)),
                "{} {c}",
                t.name
            );
        }
        assert_eq!(t.style_for_capture("nope"), t.style_for_scopes(&[]));
    }
}

#[test]
fn dark_2026_function_names_are_not_bold() {
    // Dark 2026's `"markup.heading entity.name"` (bold, #79c0ff) needs a markup.heading
    // ancestor; a lone entity.name token does not have one.
    let t = Theme::dark_2026();
    for capture in ["function", "function.macro", "function.method", "type"] {
        let s = t.style_for_capture(capture);
        assert!(!s.bold, "{capture} is bold");
    }
    assert_eq!(
        hex(t.style_for_capture("function").foreground).as_deref(),
        Some("#d2a8ff")
    );
    assert_eq!(
        hex(t.style_for_capture("type").foreground).as_deref(),
        Some("#4ec9b0"),
        "Dark+'s entity.name.type (through the includes), not the heading rule"
    );
    let heading = t.style_for_scopes(&["entity.name", "markup.heading.markdown"]);
    assert!(heading.bold);
    assert_eq!(hex(heading.foreground).as_deref(), Some("#79c0ff"));
    let lone = t.style_for_scopes(&["entity.name"]);
    assert!(!lone.bold);
    assert_eq!(hex(lone.foreground).as_deref(), Some("#ffa657"));
}

#[test]
fn multi_part_selectors_match_ancestors_in_order_like_vscode_textmate() {
    let t = theme(
        r##"{ "tokenColors": [
            { "scope": "entity", "settings": { "foreground": "#222222" } },
            { "scope": "a b entity.name", "settings": { "fontStyle": "bold" } },
            { "scope": "c > entity.other", "settings": { "fontStyle": "italic" } } ] }"##,
    );
    // Leaf first, then its ancestors innermost first: `a b` needs b inside a.
    let s = t.style_for_scopes(&["entity.name.x", "b.y", "q", "a"]);
    assert!(s.bold);
    assert_eq!(
        hex(s.foreground).as_deref(),
        Some("#222222"),
        "an unset property comes from the main rules"
    );
    assert!(
        !t.style_for_scopes(&["entity.name", "a", "b"]).bold,
        "wrong order"
    );
    assert!(
        !t.style_for_scopes(&["entity.name", "b"]).bold,
        "a is missing"
    );
    assert!(!t.style_for_scopes(&["entity.name"]).bold);
    assert!(
        !t.style_for_scopes(&["entity.name", "bb", "a"]).bold,
        "segments"
    );
    // `>`: the parent must be the immediate one.
    assert!(t.style_for_scopes(&["entity.other", "c"]).italic);
    assert!(!t.style_for_scopes(&["entity.other", "x", "c"]).italic);
}

#[test]
fn a_matching_parent_selector_beats_the_plain_rule_of_its_depth_only() {
    let t = theme(
        r##"{ "tokenColors": [
            { "scope": "markup.heading entity.name", "settings": { "fontStyle": "bold", "foreground": "#111111" } },
            { "scope": "entity.name", "settings": { "foreground": "#222222" } },
            { "scope": "entity.name.function", "settings": { "foreground": "#333333" } } ] }"##,
    );
    // Same depth: the rule with a parent wins, whatever the order.
    let s = t.style_for_scopes(&["entity.name.type", "markup.heading"]);
    assert_eq!(hex(s.foreground).as_deref(), Some("#111111"));
    assert!(s.bold);
    // A deeper plain rule wins outright (vscode-textmate's trie): its unset fontStyle is
    // inherited from the parent scope, not taken from the shallower heading rule.
    let s = t.style_for_scopes(&["entity.name.function", "markup.heading"]);
    assert_eq!(hex(s.foreground).as_deref(), Some("#333333"));
    assert!(!s.bold);
}
