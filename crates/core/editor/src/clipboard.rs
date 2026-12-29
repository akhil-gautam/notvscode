//! Copy, cut and paste. The system clipboard carries plain text plus this payload as JSON
//! metadata, so multi-cursor and whole-line copies paste back the VS Code way.
use crate::{Editor, EditorError};
use nv_text::UndoGroup;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPayload {
    /// What other apps see: the segments joined with the buffer's line ending.
    pub text: String,
    /// VS Code's copied entries in document order (its `multicursorText` when more than one).
    pub segments: Vec<String>,
    /// VS Code `isFromEmptySelection`: copied from a single empty selection, so `text` is a
    /// whole line and pastes above the cursor's line.
    pub from_empty_selection: bool,
}

impl Editor {
    /// Cmd+C (VS Code `getPlainTextToCopy`, `emptySelectionClipboard` on). Selections in
    /// document order; an empty one copies its line and a line break, once per line; a
    /// non-empty one copies its text.
    pub fn copy(&self) -> ClipboardPayload {
        let eol = self.eol();
        let ranges = self.selections.ranges();
        let mut segments = Vec::new();
        let mut prev_row = None;
        for r in ranges {
            let row = self.row_of(r.start());
            if !r.is_empty() {
                segments.push(self.rope().slice(r.range()).into_owned());
            } else if prev_row != Some(row) {
                segments.push(format!("{}{eol}", self.line_text(row)));
            }
            prev_row = Some(row);
        }
        ClipboardPayload {
            text: segments.join(eol),
            segments,
            from_empty_selection: ranges.len() == 1 && ranges[0].is_empty(),
        }
    }

    /// `workbench.action.terminal.runSelectedText`: the primary selection's text; with an empty
    /// selection, the trimmed text of the line its anchor is on.
    pub fn text_to_run(&self) -> String {
        let sel = self.selections.primary();
        if sel.is_empty() {
            let row = self.row_of(sel.anchor);
            return self.line_text(row).trim().to_string();
        }
        self.rope().slice(sel.range()).into_owned()
    }

    /// Cmd+X: copy, then delete each selection (VS Code `cut`). An empty selection deletes
    /// its line and line break, the last line from the end of the line above unless an
    /// earlier range already ends on it. Each cursor lands at the start of its range.
    pub fn cut(&mut self) -> Result<ClipboardPayload, EditorError> {
        self.catch_up();
        self.composing = false;
        let payload = self.copy();
        if self.options.read_only {
            return Ok(payload);
        }
        let last_row = self.row_of(self.rope().len_bytes());
        let mut cuts: Vec<Range<usize>> = Vec::new();
        for r in self.selections.ranges() {
            if !r.is_empty() {
                cuts.push(r.range());
                continue;
            }
            let row = self.row_of(r.head);
            let prev_end_row = cuts.last().map(|c| self.row_of(c.end));
            let range = if row < last_row {
                self.line_start(row)..self.line_start(row + 1)
            } else if row > 0 && prev_end_row != Some(row) {
                self.line_range(row - 1).end..self.line_range(row).end
            } else {
                self.line_range(row)
            };
            cuts.push(range);
        }
        // Cursors on one line cut it once (VS Code drops the overlapping commands).
        let mut merged: Vec<Range<usize>> = Vec::new();
        for c in cuts {
            match merged.last_mut() {
                Some(last) if c.start < last.end || c == *last => last.end = last.end.max(c.end),
                _ => merged.push(c),
            }
        }
        let edits: Vec<(Range<usize>, String)> =
            merged.into_iter().map(|r| (r, String::new())).collect();
        self.buf_mut().break_undo_group();
        let offsets = vec![0; edits.len()];
        let primary = self
            .selections
            .primary_index()
            .min(edits.len().saturating_sub(1));
        self.edit_placing(&edits, &offsets, primary, UndoGroup::Break)?;
        self.buf_mut().break_undo_group();
        self.reveal_primary();
        Ok(payload)
    }

    /// Cmd+V with our own payload (VS Code `paste`). With several selections, entries that
    /// match their count are pasted one per selection in document order; otherwise a line
    /// copied from an empty selection goes above each empty selection's line (until the first
    /// non-empty selection), and anything else replaces every selection with the whole text.
    pub fn paste(&mut self, payload: &ClipboardPayload) -> Result<(), EditorError> {
        let pieces = (payload.segments.len() > 1).then_some(payload.segments.as_slice());
        self.paste_with(&payload.text, pieces, payload.from_empty_selection)
    }

    /// Cmd+V with text from another app. With several selections and one line per selection
    /// (after dropping one trailing line break), the lines are spread across them
    /// (`editor.multiCursorPaste: spread`).
    pub fn paste_text(&mut self, text: &str) -> Result<(), EditorError> {
        self.paste_with(text, None, false)
    }

    fn paste_with(
        &mut self,
        text: &str,
        pieces: Option<&[String]>,
        on_new_line: bool,
    ) -> Result<(), EditorError> {
        self.catch_up();
        self.composing = false;
        self.pasted = None;
        let n = self.selections.len();
        let eol = self.eol();
        let distributed: Option<Vec<String>> = if n == 1 {
            None
        } else if let Some(p) = pieces.filter(|p| p.len() == n) {
            Some(p.to_vec())
        } else if on_new_line {
            None
        } else {
            let trimmed = text.strip_suffix('\n').unwrap_or(text);
            let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
            let lines = split_lines(trimmed);
            (lines.len() == n).then_some(lines)
        };
        self.buf_mut().break_undo_group();
        match distributed {
            Some(pieces) => {
                let edits: Vec<(Range<usize>, String)> = self
                    .selections
                    .ranges()
                    .iter()
                    .zip(&pieces)
                    .map(|(r, s)| (r.range(), normalize_eol(s, eol)))
                    .collect();
                self.paste_edits(edits)?;
            }
            None => self.simple_paste(&normalize_eol(text, eol), on_new_line)?,
        }
        self.buf_mut().break_undo_group();
        if let Some(range) = self.pasted.clone() {
            crate::auto_indent::paste_reindent(self, range)?;
        }
        self.reveal_primary();
        Ok(())
    }

    /// VS Code `_simplePaste`: the text replaces each selection, except that a whole line
    /// (its only line break at its end) copied from an empty selection is inserted at the
    /// start of each empty selection's line, that cursor staying where it is.
    fn simple_paste(&mut self, text: &str, mut on_new_line: bool) -> Result<(), EditorError> {
        let whole_line = text.find('\n').is_some_and(|i| i == text.len() - 1);
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut places: Vec<Option<usize>> = Vec::new();
        for r in self.selections.ranges() {
            if !r.is_empty() {
                on_new_line = false;
            }
            if on_new_line && whole_line {
                let at = self.line_start(self.row_of(r.head));
                match edits.last_mut() {
                    Some((last, t)) if *last == (at..at) => t.push_str(text),
                    _ => edits.push((at..at, text.to_string())),
                }
                places.push(None);
            } else {
                edits.push((r.range(), text.to_string()));
                places.push(Some(edits.len() - 1));
            }
        }
        let heads: Vec<(usize, Option<usize>)> = self
            .selections
            .ranges()
            .iter()
            .zip(places)
            .map(|(r, p)| (r.head, p))
            .collect();
        let spans: Vec<(usize, usize, usize)> = edits
            .iter()
            .map(|(r, t)| (r.start, r.len(), t.len()))
            .collect();
        let pasted = (spans.len() == 1).then(|| spans[0].0..spans[0].0 + spans[0].2);
        let result = self.edit_then_select(&edits, UndoGroup::Break, |_, mapped| {
            // Where each edit's text ends in the new document.
            let mut delta: isize = 0;
            let ends: Vec<usize> = spans
                .iter()
                .map(|&(start, removed, added)| {
                    let end = (start as isize + delta) as usize + added;
                    delta += added as isize - removed as isize;
                    end
                })
                .collect();
            let ranges = heads
                .iter()
                .zip(mapped.ranges())
                .map(|(&(_, place), m)| match place {
                    Some(i) => nv_text::SelRange::cursor(ends[i]),
                    None => nv_text::SelRange::cursor(m.head),
                })
                .collect();
            nv_text::Selections::from_ranges(ranges, mapped.primary_index())
        });
        if result.is_ok() {
            self.pasted = pasted;
        }
        result
    }

    /// Where the last paste put its text, when it was one text at one cursor (what format on
    /// paste formats); `None` after any other paste. Read once.
    pub fn take_pasted(&mut self) -> Option<Range<usize>> {
        self.pasted.take()
    }

    fn paste_edits(&mut self, edits: Vec<(Range<usize>, String)>) -> Result<(), EditorError> {
        let offsets: Vec<usize> = edits.iter().map(|(_, t)| t.len()).collect();
        let primary = self.selections.primary_index();
        self.edit_placing(&edits, &offsets, primary, UndoGroup::Break)
    }
}

/// VS Code `splitLines`: split on `\r\n`, `\r` or `\n`.
fn split_lines(text: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(String::new());
            }
            '\n' => lines.push(String::new()),
            c => lines.last_mut().expect("never empty").push(c),
        }
    }
    lines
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
