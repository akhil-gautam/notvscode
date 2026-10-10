//! Edits of the user's `keybindings.json` (VS Code's `KeybindingsEditingService`): each takes the
//! file's text and returns the new text, keeping comments and the rest of the file. A file that is
//! not a JSON array, or has a syntax error, is refused and left as it is.
use crate::editor_model::KeybindingRow;

#[derive(Debug, PartialEq, Eq)]
pub enum EditError {
    /// The file holds something other than an array (nls 25525).
    NotAnArray,
    /// The file has a syntax error (nls 25527).
    Invalid(String),
}

/// The bundle's messages for a refused edit.
pub mod strings {
    pub const DIRTY: &str = "Unable to write because the keybindings configuration file has unsaved changes. Please save it first and then try again."; // nls 25526
    pub const NOT_AN_ARRAY: &str = "Unable to write to the keybindings configuration file. It has an object which is not of type Array. Please open the file to clean up and try again."; // nls 25525
    pub const INVALID: &str = "Unable to write to the keybindings configuration file. Please open it to correct errors/warnings in the file and try again."; // nls 25527
    /// The text a new `keybindings.json` starts with (nls 25524).
    pub const NEW_FILE: &str =
        "// Place your key bindings in this file to override the defaults\n[\n]";
    /// nls 20383.
    pub fn error_while_editing(error: &str) -> String {
        format!(
            "Error '{error}' while editing the keybinding. Please open 'keybindings.json' file and check for errors."
        )
    }
}

impl EditError {
    pub fn message(&self) -> &'static str {
        match self {
            EditError::NotAnArray => strings::NOT_AN_ARRAY,
            EditError::Invalid(_) => strings::INVALID,
        }
    }
}

/// Why a jsonc array edit returned `None`.
fn refusal(text: &str) -> EditError {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    if nv_jsonc::has_unterminated_block_comment(body) {
        return EditError::Invalid("unterminated comment".into());
    }
    let cleaned = nv_jsonc::strip_comments(body);
    match cleaned.trim_start().chars().next() {
        Some('[') => EditError::Invalid("the array is not valid".into()),
        _ => EditError::NotAnArray,
    }
}

fn json_string(s: &str) -> String {
    serde_json::to_string(s).expect("a string serialises")
}

/// The element for a rule, written the way VS Code lays it out.
fn element(key: Option<&str>, command: &str, when: Option<&str>) -> String {
    let mut fields = Vec::new();
    if let Some(key) = key {
        fields.push(format!("    \"key\": {}", json_string(key)));
    }
    fields.push(format!("    \"command\": {}", json_string(command)));
    if let Some(when) = when.map(str::trim).filter(|w| !w.is_empty()) {
        fields.push(format!("    \"when\": {}", json_string(when)));
    }
    format!("{{\n{}\n}}", fields.join(",\n"))
}

fn append(text: &str, json: &str) -> Result<String, EditError> {
    if nv_jsonc::has_unterminated_block_comment(text) {
        return Err(refusal(text));
    }
    nv_jsonc::append_array_element(text, json).ok_or_else(|| refusal(text))
}

/// The user's entries: `(index, key, command, when)`.
fn entries(text: &str) -> Vec<(usize, Option<String>, String, Option<String>)> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let cleaned = nv_jsonc::strip_comments(body);
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&cleaned) else {
        return Vec::new();
    };
    let field = |item: &serde_json::Value, k: &str| {
        item.get(k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            Some((
                i,
                field(item, "key"),
                field(item, "command")?,
                field(item, "when"),
            ))
        })
        .collect()
}

/// Whether `key` spells the same sequence as `other`.
fn same_keys(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => match (crate::parse_key_sequence(a), crate::parse_key_sequence(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b,
        },
        (None, None) => true,
        _ => false,
    }
}

fn same_when(a: Option<&str>, b: Option<&str>) -> bool {
    a.map(str::trim).filter(|s| !s.is_empty()) == b.map(str::trim).filter(|s| !s.is_empty())
}

/// `{ key, command, when }` appended.
pub fn add_keybinding(
    text: &str,
    key: &str,
    command: &str,
    when: Option<&str>,
) -> Result<String, EditError> {
    append(text, &element(Some(key), command, when))
}

/// Appends `{ key: <default key>, command: "-<command>", when: <default when> }` for the default
/// rule `row` unless the file has that entry already.
fn remove_default(text: &str, row: &KeybindingRow) -> Result<String, EditError> {
    let minus = format!("-{}", row.command);
    let present = entries(text).iter().any(|(_, key, command, when)| {
        *command == minus
            && same_keys(key.as_deref(), row.key.as_deref())
            && same_when(when.as_deref(), row.when.as_deref())
    });
    if present {
        return Ok(text.to_string());
    }
    append(
        text,
        &element(row.key.as_deref(), &minus, row.when.as_deref()),
    )
}

/// Gives `row` the key `key` and the `when` clause `when`: in place when the file has an entry of
/// the rule, else as a new entry (and, for a default rule, the entry that removes the default).
pub fn edit_keybinding(
    text: &str,
    row: &KeybindingRow,
    key: &str,
    when: Option<&str>,
) -> Result<String, EditError> {
    let in_place = row.user_index.or_else(|| {
        entries(text)
            .iter()
            .find(|(_, _, command, w)| {
                *command == row.command && same_when(w.as_deref(), row.when.as_deref())
            })
            .map(|e| e.0)
    });
    if let Some(index) = in_place {
        let when = when.map(str::trim).filter(|w| !w.is_empty());
        let json_when = when.map(json_string);
        let out = nv_jsonc::set_array_element_property(text, index, "key", Some(&json_string(key)))
            .and_then(|t| {
                nv_jsonc::set_array_element_property(&t, index, "when", json_when.as_deref())
            });
        return out.ok_or_else(|| refusal(text));
    }
    let added = add_keybinding(text, key, &row.command, when)?;
    if row.is_default && row.key.is_some() {
        remove_default(&added, row)
    } else {
        Ok(added)
    }
}

/// Removes the key from `row`: a default rule gets the `-<command>` entry, a user rule goes.
pub fn remove_keybinding(text: &str, row: &KeybindingRow) -> Result<String, EditError> {
    if let Some(index) = row.user_index {
        return nv_jsonc::remove_array_element(text, index).ok_or_else(|| refusal(text));
    }
    if row.key.is_none() {
        // Nothing to remove, but a file that cannot be edited is still reported.
        return append(text, "null").map(|_| text.to_string());
    }
    remove_default(text, row)
}

/// Puts `row`'s command back to its defaults: a user rule is deleted together with the entries
/// that removed the command's default keys.
pub fn reset_keybinding(text: &str, row: &KeybindingRow) -> Result<String, EditError> {
    if row.user_index.is_none() && row.key.is_some() {
        // A default rule as it is.
        return Ok(text.to_string());
    }
    let minus = format!("-{}", row.command);
    let mut doomed: Vec<usize> = entries(text)
        .into_iter()
        .filter(|(_, _, command, _)| *command == minus)
        .map(|e| e.0)
        .collect();
    doomed.extend(row.user_index);
    doomed.sort_unstable();
    doomed.dedup();
    let mut out = text.to_string();
    for index in doomed.into_iter().rev() {
        out = nv_jsonc::remove_array_element(&out, index).ok_or_else(|| refusal(text))?;
    }
    Ok(out)
}
