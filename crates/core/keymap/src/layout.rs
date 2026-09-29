//! Keyboard-layout-aware chords, ported from VS Code's `MacLinuxKeyboardMapper`.
//!
//! VS Code bindings name US keys (`cmd+1`, `cmd+/`, `shift+cmd+[`). On another layout the
//! same physical key types a different character: on French AZERTY the key left of `2`
//! types `&` (and `1` with shift), on German QWERTZ `/` is shift+`7`. VS Code maps each
//! physical key + shift to the US chords it can mean, from what the key types, so AZERTY
//! cmd+& runs `cmd+1` and German shift+cmd+7 runs `cmd+/`.
//!
//! gpui reports the typed character, not the physical key, so [`KeyboardLayout::chords`]
//! finds the physical key by the character first. The layout table comes from the platform
//! (macOS: `UCKeyTranslate`) or, in tests, from a literal table like [`KeyboardLayout::us`].
use crate::KeyChord;

/// One physical key: its US name (VS Code's key name at that position on a US keyboard)
/// and the characters it types unshifted and with shift on the current layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalKey {
    pub code: &'static str,
    pub value: String,
    pub with_shift: String,
}

/// macOS virtual key code → US key name, for the keys whose character depends on the
/// layout. (Enter, arrows, F-keys, … are layout-independent and never looked up.)
pub const MAC_KEY_CODES: [(u16, &str); 47] = [
    (0, "a"),
    (1, "s"),
    (2, "d"),
    (3, "f"),
    (4, "h"),
    (5, "g"),
    (6, "z"),
    (7, "x"),
    (8, "c"),
    (9, "v"),
    (11, "b"),
    (12, "q"),
    (13, "w"),
    (14, "e"),
    (15, "r"),
    (16, "y"),
    (17, "t"),
    (18, "1"),
    (19, "2"),
    (20, "3"),
    (21, "4"),
    (22, "6"),
    (23, "5"),
    (24, "="),
    (25, "9"),
    (26, "7"),
    (27, "-"),
    (28, "8"),
    (29, "0"),
    (30, "]"),
    (31, "o"),
    (32, "u"),
    (33, "["),
    (34, "i"),
    (35, "p"),
    (37, "l"),
    (38, "j"),
    (39, "'"),
    (40, "k"),
    (41, ";"),
    (42, "\\"),
    (43, ","),
    (44, "/"),
    (45, "n"),
    (46, "m"),
    (47, "."),
    (50, "`"),
];

/// What each US key types unshifted and with shift.
const US: [(&str, char, char); 47] = [
    ("a", 'a', 'A'),
    ("s", 's', 'S'),
    ("d", 'd', 'D'),
    ("f", 'f', 'F'),
    ("h", 'h', 'H'),
    ("g", 'g', 'G'),
    ("z", 'z', 'Z'),
    ("x", 'x', 'X'),
    ("c", 'c', 'C'),
    ("v", 'v', 'V'),
    ("b", 'b', 'B'),
    ("q", 'q', 'Q'),
    ("w", 'w', 'W'),
    ("e", 'e', 'E'),
    ("r", 'r', 'R'),
    ("y", 'y', 'Y'),
    ("t", 't', 'T'),
    ("1", '1', '!'),
    ("2", '2', '@'),
    ("3", '3', '#'),
    ("4", '4', '$'),
    ("6", '6', '^'),
    ("5", '5', '%'),
    ("=", '=', '+'),
    ("9", '9', '('),
    ("7", '7', '&'),
    ("-", '-', '_'),
    ("8", '8', '*'),
    ("0", '0', ')'),
    ("]", ']', '}'),
    ("o", 'o', 'O'),
    ("u", 'u', 'U'),
    ("[", '[', '{'),
    ("i", 'i', 'I'),
    ("p", 'p', 'P'),
    ("l", 'l', 'L'),
    ("j", 'j', 'J'),
    ("'", '\'', '"'),
    ("k", 'k', 'K'),
    (";", ';', ':'),
    ("\\", '\\', '|'),
    (",", ',', '<'),
    ("/", '/', '?'),
    ("n", 'n', 'N'),
    ("m", 'm', 'M'),
    (".", '.', '>'),
    ("`", '`', '~'),
];

/// VS Code `_charCodeToKb`: the US key that types `c`, and whether it needs shift.
fn us_key_for(c: &str) -> Option<(&'static str, bool)> {
    let mut chars = c.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    US.iter().find_map(|(code, v, s)| {
        if *v == c {
            Some((*code, false))
        } else if *s == c {
            Some((*code, true))
        } else {
            None
        }
    })
}

fn is_digit_or_letter(code: &str) -> bool {
    code.len() == 1 && code.as_bytes()[0].is_ascii_alphanumeric()
}

/// US chords (shift, key) one physical key + shift state stands for, newest registration
/// first, as VS Code's `ScanCodeKeyCodeMapper` builds them.
#[derive(Clone, Debug, Default)]
struct Mapping {
    unshifted: Vec<(bool, &'static str)>,
    shifted: Vec<(bool, &'static str)>,
}

impl Mapping {
    /// `registerIfUnknown`: digit and letter targets stack (unless already present); any
    /// other target only lands on a combo that has nothing yet.
    fn register(&mut self, shift: bool, target: (bool, &'static str)) {
        let list = if shift {
            &mut self.shifted
        } else {
            &mut self.unshifted
        };
        if is_digit_or_letter(target.1) {
            if list.contains(&target) {
                return;
            }
        } else if !list.is_empty() {
            return;
        }
        list.insert(0, target);
    }
}

fn build(keys: &[PhysicalKey]) -> Vec<Mapping> {
    let mut maps = vec![Mapping::default(); keys.len()];
    // Characters typed with shift.
    for (key, map) in keys.iter().zip(&mut maps) {
        if key.with_shift == key.value {
            continue;
        }
        if let Some((code, needs_shift)) = us_key_for(&key.with_shift) {
            if needs_shift {
                map.register(true, (true, code));
            } else {
                map.register(true, (false, code));
                map.register(true, (true, code));
            }
        }
    }
    // Characters typed without shift.
    for (key, map) in keys.iter().zip(&mut maps) {
        if let Some((code, needs_shift)) = us_key_for(&key.value) {
            if needs_shift {
                map.register(false, (true, code));
            } else {
                map.register(false, (false, code));
                map.register(true, (true, code));
            }
        }
    }
    // The digit row keeps its digits whatever it types (AZERTY cmd+& is cmd+1).
    for (key, map) in keys.iter().zip(&mut maps) {
        if key.code.len() == 1 && key.code.as_bytes()[0].is_ascii_digit() {
            map.register(false, (false, key.code));
            map.register(true, (true, key.code));
        }
    }
    maps
}

#[derive(Clone, Debug)]
struct Table {
    keys: Vec<PhysicalKey>,
    maps: Vec<Mapping>,
}

impl Table {
    fn new(keys: Vec<PhysicalKey>) -> Table {
        let maps = build(&keys);
        Table { keys, maps }
    }
}

/// A keyboard layout: what each physical key types, without and with cmd held (layouts like
/// "Dvorak – QWERTY ⌘" switch to another layout while cmd is down).
#[derive(Clone, Debug)]
pub struct KeyboardLayout {
    plain: Table,
    cmd: Table,
}

impl KeyboardLayout {
    /// `keys` is the layout without modifiers; `cmd_keys` the layout while cmd is held
    /// (`None`: the same).
    pub fn new(keys: Vec<PhysicalKey>, cmd_keys: Option<Vec<PhysicalKey>>) -> KeyboardLayout {
        let plain = Table::new(keys);
        let cmd = match cmd_keys {
            Some(k) => Table::new(k),
            None => plain.clone(),
        };
        KeyboardLayout { plain, cmd }
    }

    /// US ANSI, where every key means itself.
    pub fn us() -> KeyboardLayout {
        KeyboardLayout::new(
            US.iter()
                .map(|(code, v, s)| PhysicalKey {
                    code,
                    value: v.to_string(),
                    with_shift: s.to_string(),
                })
                .collect(),
            None,
        )
    }

    /// Builds a layout from `(US key name, unshifted, shifted)` rows; keys not listed type
    /// what they type on US.
    pub fn from_rows(rows: &[(&str, &str, &str)]) -> KeyboardLayout {
        let keys = US
            .iter()
            .map(|(code, v, s)| match rows.iter().find(|r| r.0 == *code) {
                Some((_, value, shifted)) => PhysicalKey {
                    code,
                    value: value.to_string(),
                    with_shift: shifted.to_string(),
                },
                None => PhysicalKey {
                    code,
                    value: v.to_string(),
                    with_shift: s.to_string(),
                },
            })
            .collect();
        KeyboardLayout::new(keys, None)
    }

    /// What each physical key types without modifiers.
    pub fn keys(&self) -> &[PhysicalKey] {
        &self.plain.keys
    }

    /// The chords a keystroke can mean, best first. `key` and `shift` are as gpui reports
    /// them on macOS: `key` is the character typed (with shift applied, and `shift` then
    /// cleared, for everything but letters), or a named key (`"escape"`, `"f1"`, `"space"`).
    /// Named keys, letters and characters the layout does not type map to themselves.
    pub fn chords(
        &self,
        key: &str,
        shift: bool,
        ctrl: bool,
        alt: bool,
        cmd: bool,
    ) -> Vec<KeyChord> {
        let chord = |shift: bool, key: &str| KeyChord {
            ctrl,
            alt,
            shift,
            cmd,
            key: key.to_string(),
        };
        let mut chars = key.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        };
        match single {
            None => return vec![chord(shift, key)],
            // gpui already maps letters through the right layer; an uppercase letter is the
            // letter with shift.
            Some(c) if c.is_ascii_alphabetic() => {
                return vec![chord(
                    shift || c.is_ascii_uppercase(),
                    &key.to_ascii_lowercase(),
                )];
            }
            Some(_) => {}
        }
        let table = if cmd { &self.cmd } else { &self.plain };
        let found = table
            .keys
            .iter()
            .position(|k| k.value == key)
            .map(|i| (i, shift))
            .or_else(|| {
                table
                    .keys
                    .iter()
                    .position(|k| k.with_shift == key)
                    .map(|i| (i, true))
            });
        let Some((i, shifted)) = found else {
            return vec![chord(shift, key)];
        };
        let map = &table.maps[i];
        let targets = if shifted {
            &map.shifted
        } else {
            &map.unshifted
        };
        if targets.is_empty() {
            return vec![chord(shift, key)];
        }
        targets.iter().map(|(s, code)| chord(*s, code)).collect()
    }
}
