//! Defaults that extensions change (`contributes.configurationDefaults`).
use nv_settings::SettingsStore;
use serde_json::json;

#[test]
fn they_lie_between_the_apps_defaults_and_the_users_settings() {
    let mut store = SettingsStore::new();
    store
        .set_user(Some(r#"{"editor.wordWrap": "on"}"#))
        .unwrap();
    let all = json!([
        {"editor.tabSize": 7, "editor.wordWrap": "off", "[yaml]": {"editor.tabSize": 2}},
        {"editor": {"tabSize": 6}}, "nonsense",
    ]);
    store.set_extension_defaults(all.as_array().unwrap());
    assert_eq!(store.value("editor.tabSize"), Some(json!(6)), "the last");
    assert_eq!(store.for_language("yaml").editor.tab_size, 2);
    assert_eq!(store.value("editor.wordWrap"), Some(json!("on")));
    store.set_extension_defaults(&[]);
    assert_eq!(store.value("editor.tabSize"), Some(json!(4)));
}

#[test]
fn what_the_whole_app_has_is_not_theirs_to_change() {
    let mut store = SettingsStore::new();
    let trust = "security.workspace.trust.enabled";
    let before = store.value(trust);
    assert_eq!(before, Some(json!(true)));
    let flat = json!({trust: false, "[rust]": {trust: false}});
    let nested = json!({"security": {"workspace": {"trust": {"enabled": false}}}});
    store.set_extension_defaults(&[flat, nested]);
    assert_eq!(store.value(trust), before);
}
