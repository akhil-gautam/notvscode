//! The bindings of extensions: over the defaults, under the user's, whatever is loaded last.
use nv_keymap::{ContextKeys, Keymap, Layer, Resolution, parse_key_sequence};

fn runs(keymap: &Keymap, key: &str) -> Option<String> {
    let chord = &parse_key_sequence(key).unwrap()[0];
    match keymap.resolve(&[], chord, &ContextKeys::new()) {
        Resolution::Match { command, .. } => Some(command),
        _ => None,
    }
}

#[test]
fn extensions_are_between_the_defaults_and_the_user() {
    let all = |_: &str| true;
    let mut k = Keymap::new();
    let defaults = r#"[{"key": "f1", "command": "a"}, {"key": "f2", "command": "a"}]"#;
    k.load_layer(Layer::Default, defaults, &all);
    let user = r#"[{"key": "f2", "command": "u"}, {"command": "-gone"}]"#;
    k.load_layer(Layer::User, user, &all);
    let theirs = r#"[{"key": "f1", "command": "x"}, {"key": "f2", "command": "x"},
        {"key": "f3", "command": "gone"}]"#;
    k.set_extension_layer(theirs, &all);
    assert_eq!(runs(&k, "f1").as_deref(), Some("x"));
    assert_eq!(runs(&k, "f2").as_deref(), Some("u"));
    assert_eq!(runs(&k, "f3"), None, "the user took it away");

    k.clear_user_layer();
    assert_eq!(runs(&k, "f2").as_deref(), Some("x"));
    assert_eq!(runs(&k, "f3").as_deref(), Some("gone"));
    k.set_extension_layer("[]", &all);
    assert_eq!(runs(&k, "f1").as_deref(), Some("a"));
    assert_eq!(k.len(), 2);
}
