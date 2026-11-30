//! The `#` / `@` mention the cursor is in, and the picker's ranking. In VS Code `#` mentions
//! context (`tip.attachFiles`) and `@` mentions chat participants; `@` for files is the Claude
//! Code convention, ours here (pre-audit T13-07). The shell ranks real workspace files with
//! its quick-open scorer (`FileIndex::search`); [`rank`] orders a plain list (tests, fakes).
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Hash,
    At,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    pub trigger: Trigger,
    /// Byte offset of the trigger character.
    pub start: usize,
    /// What follows the trigger, up to the cursor.
    pub query: String,
}

/// The `#query` / `@query` the cursor is in: the trigger starts the text or follows
/// whitespace, and no whitespace lies between it and `cursor` (a byte offset on a char
/// boundary, else `None`).
pub fn active_mention(text: &str, cursor: usize) -> Option<Mention> {
    if cursor > text.len() || !text.is_char_boundary(cursor) {
        return None;
    }
    let before = &text[..cursor];
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let word = &before[start..];
    let trigger = match word.chars().next()? {
        '#' => Trigger::Hash,
        '@' => Trigger::At,
        _ => return None,
    };
    Some(Mention {
        trigger,
        start,
        query: word[1..].to_string(),
    })
}

/// `text` without the mention (its trigger through `cursor`), and the cursor's new offset.
pub fn remove_mention(text: &str, m: &Mention, cursor: usize) -> (String, usize) {
    let start = m.start.min(text.len());
    let end = cursor.clamp(start, text.len());
    if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return (text.to_string(), cursor.min(text.len()));
    }
    (format!("{}{}", &text[..start], &text[end..]), start)
}

/// `needle` appears in `hay` in order (both lowercase).
fn subsequence(needle: &str, hay: &str) -> bool {
    let mut hay = hay.chars();
    needle.chars().all(|n| hay.any(|h| h == n))
}

/// Indices into `candidates`, best first: file-name prefix, then file-name substring, then a
/// subsequence of the path, each case-insensitive, ties by the shorter path; at most `limit`.
/// An empty query keeps the input order.
pub fn rank(query: &str, candidates: &[PathBuf], limit: usize) -> Vec<usize> {
    if query.is_empty() {
        return (0..candidates.len().min(limit)).collect();
    }
    let q = query.to_lowercase();
    let mut scored: Vec<(u8, usize, usize)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let path = p.to_string_lossy().to_lowercase();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let class = if name.starts_with(&q) {
                0
            } else if name.contains(&q) {
                1
            } else if subsequence(&q, &path) {
                2
            } else {
                return None;
            };
            Some((class, path.len(), i))
        })
        .collect();
    scored.sort();
    scored.into_iter().take(limit).map(|(_, _, i)| i).collect()
}

/// The items `#` offers before files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialItem {
    /// The active editor's selection.
    Selection,
    /// The problems of the active file (all problems without one).
    Problems,
}

impl SpecialItem {
    /// The word typed after `#` for it.
    pub fn word(self) -> &'static str {
        match self {
            SpecialItem::Selection => "selection",
            SpecialItem::Problems => "problems",
        }
    }
}

/// [`SpecialItem`]s whose word starts with `query` (case-insensitive).
pub fn special_items(query: &str) -> Vec<SpecialItem> {
    let q = query.to_lowercase();
    [SpecialItem::Selection, SpecialItem::Problems]
        .into_iter()
        .filter(|s| s.word().starts_with(&q))
        .collect()
}
