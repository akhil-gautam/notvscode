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

// Task 24: the minimap.

#[test]
fn toggle_minimap_writes_the_negation() {
    use nv_settings::display_toggles::change;
    let id = "editor.action.toggleMinimap";
    assert_eq!(
        change(id, &Settings::default()),
        Some(("editor.minimap.enabled", json!(false)))
    );
    let off = with(json!({ "editor.minimap.enabled": false }));
    assert_eq!(change(id, &off).map(|(_, v)| v), Some(json!(true)));
}

#[test]
fn the_menu_commands_write_their_value() {
    let set = |id: &str| change(id, &Settings::default());
    assert_eq!(
        set("nv.minimap.size.fill"),
        Some(("editor.minimap.size", json!("fill")))
    );
    assert_eq!(
        set("nv.minimap.size.proportional"),
        Some(("editor.minimap.size", json!("proportional")))
    );
    assert_eq!(
        set("nv.minimap.slider.always"),
        Some(("editor.minimap.showSlider", json!("always")))
    );
    assert_eq!(
        set("nv.minimap.slider.mouseover"),
        Some(("editor.minimap.showSlider", json!("mouseover")))
    );
    assert_eq!(
        set("nv.minimap.side.left"),
        Some(("editor.minimap.side", json!("left")))
    );
    assert_eq!(
        set("nv.minimap.toggleRenderCharacters"),
        Some(("editor.minimap.renderCharacters", json!(false)))
    );
    assert_eq!(set("nv.minimap.size.huge"), None);
}

#[test]
fn config_keys_report_the_current_values() {
    use nv_settings::display_toggles::config_keys;
    let keys = |s: &Settings| {
        config_keys(s)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let d = keys(&Settings::default());
    assert_eq!(d["config.editor.minimap.enabled"], json!(true));
    assert_eq!(d["config.editor.minimap.renderCharacters"], json!(true));
    assert_eq!(d["config.editor.minimap.size"], json!("proportional"));
    assert_eq!(d["config.editor.minimap.showSlider"], json!("mouseover"));
    assert_eq!(d["config.editor.minimap.side"], json!("right"));
    assert_eq!(d["config.editor.stickyScroll.enabled"], json!(true));
    let left = keys(&with(json!({ "editor.minimap.side": "left" })));
    let mut expected = d.clone();
    expected.insert("config.editor.minimap.side", json!("left"));
    assert_eq!(left, expected);
}

#[test]
fn minimap_ids_has_nine_entries_and_all_are_known_to_change() {
    use nv_settings::display_toggles::MINIMAP_IDS;
    assert_eq!(MINIMAP_IDS.len(), 9);
    for id in MINIMAP_IDS {
        assert!(change(id, &Settings::default()).is_some(), "{id}");
    }
}
