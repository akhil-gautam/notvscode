//! A view's top line and display state as something that outlives its editor: a reload, a
//! revert or a session restore builds a new `Editor` for the same document, and the scroll
//! row of the old one counts display rows (wrapped, with folds hidden) that the new one does
//! not have yet. VS Code saves `firstPosition` (a model position) plus
//! `firstPositionDeltaTop` (bundle offset 1751223) for the same reason.
use crate::Editor;
use crate::folding::FoldingOptions;
use nv_display::WrapSpec;
use nv_text::Bias;

/// The line at the top of a viewport: the buffer offset where its top display row starts,
/// and how far into that row the viewport is (0..1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewTop {
    pub offset: usize,
    pub fraction: f32,
}

/// What shapes an editor's display rows: carried from the editor a reload replaces to its
/// successor before the top is placed, as [`Editor::sibling`] does for a split.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayCarry {
    pub folding: FoldingOptions,
    pub wrap: Option<WrapSpec>,
    pub folded: Vec<(u32, u32)>,
    pub viewport_extent: f32,
}

/// Where the lines of one text went in a changed copy of it: the common leading and trailing
/// lines keep their place (shifted by the change in length), the lines between are gone.
/// VS Code's `ModelService.updateModel` pushes the minimal edit (common prefix and suffix)
/// for the same reason: what is outside it keeps its decorations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMap {
    prefix: u32,
    old_len: u32,
    suffix: u32,
    new_len: u32,
}

impl LineMap {
    pub fn between(old: &nv_text::Rope, new: &nv_text::Rope) -> Self {
        let (old_len, new_len) = (old.len_lines(), new.len_lines());
        let most = old_len.min(new_len);
        let mut prefix = 0;
        while prefix < most && old.line_text(prefix) == new.line_text(prefix) {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < most - prefix
            && old.line_text(old_len - 1 - suffix) == new.line_text(new_len - 1 - suffix)
        {
            suffix += 1;
        }
        Self {
            prefix: prefix as u32,
            old_len: old_len as u32,
            suffix: suffix as u32,
            new_len: new_len as u32,
        }
    }

    /// The line of the new text that old `line` became; `None` when it was changed.
    pub fn map(&self, line: u32) -> Option<u32> {
        if line < self.prefix {
            Some(line)
        } else if line >= self.old_len - self.suffix && line < self.old_len {
            Some(line + self.new_len - self.old_len)
        } else {
            None
        }
    }
}

impl DisplayCarry {
    /// Keep the folds whose first and last line both survive `map`, at their new lines: a
    /// fold is a range of lines of the old text, and the text it was in has changed.
    pub fn map_folds(&mut self, map: impl Fn(u32) -> Option<u32>) {
        self.folded = self
            .folded
            .iter()
            .filter_map(|&(a, b)| Some((map(a)?, map(b)?)))
            .collect();
    }
}

impl Editor {
    /// The model position at the top of the viewport and the fraction of its row scrolled
    /// past (`firstPosition` and `firstPositionDeltaTop`).
    pub fn view_top(&self) -> ViewTop {
        let top_row = self.row_at_layout(self.scroll_row());
        ViewTop {
            offset: self.display_map.row_range(&self.rope(), top_row).start,
            fraction: (self.scroll_row() - self.layout_row(top_row)).max(0.0),
        }
    }

    /// Scroll so `top.offset` (clipped into the text) is at the top of the viewport, in the
    /// display this editor has now: set the wrap and the folds first.
    pub fn set_view_top(&mut self, top: ViewTop) {
        let rope = self.rope();
        let offset = rope.clip(top.offset.min(rope.len_bytes()), Bias::Left);
        let row = self.display_map.to_display(&rope, offset).row;
        self.scroll_row_internal(self.layout_row(row) + top.fraction);
        self.pending_reveal = None;
        self.pending_top = self.wrap_pending().then_some(top);
    }

    /// The display state a replacement editor needs before [`Editor::set_view_top`].
    pub fn display_carry(&self) -> DisplayCarry {
        DisplayCarry {
            folding: self.fold_options,
            wrap: self.wrap_spec().or(self.wrap_request),
            folded: self.folded_ranges(),
            viewport_extent: self.viewport_extent,
        }
    }

    /// Wrap, fold and size this editor as the one `carry` was taken from was. The folds that
    /// are not regions of this text any more are dropped (`apply_folded_ranges`).
    pub fn apply_display_carry(&mut self, carry: &DisplayCarry) {
        self.set_viewport_extent(carry.viewport_extent);
        self.set_folding_options(carry.folding);
        self.set_wrap(carry.wrap);
        if !carry.folded.is_empty() {
            self.refresh_folding();
            self.apply_folded_ranges(&carry.folded);
        }
    }
}
