use nv_lsp::on_type::*;
use serde_json::json;

#[test]
fn triggers_come_from_options_and_match_the_typed_character() {
    let t = Triggers::from_options(&json!({
        "firstTriggerCharacter": "}",
        "moreTriggerCharacter": [";", "\n"]
    }))
    .unwrap();
    assert!(t.is_trigger('}') && t.is_trigger(';') && t.is_trigger('\n'));
    assert!(!t.is_trigger('a'));
    assert_eq!(Triggers::from_options(&json!({})), None);
    assert_eq!(Triggers::from_options(&json!(null)), None);
}

#[test]
fn the_params_carry_the_character_and_options() {
    let uri: lsp_types::Uri = "file:///a.rs".parse().unwrap();
    let p = params(uri, lsp_types::Position::new(2, 5), ';', 4, true);
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["ch"], ";");
    assert_eq!(v["position"], json!({"line": 2, "character": 5}));
    assert_eq!(v["options"]["tabSize"], 4);
    assert_eq!(v["options"]["insertSpaces"], true);
}
