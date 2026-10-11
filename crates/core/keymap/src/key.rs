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
        // The ISO key, by scan code (`[IntlBackslash]`) or key code (`OEM_102`).
        "[intlbackslash]" | "oem_102" => crate::layout::ISO_KEY_NAME.into(),
        "return" => "enter".into(),
        "del" => "delete".into(),
        "pgup" => "pageup".into(),
        "pgdn" | "pgdown" => "pagedown".into(),
        other => other.to_string(),
    }
}

impl KeyChord {
    /// VS Code's macOS UI label: modifier glyphs in the order ⌃⇧⌥⌘, then the key as VS Code
    /// prints it (`KeyCodeUtils.toString`: arrows as ←↑→↓, the others by name, so Backspace, Enter and
    /// Escape stay words, Delete is `Del`): `shift+cmd+p` → `⇧⌘P`.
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
            // `KeyCodeUtils.toString` names that are not just the key capitalised.
            "delete" => "Del".to_string(),
            "intlbackslash" => crate::layout::ISO_KEY.to_string(),
            "pause" | "pausebreak" => "PauseBreak".to_string(),
            "capslock" => "CapsLock".to_string(),
            "scrolllock" => "ScrollLock".to_string(),
            "numlock" => "NumLock".to_string(),
            "contextmenu" => "ContextMenu".to_string(),
            "audiovolumemute" => "AudioVolumeMute".to_string(),
            "audiovolumeup" => "AudioVolumeUp".to_string(),
            "audiovolumedown" => "AudioVolumeDown".to_string(),
            "mediatracknext" => "MediaTrackNext".to_string(),
            "mediatrackprevious" => "MediaTrackPrevious".to_string(),
            k if k.starts_with("numpad") => {
                let rest = k["numpad".len()..].trim_start_matches('_');
                let mut chars = rest.chars();
                let rest: String = chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect())
                    .unwrap_or_default();
                if rest.chars().all(|c| c.is_ascii_digit()) {
                    format!("NumPad{rest}")
                } else {
                    format!("NumPad_{rest}")
                }
            }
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
