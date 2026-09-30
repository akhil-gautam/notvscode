//! Semantic tokens (LSP `textDocument/semanticTokens`): the relative `data` array decoded,
//! a delta's edits applied to the previous array (VS Code `ModelSemanticColoring`), and
//! tokens turned into byte ranges of the text.
use lsp_types::{SemanticToken, SemanticTokensEdit};
use nv_text::Rope;
use std::ops::Range;

/// One token at an absolute position; `start` and `length` count UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub line: u32,
    pub start: u32,
    pub length: u32,
    pub token_type: u32,
    pub modifiers: u32,
}

/// Absolute tokens from LSP's relative ones (line delta, start delta on the same line,
/// length, type, modifier bits).
pub fn decode(data: &[SemanticToken]) -> Vec<Token> {
    let mut out = Vec::with_capacity(data.len());
    let (mut line, mut start) = (0u32, 0u32);
    for t in data {
        if t.delta_line > 0 {
            line = line.saturating_add(t.delta_line);
            start = t.delta_start;
        } else {
            start = start.saturating_add(t.delta_start);
        }
        out.push(Token {
            line,
            start,
            length: t.length,
            token_type: t.token_type,
            modifiers: t.token_modifiers_bitset,
        });
    }
    out
}

/// The integers of the wire format.
pub fn flatten(data: &[SemanticToken]) -> Vec<u32> {
    data.iter()
        .flat_map(|t| {
            [
                t.delta_line,
                t.delta_start,
                t.length,
                t.token_type,
                t.token_modifiers_bitset,
            ]
        })
        .collect()
}

/// Five integers per token; a trailing partial group is dropped.
pub fn unflatten(data: &[u32]) -> Vec<SemanticToken> {
    data.as_chunks::<5>()
        .0
        .iter()
        .map(
            |&[
                delta_line,
                delta_start,
                length,
                token_type,
                token_modifiers_bitset,
            ]| {
                SemanticToken {
                    delta_line,
                    delta_start,
                    length,
                    token_type,
                    token_modifiers_bitset,
                }
            },
        )
        .collect()
}

/// A `SemanticTokensDelta`'s edits applied to the previous `data` (its offsets count the
/// wire format's integers); `None` when an edit starts past the end or deletes more than
/// there is (VS Code then asks for all again).
pub fn apply_edits(
    old: &[SemanticToken],
    edits: &[SemanticTokensEdit],
) -> Option<Vec<SemanticToken>> {
    let old = flatten(old);
    let mut edits: Vec<&SemanticTokensEdit> = edits.iter().collect();
    edits.sort_by_key(|e| e.start);
    let mut out = Vec::with_capacity(old.len());
    let mut at = 0usize;
    for e in edits {
        let start = e.start as usize;
        let end = start.checked_add(e.delete_count as usize)?;
        if start < at || end > old.len() {
            return None;
        }
        out.extend_from_slice(&old[at..start]);
        if let Some(data) = &e.data {
            out.extend(flatten(data));
        }
        at = end;
    }
    out.extend_from_slice(&old[at..]);
    Some(unflatten(&out))
}

/// Each token's byte range, type and modifiers; a token past its line's end is cut there,
/// and an empty one (or one past the text) is dropped.
pub fn byte_ranges(rope: &Rope, tokens: &[Token]) -> Vec<(Range<usize>, u32, u32)> {
    let mut out = Vec::with_capacity(tokens.len());
    for t in tokens {
        let row = t.line as usize;
        if row >= rope.len_lines() {
            continue;
        }
        let line = rope.line_range(row);
        let base = rope.byte_to_utf16(line.start);
        let end16 = rope.byte_to_utf16(line.end);
        let a = base.saturating_add(t.start as usize).min(end16);
        let b = a.saturating_add(t.length as usize).min(end16);
        if a >= b {
            continue;
        }
        let range = rope.utf16_to_byte(a)..rope.utf16_to_byte(b);
        if range.start < range.end {
            out.push((range, t.token_type, t.modifiers));
        }
    }
    out
}
