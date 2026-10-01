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
    // Keys without a glyph print as VS Code's `KeyCodeUtils.toString` names them (the keyboard
    // mapper's label for every non-printing key): Backspace and Enter stay words, Delete is
    // "Del", Pause is "PauseBreak".
    for (key, label) in [
        ("cmd+backspace", "⌘Backspace"),
        ("shift+alt+delete", "⇧⌥Del"),
        ("pause", "PauseBreak"),
        ("capslock", "CapsLock"),
        ("scrolllock", "ScrollLock"),
        ("numlock", "NumLock"),
        ("contextmenu", "ContextMenu"),
        ("numpad_add", "NumPad_Add"),
        ("numpad3", "NumPad3"),
        ("numpad_decimal", "NumPad_Decimal"),
        ("tab", "Tab"),
        ("shift+space", "⇧Space"),
        ("insert", "Insert"),
        ("home", "Home"),
        ("f13", "F13"),
        ("audiovolumemute", "AudioVolumeMute"),
    ] {
        assert_eq!(mac_label(key), label, "{key}");
    }
    assert_eq!(mac_label("cmd+"), "cmd+", "unparsable strings pass through");
}
