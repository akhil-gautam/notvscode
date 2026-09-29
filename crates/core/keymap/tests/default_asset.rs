use nv_keymap::{Keymap, Layer, WhenExpr, parse_key_sequence};

#[test]
fn default_macos_keymap_parses_completely() {
    let json = nv_jsonc::strip_comments(Keymap::default_macos_json());
    let entries: Vec<serde_json::Value> = serde_json::from_str(&json).expect("valid JSON array");
    assert!(entries.len() > 1000, "got {}", entries.len());
    let mut bad_keys = Vec::new();
    let mut bad_when = Vec::new();
    for e in &entries {
        let key = e["key"].as_str().unwrap_or("");
        if let Err(err) = parse_key_sequence(key) {
            bad_keys.push(format!("{key}: {err}"));
        }
        if let Some(w) = e.get("when").and_then(|w| w.as_str())
            && let Err(err) = WhenExpr::parse(w)
        {
            bad_when.push(format!("{w}: {err}"));
        }
    }
    assert!(
        bad_keys.is_empty(),
        "unparsable keys:\n{}",
        bad_keys.join("\n")
    );
    assert!(
        bad_when.is_empty(),
        "unparsable when clauses:\n{}",
        bad_when.join("\n")
    );
}

#[test]
fn default_keymap_loads_with_all_registered() {
    let mut km = Keymap::new();
    let report = km.load_layer(Layer::Default, Keymap::default_macos_json(), &|_| true);
    assert_eq!(report.dropped_invalid, 0);
    assert!(report.loaded > 1000);
}
