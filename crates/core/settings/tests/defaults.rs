//! The defaults are data (`data/defaults.json`), and they agree with the bundle's.
use nv_settings::{Layer, schema};
use serde_json::Value;

const GOLDEN: &str = include_str!("fixtures/defaults-before-plan7c.json");
const DEFAULTS_JSON: &str = include_str!("../data/defaults.json");

/// Keys whose default deliberately differs from the bundle's (macOS desktop), with the reason.
/// Everything else in `implemented.txt` must equal the schema.
const OVERRIDES: &[(&str, &str)] = &[
    (
        "editor.quickSuggestions",
        "other stays \"on\": 1.140.0's \"offWhenInlineCompletions\" only differs when inline \
         completions are showing, and notvscode has none",
    ),
    (
        "editor.renderFinalNewline",
        "kept \"dimmed\" from before plan 7C; the bundle's `cr?\"dimmed\":\"on\"` has cr = isLinux, \
         so macOS is \"on\" (reported, not changed here: an old key may not change)",
    ),
    (
        "terminal.integrated.cwd",
        "the bundle's default is `void 0` (none); the reader keeps \"\" for none",
    ),
    (
        "terminal.external.osxExec",
        "the bundle's schema default is null, filled in at run time with the platform's terminal \
         (`getDefaultTerminalForPlatforms`: Terminal.app on macOS)",
    ),
    (
        "terminal.integrated.profiles.osx",
        "the bundle's icons are codicon ids the generator cannot evaluate (null in the schema); \
         the paths and arguments are the same",
    ),
];

fn leaves(prefix: &str, value: &Value, out: &mut Vec<(String, Value)>) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (k, v) in map {
                let escaped = k.replace('~', "~0").replace('/', "~1");
                leaves(&format!("{prefix}/{escaped}"), v, out);
            }
        }
        other => out.push((prefix.to_string(), other.clone())),
    }
}

#[test]
fn the_data_table_equals_the_old_literal_for_every_old_key() {
    let golden: Value = serde_json::from_str(GOLDEN).unwrap();
    let now = Layer::defaults().to_value();
    let mut old = Vec::new();
    leaves("", &golden, &mut old);
    assert!(old.len() > 150, "the golden has leaves: {}", old.len());
    for (path, value) in old {
        let found = now.pointer(&path);
        assert_eq!(found, Some(&value), "{path}");
    }
}

#[test]
fn defaults_json_is_valid_and_parsed_once() {
    let parsed: Value = serde_json::from_str(DEFAULTS_JSON).expect("defaults.json is JSON");
    assert!(parsed.as_object().is_some_and(|o| o.len() > 100));
    let (a, b) = (Layer::defaults_static(), Layer::defaults_static());
    assert!(std::ptr::eq(a, b), "the table is parsed once");
    assert_eq!(&Layer::defaults(), a);
}

fn tree_value(tree: &Value, key: &str) -> Option<Value> {
    let mut node = tree;
    for part in key.split('.') {
        node = node.get(part)?;
    }
    Some(node.clone())
}

#[test]
fn every_implemented_default_matches_the_bundles_unless_overridden() {
    let defaults = Layer::defaults().to_value();
    let tree = &defaults["tree"];
    let mut checked = 0;
    for spec in schema::implemented() {
        if let Some((_, reason)) = OVERRIDES.iter().find(|(k, _)| *k == spec.key) {
            assert!(!reason.is_empty());
            continue;
        }
        let ours = tree_value(tree, &spec.key);
        assert_eq!(ours.as_ref(), Some(&spec.default), "{}", spec.key);
        checked += 1;
    }
    assert!(
        checked > 100,
        "{checked} implemented defaults were compared"
    );
    // An override that is no longer different is stale.
    for (key, _) in OVERRIDES {
        let spec = schema::get(key).expect("an override names a schema key");
        assert_ne!(
            tree_value(tree, key).as_ref(),
            Some(&spec.default),
            "{key} is stale"
        );
    }
}

/// The theme keys the shell reads at startup and on every settings change have a default here,
/// so reading them never parses the settings schema (P7C-FWC-I7).
#[test]
fn the_theme_keys_have_the_bundles_defaults() {
    let defaults = Layer::defaults().to_value();
    for key in [
        "window.autoDetectColorScheme",
        "window.autoDetectHighContrast",
        "workbench.colorTheme",
        "workbench.preferredDarkColorTheme",
        "workbench.preferredLightColorTheme",
        "workbench.preferredHighContrastColorTheme",
        "workbench.preferredHighContrastLightColorTheme",
    ] {
        let spec = schema::get(key).expect("a schema key");
        assert_eq!(
            tree_value(&defaults["tree"], key).as_ref(),
            Some(&spec.default),
            "{key}"
        );
    }
}
