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
    /// The end of the line the zone follows; it moves with edits.
    anchor: usize,
    rows: f32,
    /// Where the zone's arrow points, if it has one; it moves with edits.
    arrow: Option<usize>,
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
}

impl Editor {
    /// Add a zone `rows` tall below the line of `offset`.
    pub fn add_zone(&mut self, offset: usize, rows: f32) -> ZoneId {
        self.next_zone += 1;
        let id = ZoneId(self.next_zone);
        // VS Code anchors a zone at its line's last column: text typed or lines added at the
        // line's start leave it under the line.
        let rope = self.rope();
        let row = rope.byte_to_line(offset.min(rope.len_bytes()));
        let anchor = rope.line_range(row).end;
        self.zones.push(Zone {
            id,
            anchor,
            rows: rows.max(0.0),
            arrow: None,
        });
        id
    }

    pub fn set_zone_rows(&mut self, id: ZoneId, rows: f32) {
        if let Some(z) = self.zones.iter_mut().find(|z| z.id == id) {
            z.rows = rows.max(0.0);
        }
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

    /// `false` when there is no such zone.
    pub fn remove_zone(&mut self, id: ZoneId) -> bool {
        let before = self.zones.len();
        self.zones.retain(|z| z.id != id);
        self.set_scroll_row(self.scroll_row());
        self.zones.len() != before
    }

    /// The zones, top to bottom (zones after one row in the order they were added).
    pub fn zones(&self) -> Vec<ZoneLayout> {
        self.zone_layouts.set(self.zone_layouts.get() + 1);
        let mut out: Vec<(u32, &Zone)> = self
            .zones
            .iter()
            .map(|z| (self.display_point(z.anchor).row, z))
            .collect();
        out.sort_by_key(|(row, z)| (*row, z.id));
        let mut above = 0.0;
        out.into_iter()
            .map(|(after_row, z)| {
                let top = after_row as f32 + 1.0 + above;
                above += z.rows;
                ZoneLayout {
                    id: z.id,
                    after_row,
                    top,
                    rows: z.rows,
                    arrow: z.arrow,
                }
            })
            .collect()
    }

    /// How many times the zone layout was built (a `Vec` each): finding the row at a layout
    /// position does not build it.
    pub fn zone_layouts_built(&self) -> u64 {
        self.zone_layouts.get()
    }

    /// Zone rows above display row `row`.
    fn zone_rows_before(&self, row: u32) -> f32 {
        self.zones
            .iter()
            .filter(|z| self.display_point(z.anchor).row < row)
            .map(|z| z.rows)
            .sum()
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
        self.display_row_count() as f32 + self.zones.iter().map(|z| z.rows).sum::<f32>()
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
        // O(log rows × zones) and builds nothing, wherever the scroll is.
        let end_of = |row: u32| {
            let zone_rows: f32 = self
                .zones
                .iter()
                .filter(|z| self.display_point(z.anchor).row <= row)
                .map(|z| z.rows)
                .sum();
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
        for z in &mut self.zones {
            z.anchor = changes.map(z.anchor, Assoc::Before);
            z.arrow = z.arrow.map(|a| changes.map(a, Assoc::Before));
        }
    }
}
