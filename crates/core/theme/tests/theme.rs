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
fn light_modern_has_the_vs_code_1_151_1_focus_colours() {
    let t = Theme::light_modern();
    let hex = |k: &str| t.color(k).map(|c| c.to_hex());
    assert_eq!(
        hex("quickInputList.focusBackground").as_deref(),
        Some("#005fb8")
    );
    assert_eq!(
        hex("quickInputList.focusForeground").as_deref(),
        Some("#ffffff")
    );
    assert_eq!(
        hex("quickInputList.focusHighlightForeground").as_deref(),
        Some("#ffffff")
    );
    assert_eq!(
        hex("quickInputList.focusIconForeground").as_deref(),
        Some("#ffffff")
    );
    // Light 2026 overrides these keys itself, so its own focus colours are unchanged.
    let l26 = Theme::light_2026();
    assert_eq!(
        l26.color("quickInputList.focusBackground")
            .map(|c| c.to_hex()),
        Some("#0069cc".to_string())
    );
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

#[test]
fn explicit_type_beats_background_brightness() {
    let json = r##"{ "type": "light", "colors": { "editor.background": "#000000" } }"##;
    let t = Theme::from_json("t", json, &|_| None).unwrap();
    assert_eq!(t.kind, ThemeKind::Light);
}

#[test]
fn inherited_declared_type_beats_child_background() {
    let parent = r##"{ "type": "dark" }"##;
    let child = r##"{ "include": "./parent.json", "colors": { "editor.background": "#FFFFFF" } }"##;
    let resolve = |name: &str| (name == "./parent.json").then(|| parent.to_string());
    let t = Theme::from_json("t", child, &resolve).unwrap();
    assert_eq!(t.kind, ThemeKind::Dark);
}

#[test]
fn undeclared_type_without_background_defaults_to_dark() {
    let t = Theme::from_json("t", r##"{ "colors": { "a": "#ffffff" } }"##, &|_| None).unwrap();
    assert_eq!(t.kind, ThemeKind::Dark);
}

#[test]
fn undeclared_type_infers_light_from_background() {
    let json = r##"{ "colors": { "editor.background": "#FFFFFF" } }"##;
    let t = Theme::from_json("t", json, &|_| None).unwrap();
    assert_eq!(t.kind, ThemeKind::Light);
}

#[test]
fn hc_light_type_is_high_contrast_light() {
    let t = Theme::from_json("t", r##"{ "type": "hc-light" }"##, &|_| None).unwrap();
    assert_eq!(t.kind, ThemeKind::HighContrastLight);
    let t = Theme::from_json("t", r##"{ "type": "hc" }"##, &|_| None).unwrap();
    assert_eq!(t.kind, ThemeKind::HighContrastDark);
}

#[test]
fn include_chain_depth_is_capped() {
    // Every include names a fresh file, so cycle detection never fires.
    let resolve = |name: &str| {
        let n: usize = name
            .trim_start_matches("./")
            .trim_end_matches(".json")
            .parse()
            .ok()?;
        Some(format!(r#"{{ "include": "./{}.json" }}"#, n + 1))
    };
    let err = Theme::from_json("./0.json", r#"{ "include": "./1.json" }"#, &resolve).unwrap_err();
    assert!(matches!(err, ThemeError::IncludeTooDeep(_)));
}

#[test]
fn include_chain_within_cap_loads() {
    // 10 nested includes, well under the cap, ending in a real theme.
    let resolve = |name: &str| {
        let n: usize = name
            .trim_start_matches("./")
            .trim_end_matches(".json")
            .parse()
            .ok()?;
        Some(if n < 10 {
            format!(r#"{{ "include": "./{}.json" }}"#, n + 1)
        } else {
            r#"{ "type": "light" }"#.to_string()
        })
    };
    let t = Theme::from_json("t", r#"{ "include": "./1.json" }"#, &resolve).unwrap();
    assert_eq!(t.kind, ThemeKind::Light);
}

/// Values copied from VS Code 1.139.1's installed theme-defaults (2026-dark.json and the
/// dark_modern.json it includes). Dark 2026 is VS Code's default dark theme.
#[test]
fn dark_2026_matches_vs_code_1_139() {
    let t = Theme::dark_2026();
    assert_eq!(t.kind, ThemeKind::Dark);
    let c = |k: &str| t.color(k);
    // own colors win over the included Dark Modern values
    assert_eq!(c("editor.background"), Some(Rgba::rgb(0x12, 0x13, 0x14)));
    assert_eq!(
        c("tab.inactiveBackground"),
        Some(Rgba::rgb(0x19, 0x1a, 0x1b))
    );
    assert_eq!(c("sideBar.background"), Some(Rgba::rgb(0x19, 0x1a, 0x1b)));
    assert_eq!(
        c("titleBar.activeBackground"),
        Some(Rgba::rgb(0x19, 0x1a, 0x1b))
    );
    // inherited from dark_modern.json (not redefined by 2026-dark.json)
    assert_eq!(
        c("editorGutter.modifiedBackground"),
        Some(Rgba::rgb(0x00, 0x78, 0xd4))
    );
    // token rules still reach dark_plus / dark_vs through the chain
    assert!(
        t.style_for_scopes(&["comment.line.rust"])
            .foreground
            .is_some()
    );
}

#[test]
fn dark_modern_matches_vs_code_1_139() {
    let t = Theme::dark_modern();
    assert_eq!(
        t.color("tab.inactiveBackground"),
        Some(Rgba::rgb(0x18, 0x18, 0x18))
    );
    assert_eq!(
        t.color("editorGroupHeader.tabsBackground"),
        Some(Rgba::rgb(0x18, 0x18, 0x18))
    );
    // Set by the theme itself (1.141.0's tab strip), apart from the tabs background.
    assert_eq!(
        t.color("editorGroupHeader.connectedTabsBackground"),
        Some(Rgba::rgb(0x2b, 0x2b, 0x2b))
    );
}

#[test]
fn light_2026_loads() {
    let t = Theme::light_2026();
    assert_eq!(t.kind, ThemeKind::Light);
    assert_eq!(
        t.color("editor.background"),
        Some(Rgba::rgb(0xff, 0xff, 0xff))
    );
}

#[test]
fn themes_2026_carry_the_vs_code_1_151_1_colors() {
    let hex = |t: &Theme, k: &str| t.color(k).map(|c| c.to_hex());
    let dark = Theme::dark_2026();
    for (k, want) in [
        ("surface.border", "#242526"),
        ("editorGroupHeader.tabsBorder", "#242526"),
        ("agentsPanel.border", "#242526"),
        ("editor.findMatchBorder", "#3994bc"),
        ("editor.placeholder.foreground", "#8c8c8c"),
        ("statusBarItem.errorHoverBackground", "#9f250c"),
        ("statusBarItem.remoteBackground", "#307e9f"),
        ("statusBarItem.remoteHoverBackground", "#2b718f"),
        ("confetti.color1", "#f28b82"),
        ("confetti.color2", "#f2b071"),
        ("confetti.color3", "#e8d17a"),
        ("confetti.color4", "#8fd19e"),
        ("confetti.color5", "#7db7f0"),
        ("confetti.color6", "#bf9ae8"),
        // Cascade from surface.border through registry references.
        ("modernPanel.border", "#242526"),
        ("tab.divider", "#2a2b2c"),
    ] {
        assert_eq!(hex(&dark, k).as_deref(), Some(want), "dark {k}");
    }

    let light = Theme::light_2026();
    for (k, want) in [
        ("editorGroupHeader.connectedTabsBackground", "#f0f0f3"),
        ("tab.divider", "#cecece"),
        ("editor.placeholder.foreground", "#707070"),
        ("textCodeBlock.background", "#ececec"),
        // Removed from 2026-light.json: now the include chain's values.
        ("editorRuler.foreground", "#d3d3d3"),
        ("textPreformat.background", "#0000001f"),
        ("textPreformat.foreground", "#3b3b3b"),
        ("statusBarItem.remoteBackground", "#0069cc"),
        ("statusBarItem.remoteHoverBackground", "#0063c1"),
        ("statusBarItem.remoteHoverForeground", "#ffffff"),
        ("activityBarTop.inactiveForeground", "#606060"),
        ("confetti.color1", "#c85b52"),
        ("confetti.color2", "#bb762b"),
        ("confetti.color3", "#a8861a"),
        ("confetti.color4", "#428a5a"),
        ("confetti.color5", "#3a7dc4"),
        ("confetti.color6", "#8a5ebc"),
    ] {
        assert_eq!(hex(&light, k).as_deref(), Some(want), "light {k}");
    }
    let file: serde_json::Value = serde_json::from_str(&nv_jsonc::strip_comments(include_str!(
        "../../../../assets/themes/2026-light.json"
    )))
    .unwrap();
    let own = file["colors"].as_object().unwrap();
    for k in [
        "editorRuler.foreground",
        "textPreformat.background",
        "textPreformat.foreground",
    ] {
        assert!(!own.contains_key(k), "{k} removed from 2026-light.json");
    }

    // Registry defaults added from 1.151.1: tab.divider follows tab.border, and
    // confetti.color2 follows charts.orange (not minimap.findMatchHighlight).
    let modern = Theme::dark_modern();
    assert_eq!(hex(&modern, "tab.divider"), hex(&modern, "tab.border"));
    assert_eq!(hex(&modern, "charts.orange").as_deref(), Some("#d18616"));
}

#[test]
fn builtin_themes_load_by_id_and_label() {
    for b in nv_theme::BUILTIN_THEMES {
        let t = Theme::builtin(b.id).unwrap_or_else(|| panic!("{} loads", b.id));
        assert_eq!(t.kind, b.kind, "{}", b.id);
        assert_eq!(t.name, b.id);
        assert_eq!(t.skipped_entries(), 0, "{}", b.id);
    }
    assert_eq!(
        Theme::builtin("Dark (Visual Studio)").unwrap().name,
        "Visual Studio Dark"
    );
    assert!(Theme::builtin(nv_theme::DEFAULT_THEME_ID).is_some());
    assert!(Theme::builtin("Solarized Dark").is_some());
    assert!(Theme::builtin("No Such Theme").is_none());
    // The id a setting names, by id or label, without building the theme.
    assert_eq!(
        nv_theme::builtin_theme_id("Dark (Visual Studio)"),
        Some("Visual Studio Dark")
    );
    assert_eq!(nv_theme::builtin_theme_id("Dark+"), Some("Dark+"));
    assert_eq!(
        nv_theme::builtin_theme_id("Solarized Dark"),
        Some("Solarized Dark")
    );
    assert_eq!(nv_theme::builtin_theme_id("No Such Theme"), None);
}

/// VS Code's `rgt` normalises stored theme names before the lookup: settings written for
/// years with "Default Dark+" or "Default Dark Modern" still name a theme.
#[test]
fn legacy_color_theme_names_map_like_vs_codes_migration() {
    for (stored, id) in [
        ("Default Dark Modern", "Dark Modern"),
        ("Default Light Modern", "Light Modern"),
        ("Default Dark+", "Dark+"),
        ("Default Light+", "Light+"),
        ("Experimental Dark", "Dark 2026"),
        ("VS Code Dark", "Dark 2026"),
        ("Experimental Light", "Light 2026"),
        ("VS Code Light", "Light 2026"),
    ] {
        assert_eq!(nv_theme::builtin_theme_id(stored), Some(id), "{stored}");
        assert_eq!(Theme::builtin(stored).unwrap().name, id, "{stored}");
    }
}

#[test]
fn an_unset_colour_draws_as_css_does() {
    let clear = |c: Rgba| c.a == 0.;
    let abyss = Theme::builtin("Abyss").unwrap();
    assert!(abyss.color("widget.border").is_none());
    assert!(clear(abyss.drawn_color("widget.border")));
    assert!(abyss.color("sideBar.foreground").is_none());
    assert_eq!(
        Some(abyss.drawn_color("sideBar.foreground")),
        abyss.color("foreground")
    );
    assert_eq!(
        Some(abyss.drawn_color("editor.background")),
        abyss.color("editor.background")
    );
    assert_eq!(
        abyss.drawn_color("editor.backgruond"),
        Rgba::rgb(0xff, 0x00, 0xff)
    );
    // The one theme type whose lists have no selection fill still shows the selection.
    let hc = Theme::builtin("Default High Contrast").unwrap();
    assert!(clear(hc.drawn_color("toolbar.hoverBackground")));
    let outline = hc.color("contrastActiveBorder").unwrap();
    for key in [
        "list.activeSelectionBackground",
        "list.inactiveSelectionBackground",
    ] {
        assert_eq!(hc.drawn_color(key), Rgba { a: 0.35, ..outline });
    }
}
