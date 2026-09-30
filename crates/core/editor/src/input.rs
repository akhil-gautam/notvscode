//! Platform text input (macOS `insertText:` / `setMarkedText:`) and the rows the view paints.
//! IME composition works on the primary cursor only; other cursors are left in place.
use crate::{Editor, EditorError, editing};
use nv_display::DisplayLine;
use nv_text::{SelRange, Selections, UndoGroup};
use std::ops::Range;

impl Editor {
    /// Display rows `rows` with their syntax highlights (one highlight query per call).
    pub fn display_lines(&mut self, rows: Range<u32>) -> Vec<DisplayLine> {
        let range = self.display_map.render_range(self.rope(), rows.clone());
        let highlights = self.highlights(range);
        self.display_map
            .lines(self.buffer.rope(), rows, &highlights)
    }

    pub fn display_row_count(&self) -> u32 {
        self.display_map.row_count(self.rope())
    }

    /// Committed text. Without a range it is typed at every cursor exactly like the `type`
    /// command (auto-closing included). With a range (an IME commit over marked text, or the
    /// accent menu) that range is replaced and the primary cursor lands after the new text.
    pub fn input_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
    ) -> Result<(), EditorError> {
        let Some(range) = range.map(|r| self.clip_range(r)) else {
            let result = editing::type_text(self, text);
            self.reveal_primary();
            return result;
        };
        let end = range.start + text.len();
        self.replace_primary(range, text, SelRange::cursor(end), UndoGroup::Merge)
    }

    /// Composition text: replace `range` (default: the primary selection) with `text` and
    /// return the new marked range, or `None` when `text` is empty. `selected` is the IME's
    /// selection inside `text` (bytes); by default the cursor goes after `text`.
    pub fn input_marked(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) -> Result<Option<Range<usize>>, EditorError> {
        // Updating an existing composition joins its undo step; a new one starts normally.
        let group = if range.is_some() {
            UndoGroup::Merge
        } else {
            UndoGroup::Typing
        };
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
        Ok((!text.is_empty()).then(|| start..start + text.len()))
    }

    fn clip_range(&self, r: Range<usize>) -> Range<usize> {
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
