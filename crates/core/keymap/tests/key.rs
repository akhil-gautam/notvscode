use nv_keymap::{KeyChord, parse_key_sequence};

fn chord(ctrl: bool, alt: bool, shift: bool, cmd: bool, key: &str) -> KeyChord {
    KeyChord {
        ctrl,
        alt,
        shift,
        cmd,
        key: key.to_string(),
    }
}

#[test]
fn parses_single_chord_with_modifiers_in_any_order() {
    assert_eq!(
        parse_key_sequence("shift+cmd+p").unwrap(),
        vec![chord(false, false, true, true, "p")]
    );
    assert_eq!(
        parse_key_sequence("cmd+shift+P").unwrap(),
        vec![chord(false, false, true, true, "p")]
    );
    assert_eq!(
        parse_key_sequence("ctrl+alt+Down").unwrap(),
        vec![chord(true, true, false, false, "down")]
    );
}

#[test]
fn parses_two_chord_sequence() {
    let seq = parse_key_sequence("cmd+k cmd+s").unwrap();
    assert_eq!(
        seq,
        vec![
            chord(false, false, false, true, "k"),
            chord(false, false, false, true, "s")
        ]
    );
}

#[test]
fn accepts_vscode_aliases() {
    // VS Code accepts "meta" and "win" for cmd, and "escape"/"esc".
    assert!(parse_key_sequence("meta+b").unwrap()[0].cmd);
    assert_eq!(parse_key_sequence("esc").unwrap()[0].key, "escape");
    assert_eq!(parse_key_sequence("Escape").unwrap()[0].key, "escape");
    assert_eq!(parse_key_sequence("cmd+[").unwrap()[0].key, "[");
    assert_eq!(parse_key_sequence("f12").unwrap()[0].key, "f12");
}

#[test]
fn rejects_empty_unknown_modifier_and_trailing_plus() {
    assert!(parse_key_sequence("").is_err());
    assert!(parse_key_sequence("hyper+p").is_err());
    assert!(parse_key_sequence("cmd+").is_err());
    assert!(
        parse_key_sequence("cmd+shift").is_err(),
        "modifier without key"
    );
}

#[test]
fn key_chord_display_is_vscode_order() {
    assert_eq!(
        chord(true, true, true, true, "p").to_string(),
        "ctrl+shift+alt+cmd+p"
    );
    assert_eq!(chord(false, false, false, true, "k").to_string(), "cmd+k");
}
