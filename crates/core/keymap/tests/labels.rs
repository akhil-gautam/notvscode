use nv_keymap::mac_label;

#[test]
fn mac_labels_use_vs_code_glyphs_and_order() {
    for (key, label) in [
        ("shift+cmd+p", "⇧⌘P"),
        ("cmd+k cmd+s", "⌘K ⌘S"),
        ("ctrl+shift+alt+cmd+left", "⌃⇧⌥⌘←"),
        ("alt+cmd+[", "⌥⌘["),
        ("cmd+enter", "⌘Enter"),
        ("f1", "F1"),
        ("shift+cmd+pagedown", "⇧⌘PageDown"),
        ("ctrl+`", "⌃`"),
        ("escape", "Escape"),
        ("alt+up", "⌥↑"),
    ] {
        assert_eq!(mac_label(key), label, "{key}");
    }
    assert_eq!(mac_label("cmd+"), "cmd+", "unparsable strings pass through");
}
