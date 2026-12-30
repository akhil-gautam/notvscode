use nv_theme::{ColorRegistry, RegistryType, Rgba, Theme};
use std::collections::HashMap;

/// Every id of VS Code's registry, resolved against the theme by
/// `.superpowers/parity-ref/color-registry/evaluate.py --resolve-all` (a port of VS Code's
/// `colorRegistry.ts` / `color.ts`, not VS Code itself), must match ours. The port and
/// registry.rs share their reading of color.ts, so the transforms are also pinned by
/// hand-verified cases below (`transforms_follow_vs_code_arithmetic`,
/// `transform_edge_cases_match_hand_computed_vs_code_values`).
fn assert_matches_vs_code(theme: &Theme, fixture: &str) {
    let expected: HashMap<String, Option<String>> = serde_json::from_str(fixture).unwrap();
    assert_eq!(expected.len(), ColorRegistry::builtin().len());
    let mut wrong = Vec::new();
    for (id, want) in &expected {
        let got = theme.color(id).map(|c| c.to_hex());
        if &got != want {
            wrong.push(format!("{id}: got {got:?}, VS Code {want:?}"));
        }
    }
    wrong.sort();
    assert!(
        wrong.is_empty(),
        "{} mismatches:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn dark_2026_resolves_every_registry_color_like_vs_code() {
    assert_matches_vs_code(
        &Theme::dark_2026(),
        include_str!("fixtures/resolved-dark-2026.json"),
    );
}

#[test]
fn light_2026_resolves_every_registry_color_like_vs_code() {
    assert_matches_vs_code(
        &Theme::light_2026(),
        include_str!("fixtures/resolved-light-2026.json"),
    );
}

#[test]
fn dark_modern_resolves_every_registry_color_like_vs_code() {
    assert_matches_vs_code(
        &Theme::dark_modern(),
        include_str!("fixtures/resolved-dark-modern.json"),
    );
}

#[test]
fn dark_2026_tab_and_shell_colors() {
    let t = Theme::dark_2026();
    let hex = |k: &str| t.color(k).map(|c| c.to_hex());
    // Set by the include chain (Dark 2026's own colors), child over include.
    assert!(t.defines("tab.inactiveBackground"));
    assert_eq!(hex("tab.inactiveBackground").as_deref(), Some("#191a1b"));
    // Not set by any theme file: registry defaults, following references.
    assert!(!t.defines("modernUI.inactiveShellBackground"));
    assert_eq!(
        hex("modernUI.inactiveShellBackground").as_deref(),
        Some("#121314")
    );
    assert_eq!(hex("modernUI.shellBackground").as_deref(), Some("#191a1b"));
    assert_eq!(hex("no.such.color"), None);
}

#[test]
fn default_value_drops_an_inherited_color() {
    let base = r##"{ "colors": { "editor.background": "#101010", "foreground": "#123456" } }"##;
    let child = r##"{ "include": "./base.json", "colors": { "foreground": "default" } }"##;
    let t = Theme::from_json("child", child, &|n| {
        (n == "./base.json").then(|| base.into())
    })
    .unwrap();
    assert!(!t.defines("foreground"));
    assert_eq!(
        t.color("foreground").unwrap().to_hex(),
        "#cccccc",
        "dark default"
    );
    assert_eq!(t.color("editor.background").unwrap().to_hex(), "#101010");
}

#[test]
fn transforms_follow_vs_code_arithmetic() {
    let reg = ColorRegistry::from_json(
        r##"[
          {"id": "base", "defaults": {"dark": "#336699", "light": null, "hcDark": null, "hcLight": null}},
          {"id": "t", "defaults": {"dark": {"op": "transparent", "args": [{"ref": "base"}, 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "l", "defaults": {"dark": {"op": "lighten", "args": [{"ref": "base"}, 0.2]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "d", "defaults": {"dark": {"op": "darken", "args": [{"ref": "base"}, 0.2]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "o", "defaults": {"dark": {"op": "opaque", "args": [{"ref": "t"}, "#000000"]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "one", "defaults": {"dark": {"op": "oneOf", "args": [{"ref": "missing"}, {"ref": "base"}]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "if", "defaults": {"dark": {"op": "ifDefinedThenElse", "args": [{"ref": "set"}, "#010101", "#020202"]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "mix", "defaults": {"dark": {"op": "mix", "args": ["#000000", "#ffffff", 0.25]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "cycle", "defaults": {"dark": {"ref": "cycle"}, "light": null, "hcDark": null, "hcLight": null}}
        ]"##,
    )
    .unwrap();
    let resolve = |theme: &HashMap<String, Rgba>| -> HashMap<String, String> {
        reg.resolve_all(theme, RegistryType::Dark)
            .into_iter()
            .map(|(k, v)| (k, v.to_hex()))
            .collect()
    };
    let r = resolve(&HashMap::new());
    assert_eq!(r["t"], "#33669980");
    assert_eq!(r["l"], "#3d7ab8");
    assert_eq!(r["d"], "#29527a");
    assert_eq!(r["o"], "#19334c", "channels truncate, as `| 0` does");
    assert_eq!(r["one"], "#336699");
    assert_eq!(r["if"], "#020202");
    assert_eq!(r["mix"], "#3f3f3f");
    assert!(
        !r.contains_key("cycle"),
        "a reference cycle resolves to nothing"
    );
    let set = HashMap::from([("set".to_string(), Rgba::rgb(9, 9, 9))]);
    assert_eq!(resolve(&set)["if"], "#010101");
}

/// Expectations computed step by step from VS Code 1.139.1's `color.ts` as shipped in
/// `workbench.desktop.main.js` (`getLighterColor`, `getDarkerColor`, `mix`, `makeOpaque`,
/// `resolveColorValue` cases 3, 4, 5, 7), independently of evaluate.py.
#[test]
fn transform_edge_cases_match_hand_computed_vs_code_values() {
    let reg = ColorRegistry::from_json(
        r##"[
          {"id": "base", "defaults": {"dark": "#336699", "light": null, "hcDark": null, "hcLight": null}},
          {"id": "half", "defaults": {"dark": {"op": "transparent", "args": [{"ref": "base"}, 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "lp.lighter", "defaults": {"dark": {"op": "lessProminent", "args": [{"ref": "base"}, "#ffffff", 0.5, 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "lp.darker", "defaults": {"dark": {"op": "lessProminent", "args": [{"ref": "base"}, "#000000", 0.5, 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "lp.factor0", "defaults": {"dark": {"op": "lessProminent", "args": ["#ffffff", {"ref": "base"}, 0, 1]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "lp.nobg", "defaults": {"dark": {"op": "lessProminent", "args": [{"ref": "base"}, {"ref": "missing"}, 0.5, 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "opaque.nobg", "defaults": {"dark": {"op": "opaque", "args": [{"ref": "half"}, {"ref": "missing"}]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "oneof.none", "defaults": {"dark": {"op": "oneOf", "args": [{"ref": "missing"}, {"ref": "gone"}]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "mix.nowith", "defaults": {"dark": {"op": "mix", "args": ["#ffffff", {"ref": "missing"}, 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "mix.nocolor", "defaults": {"dark": {"op": "mix", "args": [{"ref": "missing"}, "#ffffff"]}, "light": null, "hcDark": null, "hcLight": null}}
        ]"##,
    )
    .unwrap();
    let r: HashMap<String, String> = reg
        .resolve_all(&HashMap::new(), RegistryType::Dark)
        .into_iter()
        .map(|(k, v)| (k, v.to_hex()))
        .collect();
    // #336699: HSLA(210, 0.5, 0.4), relative luminance 0.1251; white 1, black 0.
    // Darker than white → getLighterColor: factor 0.5 * (1 - 0.1251) / 1 = 0.43745,
    // l = 0.4 + 0.4 * 0.43745 → 0.575 → rgb(92, 147, 201); then transparent(0.5).
    assert_eq!(r["lp.lighter"], "#5c93c980");
    // Not darker than black → getDarkerColor: factor 0.5 * (0.1251 - 0) / 0.1251 = 0.5,
    // l = 0.2 → p = 2 * 0.2 - 0.3 = 0.0999… → r = round(25.4999…) = 25.
    assert_eq!(r["lp.darker"], "#19334d80");
    // White is lighter than #336699 → getDarkerColor with factor `0 || 0.5`:
    // 0.5 * (1 - 0.1251) / 1 = 0.43745, l = 1 - 0.43745 → 0.563 → grey 144.
    assert_eq!(r["lp.factor0"], "#909090");
    // No background: `value.transparent(factor * transparency)` = alpha 0.25 → 0x40.
    assert_eq!(r["lp.nobg"], "#33669940");
    // opaque without a background is the value as is (alpha kept).
    assert_eq!(r["opaque.nobg"], "#33669980");
    // oneOf with nothing defined is undefined.
    assert!(!r.contains_key("oneof.none"));
    // A missing mix operand is Color.transparent (0, 0, 0, 0); the ratio defaults to 0.5.
    // r = 255 + (0 - 255) * 0.5 = 127.5 → `| 0` = 127; a = 0.5.
    assert_eq!(r["mix.nowith"], "#7f7f7f80");
    assert_eq!(r["mix.nocolor"], "#7f7f7f80");
}

#[test]
fn hc_find_defaults_follow_vs_code_1_151_1() {
    let hex = |t: &Theme, k: &str| t.color(k).map(|c| c.to_hex());
    let dark = Theme::builtin("Default High Contrast").unwrap();
    assert_eq!(
        hex(&dark, "editor.findMatchBackground").as_deref(),
        Some("#914f0e")
    );
    assert_eq!(
        hex(&dark, "editor.findMatchHighlightBackground").as_deref(),
        Some("#f3851859")
    );
    assert_eq!(
        hex(&dark, "editor.findMatchForeground").as_deref(),
        Some("#ffffff")
    );
    assert_eq!(
        hex(&dark, "editor.findMatchHighlightForeground").as_deref(),
        Some("#ffffff")
    );

    let light = Theme::builtin("Default High Contrast Light").unwrap();
    assert_eq!(
        hex(&light, "editor.findMatchBackground").as_deref(),
        Some("#4f98d1")
    );
    assert_eq!(
        hex(&light, "editor.findMatchHighlightBackground").as_deref(),
        Some("#006bbd59")
    );
    assert_eq!(
        hex(&light, "editor.findMatchForeground").as_deref(),
        Some("#000000")
    );
    assert_eq!(
        hex(&light, "editor.findMatchHighlightForeground").as_deref(),
        Some("#000000")
    );
}

#[test]
fn set_alpha_sets_alpha_to_the_value_not_multiplies_it() {
    // VS Code 1.151.1 colorRegistry.ts case 8 (`op: 8` builder `{ value, opacity }`): `new
    // RGBA(r, g, b, opacity)` — opacity is set directly, unlike `transparent` (case 2).
    let reg = ColorRegistry::from_json(
        r##"[
          {"id": "half", "defaults": {"dark": {"op": "transparent", "args": ["#336699", 0.5]}, "light": null, "hcDark": null, "hcLight": null}},
          {"id": "set", "defaults": {"dark": {"op": "setAlpha", "args": [{"ref": "half"}, 0.8]}, "light": null, "hcDark": null, "hcLight": null}}
        ]"##,
    )
    .unwrap();
    let r = reg.resolve_all(&HashMap::new(), RegistryType::Dark);
    assert_eq!(
        r.get("half").map(|c| c.to_hex()).as_deref(),
        Some("#33669980"),
        "input alpha is 0.5"
    );
    assert_eq!(
        r.get("set").map(|c| c.to_hex()).as_deref(),
        Some("#336699cc"),
        "0.5 set to 0.8 is 0.8, not 0.4"
    );
    assert!((r["set"].a - 0.8).abs() < 1e-6);
}

#[test]
fn minimap_find_match_highlight_default_matches_vs_code_1_151_1() {
    let hex = |t: Theme| t.color("minimap.findMatchHighlight").map(|c| c.to_hex());
    assert_eq!(hex(Theme::dark_2026()).as_deref(), Some("#3a94bccc"));
    assert_eq!(hex(Theme::light_2026()).as_deref(), Some("#0069cccc"));
    assert_eq!(hex(Theme::dark_modern()).as_deref(), Some("#d18616cc"));
    assert_eq!(
        hex(Theme::builtin("Default High Contrast").unwrap()).as_deref(),
        Some("#f38518")
    );
    assert_eq!(
        hex(Theme::builtin("Default High Contrast Light").unwrap()).as_deref(),
        Some("#006bbd")
    );
}

#[test]
fn to_hex_rounds_alpha_like_vs_code() {
    assert_eq!(Rgba::parse("#ABCDEF").unwrap().to_hex(), "#abcdef");
    assert_eq!(Rgba::parse("#abcdef80").unwrap().to_hex(), "#abcdef80");
    assert_eq!(Rgba::parse("#abcdefff").unwrap().to_hex(), "#abcdef");
    let c = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.7,
    };
    assert_eq!(c.to_hex(), "#000000b3", "0.7 × 255 = 178.5 rounds up");
}
