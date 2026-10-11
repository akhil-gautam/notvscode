//! Soft wrap in the editor: the wrapping spec, where a cursor on a wrap boundary is drawn
//! (its affinity), the per-document word wrap override, and buffer (not display) lines and
//! columns.
use crate::Editor;
use nv_display::{DisplayPoint, WrapSpec};
use nv_text::{Affinity, Bias, SelRange, Selections};

impl Editor {
    /// Wrap every line at `spec` (`None`: no wrap). Keeps the model position at the top of the
    /// viewport at the top. Returns whether anything changed.
    pub fn set_wrap(&mut self, spec: Option<WrapSpec>) -> bool {
        if self.large_file {
            // The display stays unwrapped; the spec is kept for `reevaluate_large_file`.
            self.wrap_request = spec;
            return false;
        }
        let tab_size = self.display_map.tab_size();
        if self.display_map.wrap() == spec.map(|s| WrapSpec { tab_size, ..s }) {
            // Every frame asks: the same spec costs nothing (not even finding the top row).
            return false;
        }
        let changed = self.rewrap_keeping_top(|map, rope| map.set_wrap(rope, spec));
        if changed
            && spec.is_some()
            && let Some(top) = self.pending_top.take()
        {
            self.set_view_top(top);
        }
        // A reveal made while the text was still unwrapped: redo it on the wrapped rows.
        if changed
            && spec.is_some()
            && let Some((offset, centre)) = self.pending_reveal.take()
        {
            match centre {
                true => self.reveal_offset_center(offset),
                false => self.reveal_offset_center_if_outside(offset),
            }
        }
        changed
    }

    /// Whether the text is meant to wrap but no layout has wrapped it yet.
    pub(crate) fn wrap_pending(&self) -> bool {
        !self.large_file && self.word_wrap_enabled() && self.display_map.wrap().is_none()
    }

    /// Run a change to the display map that re-wraps, keeping the model position at the top
    /// of the viewport at the top.
    pub(crate) fn rewrap_keeping_top(
        &mut self,
        change: impl FnOnce(&mut nv_display::DisplayMap, &nv_text::Rope) -> bool,
    ) -> bool {
        self.rewraps.set(self.rewraps.get() + 1);
        let rope = self.rope();
        let top_row = self.row_at_layout(self.scroll_row());
        let fraction = self.scroll_row() - self.layout_row(top_row);
        let top = self.display_map.row_range(&rope, top_row).start;
        if !change(&mut self.display_map, &rope) {
            return false;
        }
        let row = self.display_map.to_display(&rope, top).row;
        self.scroll_row_internal(self.layout_row(row) + fraction.max(0.0));
        true
    }

    /// How many display changes went through `rewrap_keeping_top`: an unchanged wrap spec
    /// goes through none.
    pub fn rewraps_run(&self) -> u64 {
        self.rewraps.get()
    }

    pub fn wrap_spec(&self) -> Option<WrapSpec> {
        self.display_map.wrap()
    }

    /// Where `offset` is drawn; on a wrap boundary `affinity` picks the row.
    pub fn display_point_with(&self, offset: usize, affinity: Affinity) -> DisplayPoint {
        self.display_map
            .to_display_with(&self.rope(), offset, affinity)
    }

    /// Where the primary selection's head is drawn (its own affinity applied).
    pub fn cursor_display_point(&self) -> DisplayPoint {
        let head = self.selections.primary();
        self.display_point_with(head.head, head.affinity)
    }

    /// Used by the view after a click or drag that ended on a row end.
    pub fn set_primary_affinity(&mut self, affinity: Affinity) {
        let primary = self.selections.primary_index();
        let ranges: Vec<SelRange> = self
            .selections
            .ranges()
            .iter()
            .enumerate()
            .map(|(i, r)| match i == primary {
                true => SelRange { affinity, ..*r },
                false => *r,
            })
            .collect();
        self.selections = Selections::from_ranges(ranges, primary);
    }

    /// The visual column of `offset` in its buffer line (tabs to stops), 0-based.
    pub fn buffer_visual_column(&self, offset: usize) -> u32 {
        self.display_map.buffer_visual_column(&self.rope(), offset)
    }

    /// The cell column of `offset` in its buffer line (fullwidth and astral chars two), the
    /// one [`Editor::offset_at_buffer_column`] inverts.
    pub fn buffer_cell_column(&self, offset: usize) -> u32 {
        self.display_map.buffer_cell_column(&self.rope(), offset)
    }

    /// The offset on buffer row `row` at visual column `column` of the whole line.
    pub fn offset_at_buffer_column(&self, row: usize, column: u32, bias: Bias) -> usize {
        self.display_map
            .offset_at_buffer_column(&self.rope(), row as u32, column, bias)
    }

    /// The buffer's lines, whatever is folded or wrapped.
    pub fn line_count(&self) -> u32 {
        self.rope().len_lines() as u32
    }

    /// `editor.action.toggleWordWrap`'s per-document state: `Some(true)` wrap on,
    /// `Some(false)` off.
    pub fn word_wrap_override(&self) -> Option<bool> {
        self.word_wrap_override
    }

    /// Carries a document's Alt+Z state over to a replacement editor.
    pub fn set_word_wrap_override(&mut self, state: Option<bool>) {
        self.word_wrap_override = state;
    }

    /// `editor.wordWrap` is not `off` (kept current by the view, so a toggle before the first
    /// layout still knows the state).
    pub fn set_word_wrap_setting(&mut self, on: bool) {
        self.word_wrap_setting = on;
    }

    /// Whether this document wraps: its Alt+Z override, else the setting.
    pub fn word_wrap_enabled(&self) -> bool {
        self.word_wrap_override.unwrap_or(self.word_wrap_setting)
    }

    /// VS Code `ToggleWordWrapAction.run`: clears the override if there is one, else sets it
    /// to the opposite of the current state.
    pub fn toggle_word_wrap(&mut self) {
        self.word_wrap_override = match self.word_wrap_override {
            Some(_) => None,
            None => Some(!self.word_wrap_enabled()),
        };
    }

    /// Whether another display row of the same buffer line follows display row `row`.
    pub(crate) fn row_continues(&self, row: u32) -> bool {
        let rope = self.rope();
        let end = self.display_map.row_range(&rope, row).end;
        end < rope
            .line_range(self.display_map.buffer_row_of(&rope, row) as usize)
            .end
    }
}
