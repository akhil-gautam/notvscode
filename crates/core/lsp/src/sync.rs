//! Buffer edits → `textDocument/didChange` content changes.
use crate::position::to_range;
use lsp_types::TextDocumentContentChangeEvent;
use nv_text::{ChangeSet, Op, Rope};

/// The incremental content changes that turn `old` into `old` with `cs` applied. They are
/// listed from the end of the text backwards, so every range is in `old`'s coordinates
/// although the server applies them one after the other.
pub fn content_changes(old: &Rope, cs: &ChangeSet) -> Vec<TextDocumentContentChangeEvent> {
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut at = 0;
    for op in cs.ops() {
        match op {
            Op::Retain(n) => at += n,
            Op::Delete(n) => {
                match edits.last_mut() {
                    Some((r, _)) if r.end == at => r.end += n,
                    _ => edits.push((at..at + n, String::new())),
                }
                at += n;
            }
            Op::Insert(s) => match edits.last_mut() {
                Some((r, text)) if r.end == at => text.push_str(s),
                _ => edits.push((at..at, s.to_string())),
            },
            // No server has a file open while it loads; it gets the whole text afterwards.
            Op::Grow(_) => debug_assert!(false, "a loading file is not synced"),
        }
    }
    edits
        .into_iter()
        .rev()
        .map(|(range, text)| TextDocumentContentChangeEvent {
            range: Some(to_range(old, range)),
            range_length: None,
            text,
        })
        .collect()
}
