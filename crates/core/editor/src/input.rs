//! Platform text input (macOS `insertText:` / `setMarkedText:`) and the rows the view paints.
//! IME composition works on the primary cursor only; other cursors are left in place.
use crate::{Editor, EditorError, editing};
use nv_display::{ColumnRuns, DisplayLine};
use nv_text::{SelRange, Selections, UndoGroup};
use std::ops::Range;

impl Editor {
    /// Display rows `rows` with their syntax highlights (one highlight query per call).
    pub fn display_lines(&mut self, rows: Range<u32>) -> Vec<DisplayLine> {
        let ranges = self.display_map.render_ranges(&self.rope(), rows.clone());
        let highlights = self.highlights_in(ranges);
        self.display_map
            .lines_with(&self.rope(), rows, &highlights, &self.injections)
    }

    /// The bracket colours of display rows `rows`.
    pub fn bracket_marks_in_rows(
        &mut self,
        rows: Range<u32>,
        independent: bool,
    ) -> Vec<crate::BracketMark> {
        let ranges = self.display_map.render_ranges(&self.rope(), rows);
        ranges
            .into_iter()
            .flat_map(|range| self.bracket_marks(range, independent))
            .collect()
    }

    /// The painted columns of `rows` within their first `columns` (the minimap's view of
    /// them), highlighted with one query over just those columns.
    pub fn column_runs(&mut self, rows: Range<u32>, columns: u32) -> Vec<ColumnRuns> {
        let ranges = self
            .display_map
            .column_ranges(&self.rope(), rows.clone(), columns);
        let highlights = self.highlights_in(ranges);
        self.display_map
            .column_runs(&self.rope(), rows, &highlights, columns)
    }

    /// A hash of each of `rows`' text within its first `columns`: with the highlights, all
    /// that [`Editor::column_runs`] depends on.
    pub fn column_texts(&self, rows: Range<u32>, columns: u32) -> Vec<u64> {
        self.display_map.column_texts(&self.rope(), rows, columns)
    }

    pub fn display_row_count(&self) -> u32 {
        self.display_map.row_count(&self.rope())
    }

    /// Committed text. Without a range it is typed at every cursor exactly like the `type`
    /// command (auto-closing included). With a range (an IME commit over marked text, or the
    /// accent menu) that range is replaced and the primary cursor lands after the new text.
    pub fn input_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
    ) -> Result<(), EditorError> {
        self.catch_up();
        // A commit ends the composition and joins its undo step.
        let group = self.composition_group();
        self.composing = false;
        let Some(range) = range.map(|r| self.clip_range(r)) else {
            let result = editing::type_text(self, text);
            self.reveal_primary();
            return result;
        };
        let end = range.start + text.len();
        self.replace_primary(range, text, SelRange::cursor(end), group)
    }

    /// End the composition without committing anything (macOS `unmarkText`: the marked text
    /// stays); the next composition is its own undo step.
    pub fn end_composition(&mut self) {
        if self.composing {
            self.composing = false;
            self.buf_mut().break_undo_group();
        }
    }

    /// Updates of an active composition join its undo step; anything else starts normally.
    fn composition_group(&self) -> UndoGroup {
        if self.composing {
            UndoGroup::Merge
        } else {
            UndoGroup::Typing
        }
    }

    /// Composition text: replace `range` (default: the primary selection) with `text` and
    /// return the new marked range, or `None` when `text` is empty. `selected` is the IME's
    /// selection inside `text` (bytes); by default the cursor goes after `text`. Read-only
    /// editors mark nothing.
    pub fn input_marked(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) -> Result<Option<Range<usize>>, EditorError> {
        if self.options.read_only {
            return Ok(None);
        }
        self.catch_up();
        let group = self.composition_group();
        let range = self.clip_range(range.unwrap_or_else(|| self.selections.primary().range()));
        let sel = selected
            .map(|s| {
                let start = floor_char_boundary(text, s.start);
                start..floor_char_boundary(text, s.end).max(start)
            })
            .unwrap_or(text.len()..text.len());
        let start = range.start;
        self.replace_primary(
            range,
            text,
            SelRange::new(start + sel.start, start + sel.end),
            group,
        )?;
        // Empty marked text ends the composition.
        self.composing = !text.is_empty();
        Ok(self.composing.then(|| start..start + text.len()))
    }

    pub(crate) fn clip_range(&self, r: Range<usize>) -> Range<usize> {
        let len = self.rope().len_bytes();
        let start = self.rope().clip(r.start.min(len), nv_text::Bias::Left);
        let end = self
            .rope()
            .clip(r.end.min(len).max(start), nv_text::Bias::Right);
        start..end
    }

    /// Replace `range` with `text`; the primary selection becomes `primary` (offsets in the
    /// new text), the others follow the edit.
    fn replace_primary(
        &mut self,
        range: Range<usize>,
        text: &str,
        primary: SelRange,
        group: UndoGroup,
    ) -> Result<(), EditorError> {
        if self.options.read_only {
            return Ok(());
        }
        if range.is_empty() && text.is_empty() {
            self.selections = replace_primary_range(&self.selections, primary);
            return Ok(());
        }
        let edits = [(range, text.to_string())];
        self.edit_then_select(&edits, group, |_, mapped| {
            replace_primary_range(mapped, primary)
        })?;
        self.reveal_primary();
        Ok(())
    }
}

/// The largest char boundary of `text` at or before `i` (clamped to its length).
fn floor_char_boundary(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn replace_primary_range(selections: &Selections, primary: SelRange) -> Selections {
    let mut ranges = selections.ranges().to_vec();
    let ix = selections.primary_index();
    ranges[ix] = primary;
    Selections::from_ranges(ranges, ix)
}
