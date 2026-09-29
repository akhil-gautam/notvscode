use nv_theme::{ColorRegistry, RegistryType, Rgba, Theme};
use std::collections::HashMap;

/// Every id of VS Code's registry, resolved by VS Code's own algorithm against the theme
/// (`.superpowers/parity-ref/color-registry/evaluate.py --resolve-all`), must match ours.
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
    assert_eq!(hex("tab.inactiveBackground").as_deref(), Some("#202122"));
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
