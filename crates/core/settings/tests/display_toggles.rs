//! The View menu's setting toggles: which setting each command writes.
use nv_settings::{
    Layer, Settings,
    display_toggles::{IDS, change},
};
use serde_json::json;

fn with(user: serde_json::Value) -> Settings {
    let defaults = Layer::defaults();
    let user = Layer::from_value(user).unwrap();
    Settings::from_layers(&[&defaults, &user], None)
}

#[test]
fn each_render_whitespace_command_writes_its_value() {
    for v in ["none", "boundary", "selection", "trailing", "all"] {
        let id = format!("editor.action.renderWhitespace.{v}");
        assert_eq!(
            change(&id, &Settings::default()),
            Some(("editor.renderWhitespace", json!(v)))
        );
    }
}

#[test]
fn toggle_render_whitespace_goes_none_to_all_and_anything_else_to_none() {
    let toggle = |current: &str| {
        let s = with(json!({ "editor.renderWhitespace": current }));
        change("editor.action.toggleRenderWhitespace", &s).map(|(_, v)| v)
    };
    assert_eq!(toggle("none"), Some(json!("all")));
    for other in ["selection", "boundary", "trailing", "all"] {
        assert_eq!(toggle(other), Some(json!("none")), "from {other}");
    }
}

#[test]
fn toggle_control_characters_writes_the_negation() {
    let id = "editor.action.toggleRenderControlCharacter";
    assert_eq!(
        change(id, &Settings::default()),
        Some(("editor.renderControlCharacters", json!(false)))
    );
    let off = with(json!({ "editor.renderControlCharacters": false }));
    assert_eq!(change(id, &off).map(|(_, v)| v), Some(json!(true)));
}

#[test]
fn unknown_ids_are_none_and_ids_has_seven_entries() {
    assert_eq!(change("editor.action.nothing", &Settings::default()), None);
    assert_eq!(
        change(
            "editor.action.renderWhitespace.sometimes",
            &Settings::default()
        ),
        None
    );
    assert_eq!(IDS.len(), 7);
    assert!(
        IDS.iter()
            .all(|id| change(id, &Settings::default()).is_some())
    );
}
