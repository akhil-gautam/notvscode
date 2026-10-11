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
/// and the characters it types on the current layout: unshifted, with shift, and on the
/// option layers (VS Code's `withAltGr` and `withShiftAltGr`; AltGr is the chord ctrl+alt).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhysicalKey {
    pub code: &'static str,
    pub value: String,
    pub with_shift: String,
    pub with_alt_gr: String,
    pub with_shift_alt_gr: String,
}

/// The ISO key, left of `z` on ISO keyboards (VS Code's scan code `IntlBackslash`, key code
/// `OEM_102`). It has no name on a US keyboard, so a binding names it by scan code.
pub const ISO_KEY: &str = "IntlBackslash";
/// How a chord's key spells it (keys of a chord are lower case).
pub const ISO_KEY_NAME: &str = "intlbackslash";

/// macOS virtual key code → US key name, for the keys whose character depends on the
/// layout. (Enter, arrows, F-keys, … are layout-independent and never looked up.)
pub const MAC_KEY_CODES: [(u16, &str); 48] = [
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
    (10, "IntlBackslash"),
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

fn iso_key(layers: [&str; 4]) -> PhysicalKey {
    PhysicalKey {
        code: ISO_KEY,
        value: layers[0].to_string(),
        with_shift: layers[1].to_string(),
        with_alt_gr: layers[2].to_string(),
        with_shift_alt_gr: layers[3].to_string(),
    }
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
    /// What ctrl+alt (AltGr) and ctrl+shift+alt on this key stand for: the US chord of the
    /// character the option layer types (`withAltGr`, `withShiftAltGr`).
    alt_gr: Vec<(bool, &'static str)>,
    shift_alt_gr: Vec<(bool, &'static str)>,
}

/// `registerIfUnknown`: digit and letter targets stack (unless already present); any other
/// target only lands on a combo that has nothing yet.
fn register_into(list: &mut Vec<(bool, &'static str)>, target: (bool, &'static str)) {
    if is_digit_or_letter(target.1) {
        if list.contains(&target) {
            return;
        }
    } else if !list.is_empty() {
        return;
    }
    list.insert(0, target);
}

impl Mapping {
    fn register(&mut self, shift: bool, target: (bool, &'static str)) {
        register_into(
            if shift {
                &mut self.shifted
            } else {
                &mut self.unshifted
            },
            target,
        );
    }
}

fn build(keys: &[PhysicalKey]) -> Vec<Mapping> {
    let mut maps = vec![Mapping::default(); keys.len()];
    // The option layers first (the bundle registers them before the others, and the first
    // registration of a combo wins), scan codes in descending order. A layer character that
    // equals a lower layer's, or that no US key types, registers nothing.
    for (key, map) in keys.iter().zip(&mut maps).rev() {
        let (c, a, s, v) = (
            &key.with_shift_alt_gr,
            &key.with_alt_gr,
            &key.with_shift,
            &key.value,
        );
        if c == a || c == s || c == v {
            continue;
        }
        if let Some((code, needs_shift)) = us_key_for(c) {
            register_into(&mut map.shift_alt_gr, (needs_shift, code));
        }
    }
    for (key, map) in keys.iter().zip(&mut maps).rev() {
        if key.with_alt_gr == key.with_shift || key.with_alt_gr == key.value {
            continue;
        }
        if let Some((code, needs_shift)) = us_key_for(&key.with_alt_gr) {
            register_into(&mut map.alt_gr, (needs_shift, code));
        }
    }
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
                    ..Default::default()
                })
                .chain([iso_key(["", "", "", ""])])
                .collect(),
            None,
        )
    }

    /// Builds a layout from `(US key name, unshifted, shifted)` rows; keys not listed type
    /// what they type on US.
    pub fn from_rows(rows: &[(&str, &str, &str)]) -> KeyboardLayout {
        let rows: Vec<(&str, [&str; 4])> = rows
            .iter()
            .map(|(k, v, s)| (*k, [*v, *s, "", ""]))
            .collect();
        KeyboardLayout::from_rows4(&rows)
    }

    /// Like [`KeyboardLayout::from_rows`] with all four layers per key: `(US key name,
    /// [value, shift, alt_gr, shift_alt_gr])`. The ISO key is named [`ISO_KEY`]; it types
    /// nothing unless listed.
    pub fn from_rows4(rows: &[(&str, [&str; 4])]) -> KeyboardLayout {
        let row = |code: &str| rows.iter().find(|r| r.0 == code).map(|r| r.1);
        let mut keys: Vec<PhysicalKey> = US
            .iter()
            .map(|(code, v, s)| match row(code) {
                Some(layers) => PhysicalKey {
                    code,
                    value: layers[0].to_string(),
                    with_shift: layers[1].to_string(),
                    with_alt_gr: layers[2].to_string(),
                    with_shift_alt_gr: layers[3].to_string(),
                },
                None => PhysicalKey {
                    code,
                    value: v.to_string(),
                    with_shift: s.to_string(),
                    ..Default::default()
                },
            })
            .collect();
        keys.push(iso_key(row(ISO_KEY).unwrap_or_default()));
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
        let mut chords: Vec<KeyChord> = if targets.is_empty() {
            vec![chord(shift, key)]
        } else {
            targets.iter().map(|(s, code)| chord(*s, code)).collect()
        };
        // The ISO key can be bound by its scan code, `[IntlBackslash]`.
        if table.keys[i].code == ISO_KEY {
            chords.push(chord(shifted, ISO_KEY_NAME));
        }
        chords
    }

    /// The US chords that ctrl+alt (ctrl+shift+alt with `shift`) on the physical key that
    /// types `key` stands for, best first; empty when the key has no AltGr registration. The
    /// chord is the character the option layer types, so it carries no ctrl or alt.
    pub fn alt_gr_chords(&self, key: &str, shift: bool) -> Vec<KeyChord> {
        let lower = key.to_lowercase();
        let found = self
            .plain
            .keys
            .iter()
            .position(|k| k.value == key || k.value == lower)
            .map(|i| (i, shift))
            .or_else(|| {
                self.plain
                    .keys
                    .iter()
                    .position(|k| !k.with_shift.is_empty() && k.with_shift == key)
                    .map(|i| (i, true))
            });
        let Some((i, shifted)) = found else {
            return Vec::new();
        };
        let map = &self.plain.maps[i];
        let targets = if shifted {
            &map.shift_alt_gr
        } else {
            &map.alt_gr
        };
        targets
            .iter()
            .map(|(s, code)| KeyChord {
                ctrl: false,
                alt: false,
                shift: *s,
                cmd: false,
                key: code.to_string(),
            })
            .collect()
    }
}
