//! `editor.bracketPairColorization.*` and `editor.guides.*`.
use nv_settings::{Layer, Settings};
use serde_json::json;

fn read(v: serde_json::Value) -> Settings {
    let layer = Layer::from_value(v).unwrap();
    Settings::from_layers(&[&Layer::defaults(), &layer], None)
}

#[test]
fn defaults_are_vs_code_defaults() {
    let e = Settings::default().editor;
    assert!(e.bracket_pair_colorization.enabled);
    assert!(
        !e.bracket_pair_colorization
            .independent_color_pool_per_bracket_type
    );
    assert!(e.guides.indentation);
    assert!(e.guides.highlight_active_indentation);
}

#[test]
fn the_keys_are_read_from_a_layer() {
    let s = read(json!({
        "editor.bracketPairColorization.enabled": false,
        "editor.bracketPairColorization.independentColorPoolPerBracketType": true,
        "editor.guides.indentation": false,
        "editor.guides.highlightActiveIndentation": false,
    }))
    .editor;
    assert!(!s.bracket_pair_colorization.enabled);
    assert!(
        s.bracket_pair_colorization
            .independent_color_pool_per_bracket_type
    );
    assert!(!s.guides.indentation);
    assert!(!s.guides.highlight_active_indentation);
}

#[test]
fn nested_keys_work_too() {
    let s = read(json!({
        "editor": {"bracketPairColorization": {"enabled": false}, "guides": {"indentation": false}}
    }))
    .editor;
    assert!(!s.bracket_pair_colorization.enabled);
    assert!(!s.guides.indentation);
}

#[test]
fn highlight_active_indentation_takes_a_bool_or_always() {
    let active = |v: serde_json::Value| {
        read(json!({ "editor.guides.highlightActiveIndentation": v }))
            .editor
            .guides
            .highlight_active_indentation
    };
    assert!(active(json!(true)));
    assert!(active(json!("always")));
    assert!(!active(json!(false)));
    // Not one of true, "always" or false: the default.
    assert!(active(json!("sometimes")));
    assert!(active(json!(3)));
}

#[test]
fn a_wrong_type_falls_back_to_the_default_and_is_counted() {
    let s = read(json!({
        "editor.bracketPairColorization.enabled": "no",
        "editor.guides.indentation": 0,
    }));
    assert!(s.editor.bracket_pair_colorization.enabled);
    assert!(s.editor.guides.indentation);
    assert_eq!(s.problems, 2);
}

#[test]
fn a_language_override_wins() {
    let layer = Layer::from_value(json!({
        "[python]": {"editor.guides.indentation": false}
    }))
    .unwrap();
    let python = Settings::from_layers(&[&Layer::defaults(), &layer], Some("python"));
    let rust = Settings::from_layers(&[&Layer::defaults(), &layer], Some("rust"));
    assert!(!python.editor.guides.indentation);
    assert!(rust.editor.guides.indentation);
}
