//! Workspace Trust, settings half: which keys a workspace may not set while it is untrusted
//! (`restricted`), and which it may never set at all (application and machine scope).
//!
//! The table is `data/scope_flags.tsv`, generated from the VS Code bundle by
//! `scripts/gen_restricted_settings.py`. The bundle's `ConfigurationModelParser` parses the
//! workspace and folder layers with `skipRestricted` while the workspace is untrusted, and
//! always drops keys whose registered scope is APPLICATION (1), MACHINE (2) or
//! APPLICATION_MACHINE (3); [`filter_paths`] is that filter over a parsed settings object.
use serde_json::{Map, Value};
use std::{collections::HashSet, sync::OnceLock};

const TABLE: &str = include_str!("../data/scope_flags.tsv");

/// Nested objects deeper than this are dropped: no registered key has more than a handful of
/// segments, and a hand-edited file must not be able to exhaust the stack.
const MAX_DEPTH: usize = 64;

#[derive(Default)]
struct Table {
    restricted: HashSet<&'static str>,
    /// `a.b.*` rows: the prefix `a.b.`; any key below it matches.
    restricted_prefixes: Vec<&'static str>,
    application: HashSet<&'static str>,
    ui_count: usize,
}

fn table() -> &'static Table {
    static TABLE_ONCE: OnceLock<Table> = OnceLock::new();
    TABLE_ONCE.get_or_init(|| {
        let mut table = Table::default();
        for line in TABLE.lines().filter(|l| !l.starts_with('#')) {
            let mut cols = line.split('\t');
            let (Some(key), Some(scope), Some(restricted)) =
                (cols.next(), cols.next(), cols.next())
            else {
                continue;
            };
            let application = matches!(scope, "1" | "2" | "3");
            if restricted == "1" {
                match key.strip_suffix('*') {
                    Some(prefix) if prefix.ends_with('.') => table.restricted_prefixes.push(prefix),
                    _ => {
                        table.restricted.insert(key);
                    }
                }
                if !application {
                    table.ui_count += 1;
                }
            }
            if application {
                table.application.insert(key);
            }
        }
        table
    })
}

/// `key` or an ancestor of it (`a.b.c` -> `a.b.c`, `a.b`, `a`) is in `set`.
fn in_set_or_below(set: &HashSet<&'static str>, key: &str) -> bool {
    let mut candidate = key;
    loop {
        if set.contains(candidate) {
            return true;
        }
        match candidate.rfind('.') {
            Some(dot) => candidate = &candidate[..dot],
            None => return false,
        }
    }
}

/// A restricted key, or a child of a restricted object key (`terminal.integrated.env.osx.X`).
pub fn is_restricted(path: &str) -> bool {
    let table = table();
    in_set_or_below(&table.restricted, path)
        || table
            .restricted_prefixes
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

/// Keys notvscode never lets a workspace set, on top of the bundle's application scope:
/// `terminal.integrated.allowInUntrustedWorkspace` is `restricted` in the bundle (it only
/// takes effect in a trusted workspace, where it is moot), but a workspace file must never
/// be able to switch off the terminal's trust prompt for itself.
const USER_ONLY: &[&str] = &["terminal.integrated.allowInUntrustedWorkspace"];

/// A key of scope APPLICATION, MACHINE or APPLICATION_MACHINE (or a child of one), or one of
/// notvscode's user-only keys: a workspace never sets it.
pub fn is_application_scoped(path: &str) -> bool {
    in_set_or_below(&table().application, path)
        || USER_ONLY
            .iter()
            .any(|key| path == *key || path.strip_prefix(key).is_some_and(|r| r.starts_with('.')))
}

/// Restricted settings whose scope is not application or machine: the N of "[N workspace
/// settings] are not applied" (nls 24708).
pub fn restricted_count_for_ui() -> usize {
    table().ui_count
}

/// Drop from a parsed settings object every dotted path `keep(path)` rejects. Paths are
/// built the way the bundle's `filter` builds them: dotted keys stay as written, nested
/// objects join with `.`; a `[language]` block is walked with the path restarting inside it.
/// A value that is not an object is returned as it is.
pub fn filter_paths(root: &Value, keep: &dyn Fn(&str) -> bool) -> Value {
    let Value::Object(top) = root else {
        return root.clone();
    };
    let mut out = Map::new();
    for (key, value) in top {
        if is_language_block(key) {
            match value {
                Value::Object(inner) => {
                    out.insert(
                        key.clone(),
                        Value::Object(filter_object(inner, "", keep, 1)),
                    );
                }
                other => {
                    out.insert(key.clone(), other.clone());
                }
            }
            continue;
        }
        filter_member(&mut out, key, key, value, keep, 0);
    }
    Value::Object(out)
}

fn is_language_block(key: &str) -> bool {
    key.len() > 2 && key.starts_with('[') && key.ends_with(']')
}

fn filter_object(
    object: &Map<String, Value>,
    prefix: &str,
    keep: &dyn Fn(&str) -> bool,
    depth: usize,
) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in object {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        filter_member(&mut out, key, &path, value, keep, depth);
    }
    out
}

fn filter_member(
    out: &mut Map<String, Value>,
    key: &str,
    path: &str,
    value: &Value,
    keep: &dyn Fn(&str) -> bool,
    depth: usize,
) {
    if depth > MAX_DEPTH || !keep(path) {
        return;
    }
    match value {
        Value::Object(inner) => {
            out.insert(
                key.to_string(),
                Value::Object(filter_object(inner, path, keep, depth + 1)),
            );
        }
        other => {
            out.insert(key.to_string(), other.clone());
        }
    }
}
