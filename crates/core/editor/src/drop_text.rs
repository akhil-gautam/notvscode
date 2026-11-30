//! Drag and drop of selected text (VS Code `DragAndDropController` / `DragAndDropCommand`).
use crate::Editor;
use nv_text::{SelRange, Selections, UndoGroup};
use std::ops::Range;

impl Editor {
    /// The primary selection's range when it is non-empty, drag-and-drop is enabled, and it
    /// contains `offset` (ends included): what a press at `offset` would start dragging
    /// (VS Code 1.143.0 mouse handler, WB 1043866).
    pub fn drag_source_at(&self, offset: usize) -> Option<Range<usize>> {
        if self.options.read_only || !self.options.drag_and_drop || self.options.column_selection {
            return None;
        }
        let primary = self.selections.primary();
        if primary.is_empty() {
            return None;
        }
        let range = primary.start()..primary.end();
        (offset >= range.start && offset <= range.end).then_some(range)
    }

    /// Move (`copy` false) or copy `source` to `target` and select the text at its new place,
    /// as one undo step. Returns `false`, changing nothing, when read-only, when
    /// `!options.drag_and_drop`, when `options.column_selection` is on, when `source` is empty,
    /// out of bounds or not on char boundaries, when `target` is out of bounds or not on a char
    /// boundary, or when the drop is not allowed (VS Code 1.143.0 `_onEditorMouseDrop` WB
    /// 2959170 and `DragAndDropCommand` WB 2954278).
    pub fn drop_text(&mut self, source: Range<usize>, target: usize, copy: bool) -> bool {
        self.catch_up();
        if self.options.read_only || !self.options.drag_and_drop || self.options.column_selection {
            return false;
        }
        let rope = self.rope();
        let len = rope.len_bytes();
        if source.start >= source.end || source.end > len || target > len {
            return false;
        }
        if !rope.is_boundary(source.start)
            || !rope.is_boundary(source.end)
            || !rope.is_boundary(target)
        {
            return false;
        }
        let inside = target >= source.start && target <= source.end;
        let at_edge = target == source.start || target == source.end;
        if inside && !(copy && at_edge) {
            return false;
        }

        let text = rope.slice(source.clone()).into_owned();
        let text_len = text.len();
        let (edits, new_start) = if copy {
            (vec![(target..target, text)], target)
        } else if target < source.start {
            (
                vec![(target..target, text), (source.clone(), String::new())],
                target,
            )
        } else {
            (
                vec![(source.clone(), String::new()), (target..target, text)],
                target - source.len(),
            )
        };
        let sel = SelRange::new(new_start, new_start + text_len);
        if self
            .edit_then_select(&edits, UndoGroup::Break, |_, _| {
                Selections::from_ranges(vec![sel], 0)
            })
            .is_err()
        {
            return false;
        }
        self.push_undo_stop();
        true
    }
}
