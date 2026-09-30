//! Mouse selection model. The view hit-tests to a buffer offset; this decides what gets
//! selected. Alt is VS Code's default `editor.multiCursorModifier` on macOS.
use crate::{Editor, editor::Drag, words};
use nv_text::{Bias, SelRange, Selections};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickKind {
    Single,
    Double,
    Triple,
}

impl ClickKind {
    pub fn from_count(count: usize) -> Self {
        match count {
            0 | 1 => ClickKind::Single,
            2 => ClickKind::Double,
            _ => ClickKind::Triple,
        }
    }
}

impl Editor {
    /// The unit a click of `kind` selects at `offset`: a point, a word, or a whole line
    /// including its line break.
    fn click_unit(&self, offset: usize, kind: ClickKind) -> Range<usize> {
        let row = self.row_of(offset);
        let start = self.line_start(row);
        match kind {
            ClickKind::Single => offset..offset,
            ClickKind::Double => {
                let seps = self.options.word_separators.as_str();
                let u = words::unit_at(&self.line_text(row), offset - start, seps);
                start + u.start..start + u.end
            }
            ClickKind::Triple => start..self.next_line_start(row),
        }
    }

    /// Press. Shift extends the primary selection; alt adds a cursor (or removes the one
    /// already at `offset`).
    pub fn mouse_down(&mut self, offset: usize, kind: ClickKind, shift: bool, alt: bool) {
        let offset = self.rope().clip(offset, Bias::Left);
        let unit = self.click_unit(offset, kind);
        if shift {
            let anchor = self.selections.primary().anchor;
            let head = if offset < anchor {
                unit.start
            } else {
                unit.end
            };
            self.set_selections(Selections::single(SelRange::new(anchor, head)));
            self.drag = Some(Drag {
                kind,
                origin: anchor..anchor,
            });
            return;
        }
        if alt {
            let mut sel = self.selections.clone();
            let existing = sel
                .ranges()
                .iter()
                .position(|r| r.is_empty() && r.head == offset);
            if let (Some(ix), true, ClickKind::Single) = (existing, sel.len() > 1, kind) {
                let ranges: Vec<SelRange> = sel
                    .ranges()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != ix)
                    .map(|(_, r)| *r)
                    .collect();
                let last = ranges.len() - 1;
                self.set_selections(Selections::from_ranges(ranges, last));
                self.drag = None;
                return;
            }
            sel.push(SelRange::new(unit.start, unit.end));
            self.set_selections(sel);
        } else {
            self.set_selections(Selections::single(SelRange::new(unit.start, unit.end)));
        }
        self.drag = Some(Drag { kind, origin: unit });
    }

    /// Drag with the button held: the primary selection spans the pressed unit and the unit
    /// under `offset`, pointing toward the mouse.
    pub fn mouse_drag(&mut self, offset: usize) {
        let Some(drag) = self.drag.clone() else {
            return;
        };
        let offset = self.rope().clip(offset, Bias::Left);
        let unit = self.click_unit(offset, drag.kind);
        let range = if offset < drag.origin.start {
            SelRange::new(drag.origin.end, unit.start)
        } else {
            SelRange::new(drag.origin.start, unit.end.max(drag.origin.end))
        };
        let mut ranges: Vec<SelRange> = self.selections.ranges().to_vec();
        let primary = self.selections.primary_index();
        ranges[primary] = range;
        self.selections = Selections::from_ranges(ranges, primary);
    }

    pub fn mouse_up(&mut self) {
        self.drag = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
}
