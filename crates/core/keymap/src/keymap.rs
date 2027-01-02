use crate::{ContextKeys, KeyChord, WhenExpr, parse_key_sequence};
use nv_command::Args;
use serde::Deserialize;

/// Which layer a keymap file is: removals (`-command`) only ever remove default bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Default,
    /// What the installed extensions bind: over the defaults, under the user's.
    Extension,
    User,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub keys: Vec<KeyChord>,
    pub command: String,
    pub when: Option<WhenExpr>,
    /// The `when` clause as the file wrote it (trimmed), for display.
    pub when_text: Option<String>,
    pub args: Args,
    pub layer: Layer,
    /// A default binding a user `-command` entry took away; kept so that clearing the user layer
    /// brings it back, and skipped everywhere else.
    pub(crate) removed: bool,
}

/// Whether every branch of the `when` clause `when` needs `terminalFocus`: some `&&` term of
/// it is the bare key (or `== true`). A branch that has it only negated (`!terminalFocus`,
/// `terminalFocus == false`) holds everywhere else, so it is not one.
fn needs_terminal(when: &str) -> bool {
    when.split("||").all(|branch| {
        branch.split("&&").any(|term| {
            let term = term.trim().trim_matches(|c| c == '(' || c == ')').trim();
            let term = term.strip_suffix("== true").map_or(term, str::trim_end);
            term == "terminalFocus"
        })
    })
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

/// A `-command` entry: removes default bindings of `command` whose keys start with `keys`
/// (any keys when `None`) and whose `when` entirely includes `when` (any when `None`).
#[derive(Debug)]
pub(crate) struct Removal {
    pub(crate) command: String,
    pub(crate) keys: Option<Vec<KeyChord>>,
    pub(crate) when: Option<WhenExpr>,
}

impl Removal {
    /// VS Code `_isTargetedForRemoval` with `whenIsEntirelyIncluded(binding.when, when)`: a
    /// removal's when is matched by any binding whose when implies it; a binding without a
    /// when is never matched by a removal with one.
    pub(crate) fn targets(&self, b: &Binding) -> bool {
        b.command == self.command
            && self.keys.as_ref().is_none_or(|k| b.keys.starts_with(k))
            && self.when.as_ref().is_none_or(|w| {
                w.canonical() == "true" || b.when.as_ref().is_some_and(|bw| bw.implies(w))
            })
    }
}

/// Bindings in precedence order: index 0 = lowest. Each `load_layer` appends.
#[derive(Debug, Default)]
pub struct Keymap {
    bindings: Vec<Binding>,
    /// Every removal loaded so far. Like VS Code `handleRemovals` they apply to default
    /// bindings (extensions' are among them) only, wherever the removal and the binding sit in load order.
    removals: Vec<Removal>,
}

impl Keymap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn default_macos_json() -> &'static str {
        include_str!("../../../../assets/keymaps/macos.default.json")
    }

    /// Every binding, lowest precedence first.
    pub fn bindings(&self) -> impl DoubleEndedIterator<Item = &Binding> {
        self.bindings.iter().filter(|b| !b.removed)
    }

    pub fn len(&self) -> usize {
        self.bindings().count()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops the user layer: its bindings and its removals, so the default bindings they took
    /// away are back. For loading `keybindings.json` again.
    pub fn clear_user_layer(&mut self) {
        self.bindings.retain(|b| b.layer != Layer::User);
        self.removals.clear();
        for b in &mut self.bindings {
            b.removed = false;
        }
    }

    /// Makes the bindings of extensions those in `json`, whenever the user's were loaded.
    pub fn set_extension_layer(
        &mut self,
        json: &str,
        is_registered: &dyn Fn(&str) -> bool,
    ) -> LoadReport {
        let all = std::mem::take(&mut self.bindings);
        let all = all.into_iter().filter(|b| b.layer != Layer::Extension);
        let (user, defaults) = all.partition(|b| b.layer == Layer::User);
        self.bindings = defaults;
        let report = self.load_layer(Layer::Extension, json, is_registered);
        let user: Vec<Binding> = user;
        self.bindings.extend(user);
        report
    }

    pub fn load_layer(
        &mut self,
        layer: Layer,
        json: &str,
        is_registered: &dyn Fn(&str) -> bool,
    ) -> LoadReport {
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
                let when = match raw.when.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
                    None => None,
                    Some(w) => match WhenExpr::parse(w) {
                        Ok(e) => Some(e),
                        Err(err) => {
                            tracing::debug!(%command, when = w, %err, "dropping removal with unparsable when");
                            report.dropped_invalid += 1;
                            continue;
                        }
                    },
                };
                self.removals.push(Removal {
                    command: target.to_string(),
                    keys,
                    when,
                });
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
                // A default binding of the terminal that is not implemented here still takes
                // its keys while the terminal has the focus, as in VS Code: it outranks the
                // global binding registered before it, which must not run in its place.
                if layer != Layer::Default || !raw.when.as_deref().is_some_and(needs_terminal) {
                    continue;
                }
            } else {
                report.loaded += 1;
            }
            let when_text = raw
                .when
                .as_deref()
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(str::to_string);
            self.bindings.push(Binding {
                keys,
                command,
                when,
                when_text,
                args: raw.args.map(Args).unwrap_or_else(Args::none),
                layer,
                removed: false,
            });
        }
        report.removed = self.apply_removals();
        if report.dropped_unregistered > 0 || report.dropped_invalid > 0 {
            tracing::warn!(
                dropped_unregistered = report.dropped_unregistered,
                dropped_invalid = report.dropped_invalid,
                "keymap layer had bindings for commands that are not implemented (dropped, or kept for the terminal only), or invalid"
            );
        }
        tracing::info!(?report, "keymap layer loaded");
        report
    }

    /// Takes away every default binding a removal targets; returns how many went now.
    fn apply_removals(&mut self) -> usize {
        let removals = &self.removals;
        let mut gone = 0;
        for b in &mut self.bindings {
            if b.layer != Layer::User && !b.removed && removals.iter().any(|r| r.targets(b)) {
                b.removed = true;
                gone += 1;
            }
        }
        gone
    }

    /// Highest-precedence binding whose key sequence starts with `pending + chord`
    /// and whose `when` holds. Exact length → Match; longer → Pending.
    pub fn resolve(&self, pending: &[KeyChord], chord: &KeyChord, ctx: &ContextKeys) -> Resolution {
        self.resolve_chords(pending, std::slice::from_ref(chord), ctx)
            .0
    }

    /// [`Keymap::resolve`] over the chords one keystroke can mean (see
    /// [`crate::KeyboardLayout::chords`]): the highest-precedence (last-defined) binding that
    /// matches any candidate wins, as in VS Code, where every candidate lands in one dispatch
    /// table. Returns the resolution and the candidate it used (`None` for `NoMatch`), which
    /// is the chord to remember as pending.
    pub fn resolve_chords(
        &self,
        pending: &[KeyChord],
        candidates: &[KeyChord],
        ctx: &ContextKeys,
    ) -> (Resolution, Option<KeyChord>) {
        self.resolve_chords_where(pending, candidates, ctx, &|_| true)
    }

    /// [`Keymap::resolve_chords`] over only the bindings whose command `keep` accepts, as if
    /// the others were not bound (a chord prefix is pending only if a kept binding continues
    /// it).
    pub fn resolve_chords_where(
        &self,
        pending: &[KeyChord],
        candidates: &[KeyChord],
        ctx: &ContextKeys,
        keep: &dyn Fn(&str) -> bool,
    ) -> (Resolution, Option<KeyChord>) {
        let want_len = pending.len() + 1;
        for b in self.bindings.iter().rev().filter(|b| !b.removed) {
            if b.keys.len() < want_len || b.keys[..pending.len()] != *pending {
                continue;
            }
            if !keep(&b.command) {
                continue;
            }
            let Some(chord) = candidates.iter().find(|c| b.keys[pending.len()] == **c) else {
                continue;
            };
            if let Some(w) = &b.when
                && !w.eval(ctx)
            {
                continue;
            }
            let r = if b.keys.len() == want_len {
                Resolution::Match {
                    command: b.command.clone(),
                    args: b.args.clone(),
                }
            } else {
                Resolution::Pending
            };
            return (r, Some(chord.clone()));
        }
        (Resolution::NoMatch, None)
    }

    /// Display strings for a command, highest precedence first.
    pub fn bindings_for(&self, command: &str) -> Vec<String> {
        self.bindings
            .iter()
            .rev()
            .filter(|b| !b.removed && b.command == command)
            .map(display)
            .collect()
    }

    /// The binding a command's label shows (VS Code `lookupPrimaryKeybinding`): from the
    /// highest precedence down, the first whose `when` holds in `ctx`; else the highest
    /// precedence one.
    pub fn primary_binding_for(&self, command: &str, ctx: &ContextKeys) -> Option<String> {
        let mut bindings = self
            .bindings
            .iter()
            .rev()
            .filter(|b| !b.removed && b.command == command);
        let first = bindings.clone().next()?;
        let primary = bindings
            .find(|b| b.when.as_ref().is_none_or(|w| w.eval(ctx)))
            .unwrap_or(first);
        Some(display(primary))
    }
}

/// A binding's keys as display text (`cmd+k cmd+s`).
fn display(b: &Binding) -> String {
    b.keys
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}
