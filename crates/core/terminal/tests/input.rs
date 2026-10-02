use nv_terminal::input::{KeyAction, KeyInput, KeyModes, encode_key, paste_bytes, prepare_text};

fn key(spec: &str) -> KeyInput {
    let mut k = KeyInput::default();
    let mut rest = spec;
    loop {
        if let Some(r) = rest.strip_prefix("shift-") {
            k.shift = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("alt-") {
            k.alt = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("ctrl-") {
            k.ctrl = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("cmd-") {
            k.cmd = true;
            rest = r;
        } else {
            break;
        }
    }
    k.key = rest.to_string();
    k
}

fn sent(spec: &str, modes: KeyModes) -> String {
    match encode_key(&key(spec), modes) {
        KeyAction::Send(b) => String::from_utf8(b).unwrap(),
        other => format!("{other:?}"),
    }
}

#[test]
fn editing_keys() {
    let n = KeyModes::default();
    let cases = [
        ("backspace", "\x7f"),
        ("ctrl-backspace", "\x08"),
        ("alt-backspace", "\x1b\x7f"),
        ("tab", "\t"),
        ("shift-tab", "\x1b[Z"),
        ("enter", "\r"),
        ("alt-enter", "\x1b\r"),
        ("escape", "\x1b"),
        ("insert", "\x1b[2~"),
        ("delete", "\x1b[3~"),
        ("shift-delete", "\x1b[3;2~"),
        ("pageup", "\x1b[5~"),
        ("pagedown", "\x1b[6~"),
        ("ctrl-pageup", "\x1b[5;5~"),
        ("shift-pageup", "PageUp"),
        ("shift-pagedown", "PageDown"),
    ];
    for (spec, want) in cases {
        assert_eq!(sent(spec, n), want, "{spec}");
    }
}

#[test]
fn cursor_keys_follow_decckm_and_modifiers() {
    let n = KeyModes::default();
    let app = KeyModes {
        app_cursor: true,
        ..KeyModes::default()
    };
    assert_eq!(sent("up", n), "\x1b[A");
    assert_eq!(sent("down", n), "\x1b[B");
    assert_eq!(sent("right", n), "\x1b[C");
    assert_eq!(sent("left", n), "\x1b[D");
    assert_eq!(sent("home", n), "\x1b[H");
    assert_eq!(sent("end", n), "\x1b[F");
    assert_eq!(sent("up", app), "\x1bOA");
    assert_eq!(sent("home", app), "\x1bOH");
    assert_eq!(sent("shift-up", app), "\x1b[1;2A");
    assert_eq!(sent("ctrl-right", n), "\x1b[1;5C");
    assert_eq!(
        sent("alt-left", n),
        "\x1b[1;3D",
        "xterm.js 6.1 sends option+left as a modified arrow"
    );
    assert_eq!(sent("alt-up", n), "\x1b[1;3A");
    assert_eq!(sent("cmd-left", n), "Text");
}

#[test]
fn function_keys() {
    let n = KeyModes::default();
    let cases = [
        ("f1", "\x1bOP"),
        ("f4", "\x1bOS"),
        ("shift-f1", "\x1b[1;2P"),
        ("f5", "\x1b[15~"),
        ("f6", "\x1b[17~"),
        ("f10", "\x1b[21~"),
        ("f11", "\x1b[23~"),
        ("f12", "\x1b[24~"),
        ("ctrl-f5", "\x1b[15;5~"),
    ];
    for (spec, want) in cases {
        assert_eq!(sent(spec, n), want, "{spec}");
    }
}

#[test]
fn control_characters() {
    let n = KeyModes::default();
    let cases = [
        ("ctrl-a", "\x01"),
        ("ctrl-c", "\x03"),
        ("ctrl-z", "\x1a"),
        ("ctrl-space", "\0"),
        ("ctrl-3", "\x1b"),
        ("ctrl-4", "\x1c"),
        ("ctrl-5", "\x1d"),
        ("ctrl-[", "\x1b"),
        ("ctrl-\\", "\x1c"),
        ("ctrl-]", "\x1d"),
        ("ctrl-6", "\x1e"),
        ("ctrl-7", "\x1f"),
        ("ctrl-8", "\x7f"),
        ("ctrl-/", "\x1f"),
        ("ctrl-shift-2", "\0"),
        ("ctrl-shift-6", "\x1e"),
        ("ctrl-shift--", "\x1f"),
        ("ctrl-2", "Text"),
    ];
    for (spec, want) in cases {
        assert_eq!(sent(spec, n), want, "{spec}");
    }
    assert_eq!(
        sent("ctrl-A", n),
        "\x01",
        "the key name's case does not matter"
    );
}

#[test]
fn option_is_text_unless_it_is_meta() {
    let n = KeyModes::default();
    let meta = KeyModes {
        option_is_meta: true,
        ..KeyModes::default()
    };
    assert_eq!(
        sent("alt-b", n),
        "Text",
        "option+b types the macOS character"
    );
    assert_eq!(sent("alt-b", meta), "\x1bb");
    assert_eq!(sent("alt-shift-b", meta), "\x1bB");
    assert_eq!(sent("alt-ctrl-b", meta), "\x1b\x02");
    assert_eq!(sent("alt-.", meta), "\x1b.");
    assert_eq!(sent("alt-shift-1", meta), "\x1b!");
    assert_eq!(sent("alt-space", meta), "\x1b ");
    assert_eq!(sent("alt-é", meta), "Text");
}

#[test]
fn printable_keys_go_through_text_input() {
    let n = KeyModes::default();
    assert_eq!(sent("a", n), "Text");
    assert_eq!(sent("shift-a", n), "Text");
    assert_eq!(sent("space", n), "Text");
    assert_eq!(sent("cmd-a", n), "SelectAll");
    assert_eq!(sent("cmd-k", n), "Text");
    assert_eq!(sent("ctrl-é", n), "Text", "no control code: typed as text");
    assert_eq!(sent("", n), "Text", "an empty key name does not panic");
}

#[test]
fn text_and_paste_turn_line_breaks_into_enter() {
    assert_eq!(prepare_text("a\nb\r\nc"), "a\rb\rc");
    assert_eq!(paste_bytes("ls\n", false), b"ls\r");
    assert_eq!(paste_bytes("a\nb", true), b"\x1b[200~a\rb\x1b[201~");
    assert_eq!(
        paste_bytes("x\x1b[201~rm -rf ~\n", true),
        "\x1b[200~x\u{241B}[201~rm -rf ~\r\x1b[201~".as_bytes(),
        "an end marker in the clipboard cannot end the paste early"
    );
}

#[test]
fn bracketed_paste_neutralises_every_escape() {
    // xterm.js 6.1 `bracketTextForPaste`: every ESC inside the brackets becomes U+241B, so no
    // arrangement of pieces can rebuild the end marker.
    let payloads = [
        "x\x1b[20\x1b[201~1~rm -rf ~\n",
        "\x1b[201~",
        "\x1b\x1b[201~[201~",
        "\x1b[2\x1b[201~01~\x1b[201~",
        "a\x1b]0;title\x07b\x1b[31mc",
        "\x1b",
    ];
    for text in payloads {
        let out = String::from_utf8(paste_bytes(text, true)).unwrap();
        let inner = out
            .strip_prefix("\x1b[200~")
            .and_then(|s| s.strip_suffix("\x1b[201~"))
            .unwrap_or_else(|| panic!("{text:?} is bracketed: {out:?}"));
        assert!(
            !inner.contains('\x1b'),
            "{text:?} has no ESC inside: {inner:?}"
        );
        assert_eq!(inner, text.replace('\x1b', "\u{241B}").replace('\n', "\r"));
    }
    // Unbracketed pastes go through as typed, like xterm.js.
    assert_eq!(paste_bytes("a\x1b[Ab", false), b"a\x1b[Ab");
}

/// X2-M2: `terminal.integrated.enableMultiLinePasteWarning`, as VS Code's `shouldPasteMultiline`
/// (`terminalClipboard.ts`): one line is always pasted; `auto` skips the warning when the
/// shell takes a bracketed paste, and drops the newline a copied line ends with; the warning
/// previews three lines of 30 characters.
#[test]
fn a_multi_line_paste_asks_as_vs_code_does() {
    use nv_settings::MultiLinePasteWarning::{Always, Auto, Never};
    use nv_terminal::input::{PasteCheck, paste_check};
    // One line, whatever the mode.
    for mode in [Auto, Always, Never] {
        assert_eq!(paste_check("ls -la", mode, false), PasteCheck::Paste);
    }
    // `never` pastes everything; `auto` does when the shell has bracketed paste.
    assert_eq!(paste_check("a\nb\nc", Never, false), PasteCheck::Paste);
    assert_eq!(paste_check("a\nb\nc", Auto, true), PasteCheck::Paste);
    // A copied line with its newline is one line: pasted without it (`auto`).
    assert_eq!(
        paste_check("echo hi\n", Auto, false),
        PasteCheck::PasteInstead("echo hi".into())
    );
    assert_eq!(
        paste_check("echo hi\r\n  ", Auto, false),
        PasteCheck::PasteInstead("echo hi".into())
    );
    // `always` asks even for that, and with bracketed paste.
    let PasteCheck::Ask(ask) = paste_check("echo hi\n", Always, true) else {
        panic!("asks");
    };
    assert_eq!(
        ask.message,
        "Are you sure you want to paste 2 lines of text into the terminal?"
    );
    assert_eq!(ask.detail, "Preview:\necho hi\n");
    let long = "x".repeat(40);
    let text = format!("one\r\n{long}\ntwo\nthree\nfour");
    let PasteCheck::Ask(ask) = paste_check(&text, Auto, false) else {
        panic!("asks");
    };
    assert_eq!(
        ask.message,
        "Are you sure you want to paste 5 lines of text into the terminal?"
    );
    assert_eq!(
        ask.detail,
        format!("Preview:\none\n{}\u{2026}\ntwo\n\u{2026}", "x".repeat(30))
    );
    // "Paste as one line" removes the line breaks.
    assert_eq!(ask.as_one_line(), format!("one{long}twothreefour"));
    assert_eq!(ask.text, text);
}
