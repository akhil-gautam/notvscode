use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
    /// VS Code lowercase key name: "p", "escape", "[", "f1", "space".
    pub key: String,
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("ctrl+")?;
        }
        if self.shift {
            f.write_str("shift+")?;
        }
        if self.alt {
            f.write_str("alt+")?;
        }
        if self.cmd {
            f.write_str("cmd+")?;
        }
        f.write_str(&self.key)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeyParseError {
    #[error("empty key sequence")]
    Empty,
    #[error("unknown modifier `{0}`")]
    UnknownModifier(String),
    #[error("chord `{0}` has no key")]
    MissingKey(String),
}

/// Parse VS Code `key` strings: chords separated by whitespace, parts joined by `+`.
pub fn parse_key_sequence(s: &str) -> Result<Vec<KeyChord>, KeyParseError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(KeyParseError::Empty);
    }
    s.split_whitespace().map(parse_chord).collect()
}

fn parse_chord(s: &str) -> Result<KeyChord, KeyParseError> {
    let mut chord = KeyChord {
        ctrl: false,
        alt: false,
        shift: false,
        cmd: false,
        key: String::new(),
    };
    let parts: Vec<&str> = s.split('+').collect();
    let n = parts.len();
    for (i, part) in parts.iter().enumerate() {
        let lower = part.to_ascii_lowercase();
        let is_last = i == n - 1;
        match lower.as_str() {
            "ctrl" | "control" if !is_last => chord.ctrl = true,
            "alt" | "option" if !is_last => chord.alt = true,
            "shift" if !is_last => chord.shift = true,
            "cmd" | "meta" | "win" | "super" if !is_last => chord.cmd = true,
            "" => return Err(KeyParseError::MissingKey(s.to_string())),
            _ if is_last => chord.key = normalize_key(&lower),
            other => return Err(KeyParseError::UnknownModifier(other.to_string())),
        }
    }
    // "cmd+shift" parses "shift" as the key: reject modifier names used as keys.
    if matches!(
        chord.key.as_str(),
        "ctrl" | "control" | "alt" | "option" | "shift" | "cmd" | "meta" | "win" | "super"
    ) {
        return Err(KeyParseError::MissingKey(s.to_string()));
    }
    Ok(chord)
}

fn normalize_key(k: &str) -> String {
    match k {
        "esc" => "escape".into(),
        "return" => "enter".into(),
        "del" => "delete".into(),
        "pgup" => "pageup".into(),
        "pgdn" | "pgdown" => "pagedown".into(),
        other => other.to_string(),
    }
}

impl KeyChord {
    /// VS Code's macOS UI label: modifier glyphs in the order ⌃⇧⌥⌘, then the key as VS Code
    /// prints it (`KeyCodeUtils.toString`, arrows as ←↑→↓): `shift+cmd+p` → `⇧⌘P`.
    pub fn mac_label(&self) -> String {
        let mut s = String::new();
        for (on, glyph) in [
            (self.ctrl, '⌃'),
            (self.shift, '⇧'),
            (self.alt, '⌥'),
            (self.cmd, '⌘'),
        ] {
            if on {
                s.push(glyph);
            }
        }
        let key = match self.key.as_str() {
            "left" => "←".to_string(),
            "up" => "↑".to_string(),
            "right" => "→".to_string(),
            "down" => "↓".to_string(),
            "pageup" => "PageUp".to_string(),
            "pagedown" => "PageDown".to_string(),
            k if k.len() > 1
                && k.starts_with('f')
                && k[1..].bytes().all(|b| b.is_ascii_digit()) =>
            {
                k.to_ascii_uppercase()
            }
            k => {
                let mut chars = k.chars();
                match chars.next() {
                    Some(c) => c.to_uppercase().chain(chars).collect(),
                    None => String::new(),
                }
            }
        };
        s.push_str(&key);
        s
    }
}

/// The macOS UI label of a `key` string from keybindings.json (`cmd+k cmd+s` → `⌘K ⌘S`).
/// A string that does not parse is returned unchanged.
pub fn mac_label(sequence: &str) -> String {
    match parse_key_sequence(sequence) {
        Ok(chords) => chords
            .iter()
            .map(KeyChord::mac_label)
            .collect::<Vec<_>>()
            .join(" "),
        Err(_) => sequence.to_string(),
    }
}
