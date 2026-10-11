//! The pure text edits of VS Code's save participants that change whitespace and line breaks:
//! Trim Trailing Whitespace, Insert Final Newline and Trim Final Newlines (bundle 1.141.0,
//! `TrimWhitespaceParticipant.doTrimTrailingWhitespace` with `Omt`, `FinalNewLineParticipant`
//! and `TrimFinalNewLinesParticipant`). Each returns sorted, non-overlapping [`TextEdit`]s
//! (byte ranges into the rope it was given) that the shell applies as one undo group; they
//! read the text, never change it.
//!
//! Positions are `Point`s (row and byte column, both 0-based); the bundle's 1-based UTF-16
//! columns are the same places.
use nv_text::{Point, Rope, TextEdit};

/// Why a document is saved (VS Code `SaveReason`: EXPLICIT 1, AUTO 2, FOCUS_CHANGE 3,
/// WINDOW_CHANGE 4). Only the delayed auto save is `reason === 2` in the participants: it keeps
/// the cursor lines intact and skips the formatter and the code actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveReason {
    Explicit,
    AutoAfterDelay,
    FocusChange,
    WindowChange,
}

impl SaveReason {
    /// `reason === 2`.
    pub fn is_delayed_auto_save(self) -> bool {
        self == SaveReason::AutoAfterDelay
    }
}

/// What the save participants know about the editor at save time.
pub struct SaveContext<'a> {
    pub reason: SaveReason,
    /// The cursors (every selection's head) of the document's editor.
    pub cursors: &'a [Point],
    /// The rows of an active snippet session's enclosing range (from its first placeholder to
    /// its last), if there is one.
    pub snippet_rows: Option<std::ops::RangeInclusive<usize>>,
    /// The document's line ending.
    pub eol: &'a str,
    /// Whether the position (row, byte column) is inside a string or regex token; a document
    /// with no grammar answers `false`.
    pub in_string_or_regex: &'a dyn Fn(usize, usize) -> bool,
}

/// `files.trimTrailingWhitespace`: spaces and tabs go from the end of every line. On a delayed
/// auto save the lines holding a cursor (from the cursor on) and every line of a snippet
/// session's range keep their whitespace. With `in_regex_and_strings` false, whitespace that ends a
/// line inside a string or regex token stays.
pub fn trim_trailing_whitespace(
    rope: &Rope,
    ctx: &SaveContext,
    in_regex_and_strings: bool,
) -> Vec<TextEdit> {
    // The column to start trimming from, per row (the last cursor of a row wins).
    let mut keep: Vec<(usize, usize)> = Vec::new();
    if ctx.reason.is_delayed_auto_save() {
        keep.extend(ctx.cursors.iter().map(|p| (p.row, p.col)));
        // Every line of the snippet session's range keeps its whitespace (bundle N0t:
        // `for(l=c.startLineNumber;l<=c.endLineNumber;l++) n.push(new Position(l, maxColumn))`).
        if let Some(rows) = &ctx.snippet_rows {
            for row in rows.clone().filter(|r| *r < rope.len_lines()) {
                keep.push((row, rope.line_range(row).len()));
            }
        }
        keep.sort();
        keep.dedup_by(|later, earlier| {
            let same = later.0 == earlier.0;
            if same {
                // `dedup_by` removes `later`: keep the greater column.
                earlier.1 = earlier.1.max(later.1);
            }
            same
        });
    }
    let mut edits = Vec::new();
    for row in 0..rope.len_lines() {
        let range = rope.line_range(row);
        let len = range.len();
        let cursor = keep
            .binary_search_by_key(&row, |(r, _)| *r)
            .ok()
            .map(|i| keep[i].1);
        if cursor.is_some_and(|c| c >= len) || len == 0 {
            continue;
        }
        let line = rope.line_text(row);
        let first = line.trim_end_matches([' ', '\t']).len();
        if first == len {
            continue;
        }
        if !in_regex_and_strings && (ctx.in_string_or_regex)(row, (first + 1).min(len - 1)) {
            continue;
        }
        let start = first.max(cursor.unwrap_or(0));
        edits.push(TextEdit {
            range: range.start + start..range.end,
            new_text: String::new(),
        });
    }
    edits
}

/// `files.insertFinalNewline`: the document's line ending goes at the end of the text when
/// its last line has a character other than a space or tab.
pub fn insert_final_newline(rope: &Rope, ctx: &SaveContext) -> Vec<TextEdit> {
    let last = rope.line_text(rope.len_lines() - 1);
    if last.trim_matches([' ', '\t']).is_empty() {
        return Vec::new();
    }
    let end = rope.len_bytes();
    vec![TextEdit {
        range: end..end,
        new_text: ctx.eol.to_string(),
    }]
}

/// `files.trimFinalNewlines`: everything from the line after the last line with any character
/// (a whitespace-only line has some) to the end goes, so exactly one line break follows that
/// line. On a delayed auto save the lines through the lowest cursor stay. A one-line document
/// is left alone.
pub fn trim_final_newlines(rope: &Rope, ctx: &SaveContext) -> Vec<TextEdit> {
    let lines = rope.len_lines();
    if lines == 1 {
        return Vec::new();
    }
    // 1-based, like the bundle: the last non-empty line (0: none) and the greatest cursor line.
    let last = (0..lines)
        .rev()
        .find(|&row| !rope.line_range(row).is_empty())
        .map_or(0, |row| row + 1);
    let cursor = if ctx.reason.is_delayed_auto_save() {
        ctx.cursors.iter().map(|p| p.row + 1).max().unwrap_or(0)
    } else {
        0
    };
    // The first line to delete, 0-based: `max(last + 1, cursor + 1)` is 1-based.
    let first = last.max(cursor);
    if first >= lines {
        return Vec::new();
    }
    let start = rope.line_to_byte(first);
    let end = rope.len_bytes();
    if start >= end {
        return Vec::new();
    }
    vec![TextEdit {
        range: start..end,
        new_text: String::new(),
    }]
}
