//! Keyboard and clipboard input for the program, the way xterm.js encodes it
//! (`Keyboard.ts` `evaluateKeyboardEvent`, `Clipboard.ts`) on macOS. Keys VS Code binds to
//! `workbench.action.terminal.sendSequence` (option+backspace, cmd+backspace, cmd+left, …)
//! never get here: the workbench runs those.

/// A key press, independent of the UI toolkit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyInput {
    /// The key's name: a character (`a`, `1`, `;`) or `enter`, `backspace`, `tab`, `escape`,
    /// `space`, `left`, `right`, `up`, `down`, `home`, `end`, `pageup`, `pagedown`, `insert`,
    /// `delete`, `f1` … `f12`.
    pub key: String,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub cmd: bool,
}

/// Terminal modes that change what keys send.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModes {
    /// DECCKM: arrows, Home and End send `ESC O x`.
    pub app_cursor: bool,
    /// `terminal.integrated.macOptionIsMeta`.
    pub option_is_meta: bool,
}

/// What a key press does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// Send these bytes to the program.
    Send(Vec<u8>),
    /// Not a terminal key: let the text input (and IME) type it, or ignore it.
    Text,
    /// cmd+a.
    SelectAll,
    /// shift+PageUp / shift+PageDown scroll the viewport a page.
    PageUp,
    PageDown,
}

const ESC: &str = "\x1b";

/// US-layout shifted characters of digits and punctuation, for option-as-meta
/// (xterm.js `KEYCODE_KEY_MAPPINGS`).
const SHIFTED: [(char, char); 21] = [
    ('0', ')'),
    ('1', '!'),
    ('2', '@'),
    ('3', '#'),
    ('4', '$'),
    ('5', '%'),
    ('6', '^'),
    ('7', '&'),
    ('8', '*'),
    ('9', '('),
    (';', ':'),
    ('=', '+'),
    (',', '<'),
    ('-', '_'),
    ('.', '>'),
    ('/', '?'),
    ('`', '~'),
    ('[', '{'),
    ('\\', '|'),
    (']', '}'),
    ('\'', '"'),
];

/// xterm's modifier parameter: 1 + shift(1) + alt(2) + ctrl(4) + meta(8).
fn modifier_param(k: &KeyInput) -> u8 {
    1 + (k.shift as u8) + 2 * (k.alt as u8) + 4 * (k.ctrl as u8) + 8 * (k.cmd as u8)
}

fn has_modifiers(k: &KeyInput) -> bool {
    k.shift || k.alt || k.ctrl || k.cmd
}

/// The bytes xterm.js sends for `key` in `modes` (macOS).
pub fn encode_key(k: &KeyInput, modes: KeyModes) -> KeyAction {
    let send = |s: String| KeyAction::Send(s.into_bytes());
    let m = modifier_param(k);
    // Arrows, Home, End: `CSI 1;m x` with modifiers, `SS3 x` in application cursor mode.
    let cursor = |x: char| {
        if has_modifiers(k) {
            send(format!("{ESC}[1;{m}{x}"))
        } else if modes.app_cursor {
            send(format!("{ESC}O{x}"))
        } else {
            send(format!("{ESC}[{x}"))
        }
    };
    let tilde = |n: u8| {
        if has_modifiers(k) {
            send(format!("{ESC}[{n};{m}~"))
        } else {
            send(format!("{ESC}[{n}~"))
        }
    };
    match k.key.as_str() {
        "backspace" => {
            let key = if k.ctrl { "\x08" } else { "\x7f" };
            send(if k.alt {
                format!("{ESC}{key}")
            } else {
                key.to_string()
            })
        }
        "tab" if k.shift => send(format!("{ESC}[Z")),
        "tab" => send("\t".into()),
        "enter" => send(if k.alt {
            format!("{ESC}\r")
        } else {
            "\r".into()
        }),
        "escape" => send(if k.alt {
            format!("{ESC}{ESC}")
        } else {
            ESC.into()
        }),
        "left" | "right" | "up" | "down" if k.cmd => KeyAction::Text,
        "left" => cursor('D'),
        "right" => cursor('C'),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" if !k.shift && !k.ctrl => send(format!("{ESC}[2~")),
        "insert" => KeyAction::Text,
        "delete" => tilde(3),
        "pageup" if k.shift => KeyAction::PageUp,
        "pagedown" if k.shift => KeyAction::PageDown,
        "pageup" if k.ctrl => send(format!("{ESC}[5;{m}~")),
        "pagedown" if k.ctrl => send(format!("{ESC}[6;{m}~")),
        "pageup" => send(format!("{ESC}[5~")),
        "pagedown" => send(format!("{ESC}[6~")),
        "f1" | "f2" | "f3" | "f4" => {
            let x = match k.key.as_str() {
                "f1" => 'P',
                "f2" => 'Q',
                "f3" => 'R',
                _ => 'S',
            };
            if has_modifiers(k) {
                send(format!("{ESC}[1;{m}{x}"))
            } else {
                send(format!("{ESC}O{x}"))
            }
        }
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        key => character_key(k, key, modes),
    }
}

/// Letters, digits, punctuation and space.
fn character_key(k: &KeyInput, key: &str, modes: KeyModes) -> KeyAction {
    let key = if key == "space" { " " } else { key };
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return KeyAction::Text;
    };
    let c = c.to_ascii_lowercase();
    if k.ctrl && !k.shift && !k.alt && !k.cmd {
        let code = match c {
            'a'..='z' => Some(c as u8 - b'a' + 1),
            ' ' => Some(0),
            '3'..='7' => Some(c as u8 - b'3' + 0x1b),
            '8' => Some(0x7f),
            '/' => Some(0x1f),
            '[' => Some(0x1b),
            '\\' => Some(0x1c),
            ']' => Some(0x1d),
            _ => None,
        };
        return code.map_or(KeyAction::Text, |b| KeyAction::Send(vec![b]));
    }
    if modes.option_is_meta && k.alt && !k.cmd {
        let shifted = |c: char| {
            SHIFTED
                .iter()
                .find(|(plain, _)| *plain == c)
                .map(|(_, s)| *s)
        };
        let mut out = vec![0x1b];
        match c {
            'a'..='z' if k.ctrl => out.push(c as u8 - b'a' + 1),
            'a'..='z' if k.shift => out.push(c.to_ascii_uppercase() as u8),
            'a'..='z' => out.push(c as u8),
            ' ' if k.ctrl => out.push(0),
            ' ' => out.push(b' '),
            c => match (shifted(c), k.shift) {
                (Some(s), true) => out.push(s as u8),
                (Some(_), false) => out.push(c as u8),
                (None, _) => return KeyAction::Text,
            },
        }
        return KeyAction::Send(out);
    }
    if k.ctrl && k.shift && !k.alt && !k.cmd {
        return match c {
            '-' => KeyAction::Send(vec![0x1f]),
            '2' => KeyAction::Send(vec![0]),
            '6' => KeyAction::Send(vec![0x1e]),
            _ => KeyAction::Text,
        };
    }
    if k.cmd && !k.alt && !k.ctrl && !k.shift && c == 'a' {
        return KeyAction::SelectAll;
    }
    // Plain and shifted characters, and option characters (macOS's third level), come
    // through the text input so IMEs and dead keys work.
    KeyAction::Text
}

/// Text typed or sent as one line of input: line breaks become Enter (`\r`), like VS Code's
/// `sendText` and xterm.js's `prepareTextForTerminal`.
pub fn prepare_text(text: &str) -> String {
    text.replace("\r\n", "\r").replace('\n', "\r")
}

/// Pasted text: line breaks become `\r`, wrapped in `ESC[200~ … ESC[201~` when the program
/// turned on bracketed paste (and the setting does not ignore it). Inside the brackets every
/// ESC becomes `␛` (U+241B, xterm.js 6.1's `bracketTextForPaste`), so pasted text can neither
/// end the paste early nor send escape sequences.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = prepare_text(text);
    if bracketed {
        format!("{ESC}[200~{}{ESC}[201~", text.replace('\x1b', "\u{241B}")).into_bytes()
    } else {
        text.into_bytes()
    }
}
