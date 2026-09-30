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

    /// Press. Shift extends the primary selection from the unit of the last plain click (VS
    /// Code's `selectionStart`); alt adds a cursor, or with several cursors removes the one
    /// whose selection contains the click (`createCursor`). The primary never changes on alt.
    pub fn mouse_down(&mut self, offset: usize, kind: ClickKind, shift: bool, alt: bool) {
        self.find_session = None;
        self.composing = false;
        let offset = self.rope().clip(offset, Bias::Left);
        let unit = self.click_unit(offset, kind);
        if shift {
            let origin = match &self.selection_start {
                Some((origin, sel)) if *sel == self.selections => origin.clone(),
                _ => {
                    let anchor = self.selections.primary().anchor;
                    anchor..anchor
                }
            };
            let range = if !origin.is_empty() && offset <= origin.start {
                SelRange::new(origin.end, unit.start)
            } else {
                SelRange::new(
                    origin.start,
                    if offset < origin.start {
                        unit.start
                    } else {
                        unit.end
                    },
                )
            };
            self.set_selections(Selections::single(range));
            self.selection_start = Some((origin.clone(), self.selections.clone()));
            self.drag = Some(Drag {
                kind,
                origin,
                dragged: range.range(),
            });
            return;
        }
        if alt {
            let sel = &self.selections;
            let hit = sel
                .ranges()
                .iter()
                .position(|r| r.start() <= offset && offset <= r.end());
            if let (Some(ix), true, ClickKind::Single) = (hit, sel.len() > 1, kind) {
                let primary = sel.primary_index();
                let ranges: Vec<SelRange> = sel
                    .ranges()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != ix)
                    .map(|(_, r)| *r)
                    .collect();
                // Removing the primary itself promotes the next cursor in text order.
                let primary = if ix < primary { primary - 1 } else { primary };
                let primary = primary.min(ranges.len() - 1);
                self.set_selections(Selections::from_ranges(ranges, primary));
                self.drag = None;
                return;
            }
            let mut ranges = sel.ranges().to_vec();
            let primary = sel.primary_index();
            let added = SelRange::new(unit.start, unit.end);
            ranges.push(added);
            self.set_selections(Selections::from_ranges(ranges, primary));
            self.drag = Some(Drag {
                kind,
                origin: unit.clone(),
                dragged: unit,
            });
            return;
        }
        self.set_selections(Selections::single(SelRange::new(unit.start, unit.end)));
        self.selection_start = Some((unit.clone(), self.selections.clone()));
        self.drag = Some(Drag {
            kind,
            origin: unit.clone(),
            dragged: unit,
        });
    }

    /// Drag with the button held: the dragged selection spans the pressed unit and the unit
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
        let ix = ranges
            .iter()
            .position(|r| r.range() == drag.dragged)
            .unwrap_or(primary);
        ranges[ix] = range;
        self.selections = Selections::from_ranges(ranges, primary);
        let dragged = self
            .selections
            .ranges()
            .iter()
            .find(|r| r.start() <= range.start() && range.end() <= r.end())
            .map_or(range.range(), SelRange::range);
        if let Some(d) = &mut self.drag {
            d.dragged = dragged;
        }
        if let Some((_, sel)) = &mut self.selection_start {
            *sel = self.selections.clone();
        }
        self.check_snippet();
    }

    pub fn mouse_up(&mut self) {
        self.drag = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
}
