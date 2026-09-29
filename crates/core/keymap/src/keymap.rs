use crate::{ContextKeys, KeyChord, WhenExpr, parse_key_sequence};
use nv_command::Args;
use serde::Deserialize;

#[derive(Clone, Debug)]
pub struct Binding {
    pub keys: Vec<KeyChord>,
    pub command: String,
    pub when: Option<WhenExpr>,
    pub args: Args,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadReport {
    pub loaded: usize,
    pub removed: usize,
    pub dropped_unregistered: usize,
    pub dropped_invalid: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Resolution {
    Match { command: String, args: Args },
    Pending,
    NoMatch,
}

#[derive(Deserialize)]
struct RawBinding {
    key: Option<String>,
    command: Option<String>,
    when: Option<String>,
    args: Option<serde_json::Value>,
}

/// Bindings in precedence order: index 0 = lowest. Each `load_layer` appends.
#[derive(Debug, Default)]
pub struct Keymap {
    bindings: Vec<Binding>,
}

impl Keymap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn default_macos_json() -> &'static str {
        include_str!("../../../../assets/keymaps/macos.default.json")
    }

    pub fn len(&self) -> usize {
        self.bindings.len()
    }
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    pub fn load_layer(&mut self, json: &str, is_registered: &dyn Fn(&str) -> bool) -> LoadReport {
        let mut report = LoadReport::default();
        let cleaned = nv_jsonc::strip_comments(json);
        let entries: Vec<serde_json::Value> = match serde_json::from_str(&cleaned) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(%err, "keymap layer is not a JSON array; ignoring");
                report.dropped_invalid = 1;
                return report;
            }
        };
        for entry in entries {
            let raw = match serde_json::from_value::<RawBinding>(entry) {
                Ok(raw) => raw,
                Err(err) => {
                    tracing::debug!(%err, "dropping malformed keymap entry");
                    report.dropped_invalid += 1;
                    continue;
                }
            };
            let Some(command) = raw.command else {
                report.dropped_invalid += 1;
                continue;
            };
            let keys = match raw.key.as_deref().map(parse_key_sequence) {
                Some(Ok(k)) => Some(k),
                Some(Err(err)) => {
                    tracing::debug!(key = ?raw.key, %err, "dropping binding with unparsable key");
                    report.dropped_invalid += 1;
                    continue;
                }
                None => None,
            };
            if let Some(target) = command.strip_prefix('-') {
                match self.remove(target, keys.as_deref(), raw.when.as_deref()) {
                    Some(n) => report.removed += n,
                    None => report.dropped_invalid += 1,
                }
                continue;
            }
            let Some(keys) = keys else {
                report.dropped_invalid += 1;
                continue;
            };
            let key = raw.key.unwrap_or_default();
            let when = match raw.when.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
                None => None,
                Some(w) => match WhenExpr::parse(w) {
                    Ok(e) => Some(e),
                    Err(err) => {
                        tracing::debug!(%key, %command, when = w, %err, "dropping binding with unparsable when");
                        report.dropped_invalid += 1;
                        continue;
                    }
                },
            };
            if !is_registered(&command) {
                report.dropped_unregistered += 1;
                continue;
            }
            self.bindings.push(Binding {
                keys,
                command,
                when,
                args: raw.args.map(Args).unwrap_or_else(Args::none),
            });
            report.loaded += 1;
        }
        if report.dropped_unregistered > 0 || report.dropped_invalid > 0 {
            tracing::warn!(
                dropped_unregistered = report.dropped_unregistered,
                dropped_invalid = report.dropped_invalid,
                "keymap layer had bindings that were skipped"
            );
        }
        tracing::info!(?report, "keymap layer loaded");
        report
    }

    /// VS Code `-command` removal: drops earlier bindings of `command` whose keys equal
    /// `keys` (any keys when `None`) and whose `when` is equivalent to `when` (any `when`
    /// when `None` or blank; a binding without `when` never matches a removal that has one).
    /// Returns how many were removed, or `None` when `when` does not parse.
    fn remove(
        &mut self,
        command: &str,
        keys: Option<&[KeyChord]>,
        when: Option<&str>,
    ) -> Option<usize> {
        let when = match when.map(str::trim).filter(|w| !w.is_empty()) {
            None => None,
            Some(w) => Some(WhenExpr::parse(w).ok()?.canonical()),
        };
        let before = self.bindings.len();
        self.bindings.retain(|b| {
            let targeted = b.command == command
                && keys.is_none_or(|k| b.keys == k)
                && when
                    .as_ref()
                    .is_none_or(|w| b.when.as_ref().is_some_and(|bw| bw.canonical() == *w));
            !targeted
        });
        Some(before - self.bindings.len())
    }

    /// Highest-precedence binding whose key sequence starts with `pending + chord`
    /// and whose `when` holds. Exact length → Match; longer → Pending.
    pub fn resolve(&self, pending: &[KeyChord], chord: &KeyChord, ctx: &ContextKeys) -> Resolution {
        let want_len = pending.len() + 1;
        for b in self.bindings.iter().rev() {
            if b.keys.len() < want_len {
                continue;
            }
            if b.keys[..pending.len()] != *pending || b.keys[pending.len()] != *chord {
                continue;
            }
            if let Some(w) = &b.when
                && !w.eval(ctx)
            {
                continue;
            }
            return if b.keys.len() == want_len {
                Resolution::Match {
                    command: b.command.clone(),
                    args: b.args.clone(),
                }
            } else {
                Resolution::Pending
            };
        }
        Resolution::NoMatch
    }

    /// [`Keymap::resolve`] over the chords one keystroke can mean (see
    /// [`crate::KeyboardLayout::chords`]), best first: the first candidate that matches or
    /// starts a chord wins. Returns the resolution and the candidate it used (`None` for
    /// `NoMatch`), which is the chord to remember as pending.
    pub fn resolve_chords(
        &self,
        pending: &[KeyChord],
        candidates: &[KeyChord],
        ctx: &ContextKeys,
    ) -> (Resolution, Option<KeyChord>) {
        for chord in candidates {
            match self.resolve(pending, chord, ctx) {
                Resolution::NoMatch => continue,
                r => return (r, Some(chord.clone())),
            }
        }
        (Resolution::NoMatch, None)
    }

    /// Display strings for a command, highest precedence first.
    pub fn bindings_for(&self, command: &str) -> Vec<String> {
        self.bindings
            .iter()
            .rev()
            .filter(|b| b.command == command)
            .map(|b| {
                b.keys
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }
}
