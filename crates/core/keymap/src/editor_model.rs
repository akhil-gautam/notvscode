//! The data behind the Keyboard Shortcuts editor (VS Code's `KeybindingsEditorModel`): one row
//! per default rule, per user rule and per command that has no key, with the search, the sort
//! orders and the conflict lookup. Built once from the default keymap, the text of the user's
//! `keybindings.json` and the command list; the filters answer with indexes so a view never
//! copies the rows.
use crate::{Binding, KeyChord, Keymap, WhenExpr, keymap::Removal, parse_key_sequence};
use std::ops::Range;

/// Where a rule comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    System,
    User,
}

impl Source {
    /// The Source column's text (nls "System" / "User").
    pub fn label(self) -> &'static str {
        match self {
            Source::System => "System",
            Source::User => "User",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeybindingRow {
    pub command: String,
    /// The command's title without its category (the command id when it is not a known command).
    pub title: String,
    pub category: String,
    /// The key sequence as `keybindings.json` writes it (`cmd+k cmd+s`).
    pub key: Option<String>,
    pub when: Option<String>,
    pub source: Source,
    /// A default rule, or a command that has no rule at all.
    pub is_default: bool,
    /// The element of the user's array this row is.
    pub user_index: Option<usize>,
}

impl KeybindingRow {
    /// The palette's label: `Category: Title`.
    pub fn label(&self) -> String {
        if self.category.is_empty() {
            self.title.clone()
        } else {
            format!("{}: {}", self.category, self.title)
        }
    }

    /// The key sequence parsed, when there is one that parses.
    pub fn chords(&self) -> Option<Vec<KeyChord>> {
        parse_key_sequence(self.key.as_deref()?).ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Alphabetical,
    Precedence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    All,
    DefaultOnly,
    UserOnly,
}

struct Entry {
    row: KeybindingRow,
    /// Everything the plain-text search looks at, lower case, one field per line.
    haystack: String,
    chords: Option<Vec<KeyChord>>,
    /// The command is a known one, so the row has a label (the bundle's `commandLabel`; it is
    /// empty for a command nothing registers).
    labelled: bool,
    /// [`KeybindingRow::label`], built once.
    label: String,
}

pub struct EditorModel {
    entries: Vec<Entry>,
    /// Indexes into `entries` in each sort order.
    alphabetical: Vec<usize>,
    precedence: Vec<usize>,
}

/// One element of the user's `keybindings.json`.
struct UserEntry {
    index: usize,
    key: Option<String>,
    command: String,
    when: Option<String>,
}

/// The elements of the user's file that are objects with a command; an unreadable file has none.
fn user_entries(text: &str) -> Vec<UserEntry> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let cleaned = nv_jsonc::strip_comments(text);
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&cleaned) else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let command = item.get("command")?.as_str()?.to_string();
            let text = |k: &str| {
                item.get(k)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            Some(UserEntry {
                index,
                key: text("key"),
                command,
                when: text("when"),
            })
        })
        .collect()
}

fn default_when(b: &Binding) -> Option<String> {
    b.when_text.clone()
}

/// `String.prototype.localeCompare` as far as it matters here: case-insensitive first, and an
/// equal spelling in a different case puts the lower case first.
fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| {
        // Lower case before upper case: invert the byte order of the originals.
        b.cmp(a)
    })
}

impl EditorModel {
    /// `defaults` is the default layer alone (nothing removed yet); `commands` are
    /// `(id, category, title)`.
    pub fn new(defaults: &Keymap, user_text: &str, commands: &[(String, String, String)]) -> Self {
        let user = user_entries(user_text);
        let removals: Vec<Removal> = user
            .iter()
            .filter_map(|e| {
                let command = e.command.strip_prefix('-')?;
                Some(Removal {
                    command: command.to_string(),
                    keys: e.key.as_deref().and_then(|k| parse_key_sequence(k).ok()),
                    when: e.when.as_deref().and_then(|w| WhenExpr::parse(w).ok()),
                })
            })
            .collect();
        let known: std::collections::HashMap<&str, (&str, &str)> = commands
            .iter()
            .map(|(id, category, title)| (id.as_str(), (category.as_str(), title.as_str())))
            .collect();
        let describe = |command: &str| -> (String, String) {
            match known.get(command) {
                Some((category, title)) => ((*category).to_string(), (*title).to_string()),
                None => (String::new(), command.to_string()),
            }
        };
        // Rows in precedence order, lowest first: the defaults, then the user's rules.
        let mut rows: Vec<KeybindingRow> = Vec::new();
        for b in defaults.bindings() {
            if removals.iter().any(|r| r.targets(b)) {
                continue;
            }
            let (category, title) = describe(&b.command);
            rows.push(KeybindingRow {
                command: b.command.clone(),
                title,
                category,
                key: Some(
                    b.keys
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                when: default_when(b),
                source: Source::System,
                is_default: true,
                user_index: None,
            });
        }
        for e in &user {
            if e.command.starts_with('-') || e.key.is_none() {
                continue;
            }
            let (category, title) = describe(&e.command);
            rows.push(KeybindingRow {
                command: e.command.clone(),
                title,
                category,
                key: e.key.clone(),
                when: e.when.clone(),
                source: Source::User,
                is_default: false,
                user_index: Some(e.index),
            });
        }
        let bound: std::collections::HashSet<&str> =
            rows.iter().map(|r| r.command.as_str()).collect();
        // A command with no key that never had a default rule is a default row; one whose
        // default keys the user removed is not (Reset then restores them).
        let had_default: std::collections::HashSet<&str> =
            defaults.bindings().map(|b| b.command.as_str()).collect();
        let mut unassigned: Vec<KeybindingRow> = commands
            .iter()
            .filter(|(id, _, _)| !bound.contains(id.as_str()))
            .map(|(id, category, title)| KeybindingRow {
                command: id.clone(),
                title: title.clone(),
                category: category.clone(),
                key: None,
                when: None,
                source: Source::System,
                is_default: !had_default.contains(id.as_str()),
                user_index: None,
            })
            .collect();
        unassigned.sort_by(|a, b| a.command.cmp(&b.command));
        let bound_len = rows.len();
        rows.extend(unassigned);
        let entries: Vec<Entry> = rows
            .into_iter()
            .map(|row| {
                let mut haystack = String::new();
                for field in [
                    Some(row.command.as_str()),
                    Some(row.title.as_str()),
                    Some(row.category.as_str()),
                    row.key.as_deref(),
                    row.when.as_deref(),
                    Some(row.source.label()),
                ]
                .into_iter()
                .flatten()
                {
                    haystack.push_str(&field.to_lowercase());
                    haystack.push('\n');
                }
                if let Some(key) = &row.key {
                    // The label the Keybinding column shows.
                    haystack.push_str(&crate::mac_label(key).to_lowercase());
                    haystack.push('\n');
                }
                let chords = row.chords();
                let labelled = known.contains_key(row.command.as_str());
                let label = row.label();
                Entry {
                    row,
                    haystack,
                    chords,
                    labelled,
                    label,
                }
            })
            .collect();
        // Highest precedence first: the user's rules, newest first, then the defaults, then the
        // commands that have no key. User rules sit after the defaults in `entries`, so
        // reversing already puts them first.
        let mut precedence: Vec<usize> = (0..bound_len).rev().collect();
        precedence.extend(bound_len..entries.len());
        // The bundle's `compareKeybindingData` (WB `ZD.compareKeybindingData`), over a stable
        // sort of the precedence order: rows with a key before rows without; rows with a
        // command label before rows without; by label; for the same command user rows before
        // default rows; then by command id.
        let labels: Vec<String> = entries.iter().map(|e| e.row.label()).collect();
        let mut alphabetical = precedence.clone();
        alphabetical.sort_by(|&a, &b| {
            let (ea, eb) = (&entries[a], &entries[b]);
            let (la, lb) = (
                ea.labelled.then(|| labels[a].as_str()),
                eb.labelled.then(|| labels[b].as_str()),
            );
            eb.row
                .key
                .is_some()
                .cmp(&ea.row.key.is_some())
                .then_with(|| lb.is_some().cmp(&la.is_some()))
                .then_with(|| match (la, lb) {
                    (Some(la), Some(lb)) if la != lb => locale_compare(la, lb),
                    _ if ea.row.command == eb.row.command => {
                        // User rows before default rows; two of a kind keep their order.
                        ea.row.is_default.cmp(&eb.row.is_default)
                    }
                    _ => locale_compare(&ea.row.command, &eb.row.command),
                })
        });
        EditorModel {
            entries,
            alphabetical,
            precedence,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn row(&self, index: usize) -> Option<&KeybindingRow> {
        self.entries.get(index).map(|e| &e.row)
    }

    /// The label of row `index` (`Category: Title`), built once with the model.
    pub fn label(&self, index: usize) -> Option<&str> {
        self.entries.get(index).map(|e| e.label.as_str())
    }

    /// The indexes of the rows `query` matches, in `sort` order, among `within` when given (a
    /// previous answer for a query this one extends) or among all rows. `show` narrows them by
    /// source.
    pub fn visible(
        &self,
        query: &str,
        sort: Sort,
        show: Show,
        within: Option<&[usize]>,
    ) -> Vec<usize> {
        let matcher = Matcher::new(query);
        let all: &[usize] = match sort {
            Sort::Alphabetical => &self.alphabetical,
            Sort::Precedence => &self.precedence,
        };
        let keep = |&&i: &&usize| {
            let e = &self.entries[i];
            let shown = match show {
                Show::All => true,
                Show::DefaultOnly => e.row.source == Source::System,
                Show::UserOnly => e.row.source == Source::User,
            };
            shown && matcher.matches(e)
        };
        match within {
            // `within` is in some order already: keep it and filter.
            Some(prev) => prev.iter().filter(|i| keep(i)).copied().collect(),
            None => all.iter().filter(keep).copied().collect(),
        }
    }

    /// The rows `visible` selects, copied.
    pub fn rows(&self, query: &str, sort: Sort, show: Show) -> Vec<KeybindingRow> {
        self.visible(query, sort, show, None)
            .into_iter()
            .map(|i| self.entries[i].row.clone())
            .collect()
    }

    /// Every row whose key sequence is `key`.
    pub fn conflicts(&self, key: &str) -> Vec<&KeybindingRow> {
        let Ok(want) = parse_key_sequence(key) else {
            return Vec::new();
        };
        self.entries
            .iter()
            .filter(|e| e.chords.as_deref() == Some(want.as_slice()))
            .map(|e| &e.row)
            .collect()
    }

    /// The line above the table ("Showing {0} Keybindings in alphabetical order").
    pub fn status(&self, n: usize, sort: Sort) -> String {
        match sort {
            Sort::Alphabetical => format!("Showing {n} Keybindings in alphabetical order"),
            Sort::Precedence => format!("Showing {n} Keybindings in precedence order"),
        }
    }
}

enum Matcher {
    All,
    /// A quoted key sequence.
    Keys(Vec<KeyChord>),
    /// A quoted sequence that does not parse: nothing matches.
    Nothing,
    /// Every word is somewhere in the row's text.
    Words(Vec<String>),
}

impl Matcher {
    fn new(query: &str) -> Self {
        let q = query.trim();
        if q.is_empty() {
            return Matcher::All;
        }
        if let Some(inner) = q
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .filter(|_| q.len() >= 2)
        {
            return match parse_key_sequence(inner) {
                Ok(chords) => Matcher::Keys(chords),
                Err(_) => Matcher::Nothing,
            };
        }
        Matcher::Words(q.split_whitespace().map(str::to_lowercase).collect())
    }

    fn matches(&self, e: &Entry) -> bool {
        match self {
            Matcher::All => true,
            Matcher::Nothing => false,
            Matcher::Keys(want) => e.chords.as_deref() == Some(want.as_slice()),
            Matcher::Words(words) => words.iter().all(|w| e.haystack.contains(w.as_str())),
        }
    }
}

/// The `@source:system` / `@source:user` filter the Show System / Show User Keybindings
/// commands put in the search box, and the rest of the query after it.
pub fn split_source_filter(query: &str) -> (Show, &str) {
    let q = query.trim_start();
    for (prefix, show) in [
        ("@source:system", Show::DefaultOnly),
        ("@source:user", Show::UserOnly),
    ] {
        if let Some(rest) = q.strip_prefix(prefix) {
            return (show, rest.trim_start());
        }
    }
    (Show::All, query)
}

/// Where the words of `query` occur in `text` (case-insensitive), for the bold match highlight;
/// sorted, without overlaps.
pub fn highlight_spans(text: &str, query: &str) -> Vec<Range<usize>> {
    let lower: String = text.to_lowercase();
    // Lower-casing can change byte lengths; the spans are only meaningful when it does not.
    if lower.len() != text.len() {
        return Vec::new();
    }
    let mut spans: Vec<Range<usize>> = Vec::new();
    for word in query.split_whitespace() {
        let word = word.to_lowercase();
        let mut from = 0;
        while let Some(at) = lower[from..].find(&word) {
            let start = from + at;
            spans.push(start..start + word.len());
            from = start + word.len();
        }
    }
    spans.sort_by_key(|s| s.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for s in spans {
        match merged.last_mut() {
            Some(last) if s.start <= last.end => last.end = last.end.max(s.end),
            _ => merged.push(s),
        }
    }
    merged
}
