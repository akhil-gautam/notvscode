//! Copy, cut and paste. The system clipboard carries plain text plus this payload as JSON
//! metadata, so multi-cursor and whole-line copies paste back the VS Code way.
use crate::{Editor, EditorError, lines};
use nv_command::Args;
use nv_text::UndoGroup;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPayload {
    /// What other apps see: segments joined with the buffer's line ending.
    pub text: String,
    /// One entry per selection, in document order.
    pub segments: Vec<String>,
    /// Copied from empty selections: each segment is a full line including its line break.
    pub whole_line: bool,
}

impl Editor {
    /// Cmd+C. All selections empty: copy each cursor's line with its line break
    /// (`editor.emptySelectionClipboard`). Otherwise copy each selection's text.
    pub fn copy(&self) -> ClipboardPayload {
        let eol = self.eol();
        let ranges = self.selections.ranges();
        if ranges.iter().all(|r| r.is_empty()) {
            let mut rows: Vec<usize> = ranges.iter().map(|r| self.row_of(r.head)).collect();
            rows.dedup();
            let segments: Vec<String> = rows
                .iter()
                .map(|&row| format!("{}{eol}", self.line_text(row)))
                .collect();
            return ClipboardPayload {
                text: segments.concat(),
                segments,
                whole_line: true,
            };
        }
        let segments: Vec<String> = ranges
            .iter()
            .map(|r| self.rope().slice(r.range()).into_owned())
            .collect();
        ClipboardPayload {
            text: segments.join(eol),
            segments,
            whole_line: false,
        }
    }

    /// Cmd+X: copy, then delete the selections (whole lines when all are empty).
    pub fn cut(&mut self) -> Result<ClipboardPayload, EditorError> {
        let payload = self.copy();
        if payload.whole_line {
            lines::delete_lines(self, &Args::none())?;
        } else {
            let edits: Vec<(Range<usize>, String)> = self
                .selections
                .ranges()
                .iter()
                .map(|r| (r.range(), String::new()))
                .collect();
            self.edit(&edits, UndoGroup::Break)?;
        }
        self.buffer.break_undo_group();
        self.reveal_primary();
        Ok(payload)
    }

    /// Cmd+V with our own payload. One segment per selection pastes them in order; a
    /// whole-line copy into empty selections inserts above each cursor's line; anything else
    /// replaces every selection with the full text.
    pub fn paste(&mut self, payload: &ClipboardPayload) -> Result<(), EditorError> {
        self.buffer.break_undo_group();
        let n = self.selections.len();
        let eol = self.eol();
        if payload.segments.len() == n && n > 1 && !payload.whole_line {
            let edits: Vec<(Range<usize>, String)> = self
                .selections
                .ranges()
                .iter()
                .zip(&payload.segments)
                .map(|(r, s)| (r.range(), normalize_eol(s, eol)))
                .collect();
            self.paste_edits(edits)?;
        } else if payload.whole_line && self.selections.ranges().iter().all(|r| r.is_empty()) {
            let spread = payload.segments.len() == n;
            let mut edits: Vec<(Range<usize>, String)> = Vec::new();
            for (i, r) in self.selections.ranges().iter().enumerate() {
                let at = self.line_start(self.row_of(r.head));
                let text = if spread {
                    payload.segments[i].clone()
                } else {
                    payload.text.clone()
                };
                match edits.last_mut() {
                    Some((last, t)) if last.start == at => t.push_str(&text),
                    _ => edits.push((at..at, text)),
                }
            }
            let edits = edits
                .into_iter()
                .map(|(r, t)| (r, normalize_eol(&t, eol)))
                .collect::<Vec<_>>();
            self.edit(&edits, UndoGroup::Break)?;
        } else {
            let text = normalize_eol(&payload.text, eol);
            crate::editing::replace_selections(self, &text, UndoGroup::Break)?;
        }
        self.buffer.break_undo_group();
        self.reveal_primary();
        Ok(())
    }

    /// Cmd+V with text from another app. If it has exactly one line per selection (and more
    /// than one selection), the lines are spread across them (`editor.multiCursorPaste`).
    pub fn paste_text(&mut self, text: &str) -> Result<(), EditorError> {
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        let n = self.selections.len();
        let segments = if n > 1 && lines.len() == n {
            lines
        } else {
            vec![text.to_string()]
        };
        self.paste(&ClipboardPayload {
            text: text.to_string(),
            segments,
            whole_line: false,
        })
    }

    fn paste_edits(&mut self, edits: Vec<(Range<usize>, String)>) -> Result<(), EditorError> {
        let spans: Vec<(usize, usize, usize)> = edits
            .iter()
            .map(|(r, t)| (r.start, r.len(), t.len()))
            .collect();
        self.edit_then_select(&edits, UndoGroup::Break, |_, mapped| {
            let mut delta: isize = 0;
            let ranges = spans
                .iter()
                .map(|(start, removed, added)| {
                    let at = (*start as isize + delta) as usize + added;
                    delta += *added as isize - *removed as isize;
                    nv_text::SelRange::cursor(at)
                })
                .collect();
            nv_text::Selections::from_ranges(ranges, mapped.primary_index())
        })
    }
}

/// Convert any `\r\n`, `\r` or `\n` to the buffer's line ending (VS Code normalizes pastes).
fn normalize_eol(text: &str, eol: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(eol);
            }
            '\n' => out.push_str(eol),
            c => out.push(c),
        }
    }
    out
}
