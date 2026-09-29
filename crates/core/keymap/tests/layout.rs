use nv_keymap::{ContextKeys, KeyboardLayout, Keymap, Layer, PhysicalKey, Resolution};

/// gpui keystroke with cmd held → chord strings, best first.
fn cmd(layout: &KeyboardLayout, key: &str, shift: bool) -> Vec<String> {
    layout
        .chords(key, shift, false, false, true)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// macOS "French" (AZERTY): the digit row types symbols, digits need shift.
fn azerty() -> KeyboardLayout {
    KeyboardLayout::from_rows(&[
        ("1", "&", "1"),
        ("2", "é", "2"),
        ("3", "\"", "3"),
        ("4", "'", "4"),
        ("5", "(", "5"),
        ("6", "§", "6"),
        ("7", "è", "7"),
        ("8", "!", "8"),
        ("9", "ç", "9"),
        ("0", "à", "0"),
        ("-", ")", "°"),
        ("=", "-", "_"),
    ])
}

/// macOS "German" (QWERTZ), the keys the tests press.
fn german() -> KeyboardLayout {
    KeyboardLayout::from_rows(&[
        ("7", "7", "/"),
        ("8", "8", "("),
        ("9", "9", ")"),
        ("-", "ß", "?"),
        ("]", "+", "*"),
        ("/", "-", "_"),
    ])
}

#[test]
fn us_keys_mean_themselves() {
    let us = KeyboardLayout::us();
    // gpui reports shifted punctuation as the shifted character with shift cleared.
    assert_eq!(cmd(&us, "&", false), ["shift+cmd+7"]);
    assert_eq!(cmd(&us, "{", false), ["shift+cmd+["]);
    assert_eq!(cmd(&us, "[", false), ["cmd+["]);
    assert_eq!(cmd(&us, "!", false), ["shift+cmd+1"]);
    assert_eq!(cmd(&us, "/", false), ["cmd+/"]);
    // Letters keep gpui's shift flag; an uppercase letter is the letter with shift.
    assert_eq!(cmd(&us, "p", true), ["shift+cmd+p"]);
    assert_eq!(cmd(&us, "P", false), ["shift+cmd+p"]);
    // Named keys pass through.
    assert_eq!(cmd(&us, "escape", false), ["cmd+escape"]);
    assert_eq!(
        us.chords("f1", false, false, false, false)[0].to_string(),
        "f1"
    );
    assert_eq!(
        us.chords("up", true, true, true, false)[0].to_string(),
        "ctrl+shift+alt+up"
    );
}

#[test]
fn azerty_digit_row_keeps_its_digits() {
    let fr = azerty();
    // cmd+& is the physical 1 key: VS Code runs cmd+1 (it also answers to shift+cmd+7).
    assert_eq!(cmd(&fr, "&", false), ["cmd+1", "shift+cmd+7"]);
    assert_eq!(cmd(&fr, "(", false), ["cmd+5", "shift+cmd+9"]);
    // shift+cmd on the same key: gpui reports "1".
    assert_eq!(cmd(&fr, "1", false), ["shift+cmd+1", "cmd+1"]);
    // Not on the digit row: ")" is shift+0 on US.
    assert_eq!(cmd(&fr, ")", false), ["shift+cmd+0"]);
    // "-" is on another key but still "-".
    assert_eq!(cmd(&fr, "-", false), ["cmd+-"]);
    assert_eq!(cmd(&fr, "_", false), ["shift+cmd+-"]);
}

#[test]
fn german_slash_is_shift_seven() {
    let de = german();
    assert_eq!(cmd(&de, "/", false), ["shift+cmd+7", "cmd+/"]);
    assert_eq!(cmd(&de, "7", false), ["cmd+7"]);
    assert_eq!(cmd(&de, "+", false), ["shift+cmd+="]);
    assert_eq!(cmd(&de, "-", false), ["cmd+-"]);
    // "ß" types nothing a US key types: the chord keeps the character.
    assert_eq!(cmd(&de, "ß", false), ["cmd+ß"]);
}

#[test]
fn the_highest_precedence_binding_among_candidates_wins() {
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[
          { "key": "cmd+/", "command": "editor.action.commentLine" },
          { "key": "cmd+1", "command": "workbench.action.focusFirstEditorGroup" },
          { "key": "shift+cmd+7", "command": "some.other" }
        ]"#,
        &|_| true,
    );
    let ctx = ContextKeys::new();
    let resolve = |layout: &KeyboardLayout, key: &str| {
        let candidates = layout.chords(key, false, false, false, true);
        match km.resolve_chords(&[], &candidates, &ctx) {
            (Resolution::Match { command, .. }, Some(used)) => (command, used.to_string()),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        resolve(&german(), "/"),
        ("some.other".into(), "shift+cmd+7".into()),
        "the last-defined binding among the candidates wins"
    );
    // AZERTY "&" is [cmd+1, shift+cmd+7]: shift+cmd+7 is defined after cmd+1.
    assert_eq!(
        resolve(&azerty(), "&"),
        ("some.other".into(), "shift+cmd+7".into())
    );
    let mut without_shift_7 = Keymap::new();
    without_shift_7.load_layer(
        Layer::Default,
        r#"[{ "key": "cmd+/", "command": "editor.action.commentLine" }]"#,
        &|_| true,
    );
    let candidates = german().chords("/", false, false, false, true);
    assert!(matches!(
        without_shift_7.resolve_chords(&[], &candidates, &ctx),
        (Resolution::Match { command, .. }, Some(_)) if command == "editor.action.commentLine"
    ));
    assert!(matches!(
        km.resolve_chords(
            &[],
            &KeyboardLayout::us().chords("q", false, false, false, true),
            &ctx
        ),
        (Resolution::NoMatch, None)
    ));
}

#[test]
fn layouts_that_switch_while_cmd_is_down_use_the_cmd_table() {
    // Like "Dvorak – QWERTY ⌘": AZERTY while typing, US while cmd is held. With cmd the
    // physical 1 key types "1" unshifted, so gpui's "1" is plain cmd+1.
    let switching = KeyboardLayout::new(
        azerty().keys().to_vec(),
        Some(KeyboardLayout::us().keys().to_vec()),
    );
    assert_eq!(cmd(&switching, "1", false), ["cmd+1"]);
    assert_eq!(cmd(&azerty(), "1", false), ["shift+cmd+1", "cmd+1"]);
    assert_eq!(
        switching.chords("1", false, true, false, false)[0].to_string(),
        "ctrl+shift+1",
        "without cmd the AZERTY table applies"
    );
    assert!(
        switching
            .keys()
            .iter()
            .any(|k: &PhysicalKey| k.code == "1" && k.value == "&"),
        "keys() is the plain table"
    );
}

#[test]
fn a_later_binding_beats_an_earlier_one_on_another_candidate() {
    let ctx = ContextKeys::new();
    let resolve = |km: &Keymap, layout: &KeyboardLayout, key: &str| {
        let candidates = layout.chords(key, false, false, false, true);
        match km.resolve_chords(&[], &candidates, &ctx) {
            (Resolution::Match { command, .. }, Some(used)) => (command, used.to_string()),
            other => panic!("{other:?}"),
        }
    };
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[
          { "key": "shift+cmd+7", "command": "some.other" },
          { "key": "cmd+1", "command": "workbench.action.focusFirstEditorGroup" }
        ]"#,
        &|_| true,
    );
    km.load_layer(
        Layer::User,
        r#"[
          { "key": "cmd+/", "command": "editor.action.commentLine" },
          { "key": "shift+cmd+7", "command": "user.seven" }
        ]"#,
        &|_| true,
    );
    // German "/" is [shift+cmd+7, cmd+/]: the user's shift+cmd+7 is defined last.
    assert_eq!(
        resolve(&km, &german(), "/"),
        ("user.seven".into(), "shift+cmd+7".into())
    );
    // AZERTY "&" is [cmd+1, shift+cmd+7]: the user binding beats the default cmd+1.
    assert_eq!(
        resolve(&km, &azerty(), "&"),
        ("user.seven".into(), "shift+cmd+7".into())
    );

    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[
          { "key": "shift+cmd+7", "command": "some.other" },
          { "key": "cmd+/", "command": "editor.action.commentLine" }
        ]"#,
        &|_| true,
    );
    assert_eq!(
        resolve(&km, &german(), "/"),
        ("editor.action.commentLine".into(), "cmd+/".into()),
        "cmd+/ is defined after shift+cmd+7"
    );
}

#[test]
fn a_chord_sequence_resolves_through_layout_candidates() {
    let mut km = Keymap::new();
    km.load_layer(
        Layer::Default,
        r#"[
          { "key": "cmd+k cmd+/", "command": "editor.foldAllBlockComments" },
          { "key": "cmd+/", "command": "editor.action.commentLine" }
        ]"#,
        &|_| true,
    );
    let ctx = ContextKeys::new();
    let de = german();
    let k = de.chords("k", false, false, false, true);
    let (r, used) = km.resolve_chords(&[], &k, &ctx);
    assert_eq!(r, Resolution::Pending);
    let pending = vec![used.unwrap()];
    let slash = de.chords("/", false, false, false, true);
    match km.resolve_chords(&pending, &slash, &ctx) {
        (Resolution::Match { command, .. }, Some(used)) => {
            assert_eq!(command, "editor.foldAllBlockComments");
            assert_eq!(used.to_string(), "cmd+/");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        km.resolve_chords(&pending, &de.chords("q", false, false, false, true), &ctx),
        (Resolution::NoMatch, None)
    );
}
