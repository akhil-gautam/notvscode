//! View zones (VS Code's `IViewZone`): blank space of whole or fractional line heights
//! below a line, where the view shows a widget (peek, the problem navigator). Zones are not
//! text: display rows stay buffer rows, and a zone only moves the rows below it down. The
//! vertical layout (`layout rows`) counts zone heights in line units, and
//! [`Editor::scroll_row`] is a position in it.
use crate::Editor;
use nv_text::{Assoc, ChangeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZoneId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Zone {
    id: ZoneId,
    /// The end of the line the zone follows, or for a zone above a line (`above`) the start
    /// of that line; it moves with edits.
    anchor: usize,
    rows: f32,
    /// Where the zone's arrow points, if it has one; it moves with edits.
    arrow: Option<usize>,
    /// The zone is above the line `anchor` starts (VS Code's code lens zones follow the
    /// decoration on that line: a line break typed at the end of the line before it leaves
    /// the zone with its line). It follows the row before it, or is above the first row.
    above: bool,
    /// For a zone above a line: where the text of that line ended when it was added, moved
    /// with edits (VS Code's lens decoration range, which never grows at its edges). The
    /// lens is invalid once an edit has deleted all of that text. `None` for an empty line.
    span_end: Option<usize>,
    /// The order among zones that follow the same row, then by id (`LinesLayout` orders
    /// whitespace by `ordinal ?? afterColumn`, WB 1265723): a zone widget's is its column
    /// counted from 1 (`O6i`, WB 2666051), a lens zone's VS Code's `afterColumn` of
    /// 1073741824 (`r6i`, WB 2496321). So a peek or problem widget opened on a line comes
    /// before the lens of the next line, which stays with its line.
    ordinal: u32,
}

/// A lens zone's ordinal: after every zone widget at its row.
const LENS_ORDINAL: u32 = 1 << 30;

/// The zones in layout order with the zone rows before each, built once per change of what
/// it depends on (zone edits, text edits, the display rows; not injected text): a lookup is a
/// bisection, not a walk over every zone and its display row.
pub(crate) struct ZoneIndex {
    key: (u64, u64),
    /// Where each zone follows (a display row, -1 above the first row) and its place in
    /// `Editor::zones`, by (row, ordinal, id).
    order: Vec<(i64, usize)>,
    /// `before[i]`: the zone rows of `order[..i]`; the last item is the total.
    before: Vec<f32>,
}

/// Where a zone is in the vertical layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneLayout {
    pub id: ZoneId,
    /// The display row the zone follows.
    pub after_row: u32,
    /// The layout row where the zone starts (just below `after_row`).
    pub top: f32,
    pub rows: f32,
    /// The buffer offset the zone's arrow points at.
    pub arrow: Option<usize>,
    /// The zone is above the first row; `after_row` is 0 for it, like the zone below row 0.
    pub above_first: bool,
}

impl Editor {
    /// Add a zone `rows` tall below the line of `offset`.
    pub fn add_zone(&mut self, offset: usize, rows: f32) -> ZoneId {
        self.next_zone += 1;
        self.zone_rev += 1;
        let id = ZoneId(self.next_zone);
        // VS Code anchors a zone at its line's last column: text typed or lines added at the
        // line's start leave it under the line.
        let rope = self.rope();
        let offset = offset.min(rope.len_bytes());
        let row = rope.byte_to_line(offset);
        let range = rope.line_range(row);
        let anchor = range.end;
        let column = (offset.saturating_sub(range.start) + 1).min(LENS_ORDINAL as usize - 1);
        self.zones.push(Zone {
            id,
            anchor,
            rows: rows.max(0.0),
            arrow: None,
            above: false,
            span_end: None,
            ordinal: column as u32,
        });
        id
    }

    /// Add a zone `rows` tall above the line of `offset` (VS Code's code lens zones): below
    /// the line before it, or above the first row for the first line. It stays with the line
    /// when text is inserted before it.
    pub fn add_zone_above(&mut self, offset: usize, rows: f32) -> ZoneId {
        let id = self.add_zone(offset, rows);
        let rope = self.rope();
        let row = rope.byte_to_line(offset.min(rope.len_bytes()));
        let range = rope.line_range(row);
        let (start, end) = (range.start, range.end);
        if let Some(z) = self.zones.iter_mut().find(|z| z.id == id) {
            z.anchor = start;
            z.above = true;
            z.span_end = (start < end).then_some(end);
            z.ordinal = LENS_ORDINAL;
        }
        id
    }

    /// A zone's row is its anchor's display row, which injected text never changes: wrapping
    /// ignores injections (final review B-4, handed on). If wrapping ever counts injected
    /// text, `injection_generation` belongs in this key again.
    fn zone_key(&self) -> (u64, u64) {
        (self.zone_rev, self.display_generation())
    }

    fn with_zone_index<R>(&self, f: impl FnOnce(&ZoneIndex) -> R) -> R {
        let key = self.zone_key();
        let mut slot = self.zone_index.borrow_mut();
        if slot.as_ref().is_none_or(|i| i.key != key) {
            let mut order: Vec<(i64, usize)> = self
                .zones
                .iter()
                .enumerate()
                .map(|(ix, z)| (self.zone_after(z), ix))
                .collect();
            order.sort_by_key(|&(after, ix)| {
                let z = &self.zones[ix];
                (after, z.ordinal, z.id)
            });
            let mut before = Vec::with_capacity(order.len() + 1);
            let mut sum = 0.0;
            before.push(sum);
            for &(_, ix) in &order {
                sum += self.zones[ix].rows;
                before.push(sum);
            }
            self.zone_index_builds.set(self.zone_index_builds.get() + 1);
            *slot = Some(ZoneIndex { key, order, before });
        }
        f(slot.as_ref().expect("just built"))
    }

    /// Where `z` follows: a display row, or -1 above the first row.
    fn zone_after(&self, z: &Zone) -> i64 {
        let row = i64::from(self.display_point(z.anchor).row);
        if z.above { row - 1 } else { row }
    }

    pub fn set_zone_rows(&mut self, id: ZoneId, rows: f32) {
        self.set_zone_rows_unsettled(id, rows);
        self.settle_zones();
    }

    /// [`Self::set_zone_rows`] without keeping the scroll position in range: for a caller
    /// that changes many zones and then calls [`Self::settle_zones`] once.
    /// The same height again changes nothing (a lens reply resizes every zone it keeps).
    pub fn set_zone_rows_unsettled(&mut self, id: ZoneId, rows: f32) {
        let rows = rows.max(0.0);
        if let Some(z) = self.zones.iter_mut().find(|z| z.id == id)
            && z.rows != rows
        {
            z.rows = rows;
            self.zone_rev += 1;
        }
    }

    /// Keep the scroll position in range after zones changed.
    pub fn settle_zones(&mut self) {
        self.set_scroll_row(self.scroll_row());
    }

    /// Point the zone's arrow at `offset` (VS Code `ZoneWidget` `showArrow`), or remove it.
    pub fn set_zone_arrow(&mut self, id: ZoneId, offset: Option<usize>) {
        let len = self.rope().len_bytes();
        let offset = offset.map(|o| self.rope().clip(o.min(len), nv_text::Bias::Left));
        if let Some(z) = self.zones.iter_mut().find(|z| z.id == id) {
            z.arrow = offset;
        }
    }

    /// The zone above a line has lost all of that line's text to edits (VS Code's `isValid()`
    /// of a lens decoration whose range collapsed).
    pub fn zone_collapsed(&self, id: ZoneId) -> bool {
        self.zones
            .iter()
            .find(|z| z.id == id)
            .is_some_and(|z| z.span_end.is_some_and(|e| e <= z.anchor))
    }

    /// `false` when there is no such zone.
    pub fn remove_zone(&mut self, id: ZoneId) -> bool {
        let removed = self.remove_zone_unsettled(id);
        self.settle_zones();
        removed
    }

    /// [`Self::remove_zone`] without [`Self::settle_zones`].
    pub fn remove_zone_unsettled(&mut self, id: ZoneId) -> bool {
        self.zone_rev += 1;
        let before = self.zones.len();
        self.zones.retain(|z| z.id != id);
        self.zones.len() != before
    }

    /// The zones, top to bottom (zones after one row by column, a lens zone last, then in the
    /// order they were added).
    pub fn zones(&self) -> Vec<ZoneLayout> {
        self.zone_layouts.set(self.zone_layouts.get() + 1);
        self.zones_laid
            .set(self.zones_laid.get() + self.zones.len() as u64);
        self.with_zone_index(|idx| {
            idx.order
                .iter()
                .enumerate()
                .map(|(i, &(after, ix))| {
                    let z = &self.zones[ix];
                    ZoneLayout {
                        id: z.id,
                        after_row: after.max(0) as u32,
                        top: after as f32 + 1.0 + idx.before[i],
                        rows: z.rows,
                        arrow: z.arrow,
                        above_first: after < 0,
                    }
                })
                .collect()
        })
    }

    /// The zones that show in layout rows `top..bottom`, top to bottom: found by bisection on
    /// the index, so a frame costs the zones it shows, not every zone of the document.
    pub fn zones_between(&self, top: f32, bottom: f32) -> Vec<ZoneLayout> {
        self.with_zone_index(|idx| {
            let top_of = |i: usize| idx.order[i].0 as f32 + 1.0 + idx.before[i];
            let rows_of = |i: usize| self.zones[idx.order[i].1].rows;
            // Zone `i` ends where zone `i + 1` or the next row may start, so the end is
            // increasing in `i`.
            let (mut lo, mut hi) = (0, idx.order.len());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if top_of(mid) + rows_of(mid) <= top {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let first = lo;
            let mut out = Vec::new();
            for i in first..idx.order.len() {
                if top_of(i) >= bottom {
                    break;
                }
                let (after, ix) = idx.order[i];
                let z = &self.zones[ix];
                out.push(ZoneLayout {
                    id: z.id,
                    after_row: after.max(0) as u32,
                    top: top_of(i),
                    rows: z.rows,
                    arrow: z.arrow,
                    above_first: after < 0,
                });
            }
            self.zones_laid
                .set(self.zones_laid.get() + out.len() as u64);
            out
        })
    }

    /// How many `ZoneLayout`s were made so far: a frame that shows few zones makes few.
    pub fn zones_laid_out(&self) -> u64 {
        self.zones_laid.get()
    }

    /// How many times the zone index was built: lookups reuse it until a zone, the text or
    /// the display rows change (tests count it).
    pub fn zone_indexes_built(&self) -> u64 {
        self.zone_index_builds.get()
    }

    /// How many times the zone layout was built (a `Vec` each): finding the row at a layout
    /// position does not build it.
    pub fn zone_layouts_built(&self) -> u64 {
        self.zone_layouts.get()
    }

    /// Zone rows above display row `row`.
    fn zone_rows_before(&self, row: u32) -> f32 {
        self.with_zone_index(|idx| {
            let n = idx
                .order
                .partition_point(|&(after, _)| after < i64::from(row));
            idx.before[n]
        })
    }

    /// Where display row `row` starts in the vertical layout.
    pub fn layout_row(&self, row: u32) -> f32 {
        if self.zones.is_empty() {
            return row as f32;
        }
        row as f32 + self.zone_rows_before(row)
    }

    /// The layout's height in rows: every display row and every zone.
    pub fn layout_rows(&self) -> f32 {
        self.display_row_count() as f32 + self.with_zone_index(|idx| idx.before[idx.order.len()])
    }

    /// The display row at layout position `y` (a zone belongs to the row above it); rows
    /// past the end give the last row.
    pub fn row_at_layout(&self, y: f32) -> u32 {
        let last = self.display_row_count().saturating_sub(1);
        if self.zones.is_empty() {
            return (y.max(0.0).floor() as u32).min(last);
        }
        // The layout row where display row `row` and the zones below it end is increasing in
        // `row`: the answer is the first row it passes `y`. Bisecting on it costs
        // O(log rows × log zones) and builds nothing, wherever the scroll is.
        let end_of = |row: u32| {
            let zone_rows = self.with_zone_index(|idx| {
                let n = idx
                    .order
                    .partition_point(|&(after, _)| after <= i64::from(row));
                idx.before[n]
            });
            row as f32 + 1.0 + zone_rows
        };
        let (mut lo, mut hi) = (0, last);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if y < end_of(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo
    }

    /// Layout position `y` as a (fractional) display row, for views that draw display rows
    /// only (the minimap); inside a zone it is the end of the row above.
    pub fn display_scroll(&self, y: f32) -> f32 {
        if self.zones.is_empty() {
            return y;
        }
        let row = self.row_at_layout(y);
        row as f32 + (y - self.layout_row(row)).clamp(0.0, 1.0)
    }

    /// The layout position of (fractional) display row `d`; the inverse of
    /// [`Editor::display_scroll`].
    pub fn layout_scroll(&self, d: f32) -> f32 {
        if self.zones.is_empty() {
            return d;
        }
        let last = self.display_row_count().saturating_sub(1);
        let row = (d.max(0.0).floor() as u32).min(last);
        self.layout_row(row) + (d - row as f32)
    }

    /// Whether any zone is showing.
    pub fn has_zones(&self) -> bool {
        !self.zones.is_empty()
    }

    /// Scroll so layout rows `top..bottom` are visible, the top first if they do not fit
    /// (a zone and the line above it, when a zone widget opens).
    pub fn reveal_layout_rows(&mut self, top: f32, bottom: f32) {
        let rows = self.viewport_rows() as f32;
        let scroll = self.scroll_row();
        if top < scroll || bottom - top > rows {
            self.set_scroll_row(top);
        } else if bottom > scroll + rows {
            self.set_scroll_row(bottom - rows);
        }
    }

    pub(crate) fn map_zones(&mut self, changes: &ChangeSet) {
        self.zone_rev += 1;
        for z in &mut self.zones {
            z.anchor = changes.map(z.anchor, if z.above { Assoc::After } else { Assoc::Before });
            z.span_end = z.span_end.map(|e| changes.map(e, Assoc::Before));
            z.arrow = z.arrow.map(|a| changes.map(a, Assoc::Before));
        }
    }
}
