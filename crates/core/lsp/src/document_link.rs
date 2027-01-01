//! Document links (LSP `textDocument/documentLink`): a reply turned into links anchored at
//! byte ranges, and what opening a target does (VS Code's `LinkDetector` and `OpenerService`).
use crate::position::to_byte_range;
use crate::uri::uri_to_path;
use lsp_types::Uri;
use nv_text::{Assoc, ChangeSet, Op, Rope};
use serde_json::Value;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    str::FromStr,
};

/// `editor.links` computes after this many ms of quiet at first (`{min: 1000, max: 4000}`).
pub const FIRST_DELAY_MS: u64 = 1500;

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub range: Range<usize>,
    /// The target as the server sent it; `None` until `documentLink/resolve` fills it.
    pub target: Option<String>,
    pub tooltip: Option<String>,
    pub data: Option<Value>,
    /// The item as received, sent back to resolve.
    pub raw: Value,
}

/// The links of a reply of any shape, sorted by start, clamped to the text; an empty one is
/// dropped. One provider's links are all kept, overlapping or not (`_union` only removes
/// overlaps between providers).
pub fn links_from_value(v: &Value, text: &Rope) -> Vec<Link> {
    let Value::Array(items) = v else {
        return Vec::new();
    };
    let mut out: Vec<Link> = items
        .iter()
        .filter_map(|item| {
            let range: lsp_types::Range =
                serde_json::from_value(item.get("range")?.clone()).ok()?;
            let range = to_byte_range(text, &range);
            (range.start < range.end).then(|| Link {
                range,
                target: item
                    .get("target")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                tooltip: item
                    .get("tooltip")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                data: item.get("data").cloned(),
                raw: item.clone(),
            })
        })
        .collect();
    out.sort_by_key(|l| l.range.start);
    out
}

/// The first link (by start) of `links`, sorted by start, that holds `offset`.
pub fn link_at(links: &[Link], offset: usize) -> Option<&Link> {
    // Only links that start at or before `offset` can hold it.
    let end = links.partition_point(|l| l.range.start <= offset);
    links[..end].iter().find(|l| offset < l.range.end)
}

/// Carry `links` (sorted by start) through the edit `cs`: each moves with the text around
/// it, and one the edit touches (deletes or replaces any of it, or inserts inside it) is
/// dropped, as the link is no longer what the server described.
pub fn map_links(links: &mut Vec<Link>, cs: &ChangeSet) {
    let mut edits: Vec<Range<usize>> = Vec::new();
    let mut old = 0;
    for op in cs.ops() {
        match op {
            Op::Retain(n) => old += n,
            Op::Delete(n) => {
                match edits.last_mut() {
                    Some(r) if r.end == old => r.end = old + n,
                    _ => edits.push(old..old + n),
                }
                old += n;
            }
            Op::Insert(_) | Op::Grow(_) => match edits.last() {
                Some(r) if r.end == old => {}
                _ => edits.push(old..old),
            },
        }
    }
    links.retain_mut(|l| {
        let touched = edits.iter().any(|e| {
            if e.start == e.end {
                l.range.start < e.start && e.start < l.range.end
            } else {
                e.start < l.range.end && l.range.start < e.end
            }
        });
        if touched {
            return false;
        }
        l.range = cs.map(l.range.start, Assoc::After)..cs.map(l.range.end, Assoc::Before);
        l.range.start < l.range.end
    });
}

/// [`links_from_value`] for a reply already typed.
pub fn links_from_response(v: Vec<lsp_types::DocumentLink>, text: &Rope) -> Vec<Link> {
    let value = serde_json::to_value(v).unwrap_or(Value::Null);
    links_from_value(&value, text)
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkAction {
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
    OpenExternal(String),
    Command {
        id: String,
        args: Vec<Value>,
    },
    /// Not a target this app opens; the string is the target.
    Invalid(String),
}

/// What opening `target` does (`odn`): http, https, mailto and vsls open outside; `command:`
/// runs a command with the JSON of its query as arguments; `file:` opens the file at the
/// `#L12,5` / `#12,5` position (a path that starts `/./` is relative to `doc_dir`).
/// Every other scheme is [`LinkAction::Invalid`]; VS Code hands it to the editor opener.
pub fn action_for(target: &str, doc_dir: Option<&Path>) -> LinkAction {
    let invalid = || LinkAction::Invalid(target.to_string());
    let Some((scheme, rest)) = target.split_once(':') else {
        return invalid();
    };
    let scheme_ok = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok {
        return invalid();
    }
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "mailto" | "vsls" => LinkAction::OpenExternal(target.to_string()),
        "command" => {
            let (id, query) = rest.split_once('?').unwrap_or((rest, ""));
            let query = query.split('#').next().unwrap_or("");
            let args = match decode(query).and_then(|q| serde_json::from_str::<Value>(&q).ok()) {
                Some(Value::Array(a)) => a,
                Some(v) => vec![v],
                None => Vec::new(),
            };
            LinkAction::Command {
                id: decode(id).unwrap_or_else(|| id.to_string()),
                args,
            }
        }
        "file" => {
            let Ok(uri) = Uri::from_str(target) else {
                return invalid();
            };
            let Some(mut path) = uri_to_path(&uri) else {
                return invalid();
            };
            // `Path` hides a `.` component, so the text is what says it is relative.
            if let (Some(dir), Some(rel)) =
                (doc_dir, path.to_str().and_then(|p| p.strip_prefix("/./")))
            {
                path = dir.join(rel);
            }
            let (line, column) = target
                .split_once('#')
                .and_then(|(_, f)| fragment(f))
                .unzip();
            LinkAction::OpenFile {
                path,
                line,
                column: column.map(|c| c.unwrap_or(1)),
            }
        }
        _ => invalid(),
    }
}

/// `/^L?(\d+)(?:,(\d+))?(-L?(\d+)(?:,(\d+))?)?/`: the start of a range; a missing column is
/// `None` (the caller makes it 1).
fn fragment(f: &str) -> Option<(u32, Option<u32>)> {
    let f = f.strip_prefix('L').unwrap_or(f);
    let (line, rest) = number(f)?;
    let col = rest.strip_prefix(',').and_then(number).map(|(c, _)| c);
    Some((line, col))
}

fn number(s: &str) -> Option<(u32, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    Some((s[..end].parse().ok().filter(|_| end > 0)?, &s[end..]))
}

/// Percent-decoding of a URI component; `None` if a `%` escape or the UTF-8 is invalid.
pub fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The error shown when a target cannot be opened.
pub fn not_well_formed(target: &str) -> String {
    format!("Failed to open this link because it is not well-formed: {target}")
}

pub const MISSING: &str = "Failed to open this link because its target is missing.";
