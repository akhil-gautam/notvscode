//! Buffer rows that are not displayed (folded away).
use std::ops::Range;

/// Buffer rows that are not displayed: sorted, disjoint, never adjacent, never containing row 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HiddenRows(Vec<Range<u32>>);

impl HiddenRows {
    /// Sorts, merges overlapping and touching ranges, drops empty ones, and removes row 0
    /// (the first row is always shown, so the display is never empty).
    pub fn new(mut ranges: Vec<Range<u32>>) -> Self {
        for r in &mut ranges {
            r.start = r.start.max(1);
        }
        ranges.retain(|r| r.start < r.end);
        ranges.sort_by_key(|r| (r.start, r.end));
        let mut merged: Vec<Range<u32>> = Vec::with_capacity(ranges.len());
        for r in ranges {
            match merged.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => merged.push(r),
            }
        }
        Self(merged)
    }

    pub fn ranges(&self) -> &[Range<u32>] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, row: u32) -> bool {
        self.range_containing(row).is_some()
    }

    /// The range holding `row`.
    pub fn range_containing(&self, row: u32) -> Option<&Range<u32>> {
        let ix = self.0.partition_point(|r| r.end <= row);
        self.0.get(ix).filter(|r| r.start <= row)
    }

    /// Hidden rows with an index below `row`.
    pub fn hidden_before(&self, row: u32) -> u32 {
        self.0
            .iter()
            .take_while(|r| r.start < row)
            .map(|r| r.end.min(row) - r.start)
            .sum()
    }

    /// Cut every range to `0..total_rows`.
    pub fn clamp_to(&mut self, total_rows: u32) {
        let ranges = std::mem::take(&mut self.0);
        *self = Self::new(
            ranges
                .into_iter()
                .map(|r| r.start.min(total_rows)..r.end.min(total_rows))
                .collect(),
        );
    }

    /// Buffer rows `first..first + old_len` were replaced by `new_len` rows: ranges after them
    /// shift by the difference; ranges that overlap them are cut to what is left.
    pub fn shift(&mut self, first: u32, old_len: u32, new_len: u32) {
        let old_end = first.saturating_add(old_len);
        let moved = |row: u32| row.saturating_sub(old_len).saturating_add(new_len);
        let mut out = Vec::with_capacity(self.0.len() + 1);
        for r in std::mem::take(&mut self.0) {
            if r.end <= first {
                out.push(r);
                continue;
            }
            if r.start >= old_end {
                out.push(moved(r.start)..moved(r.end));
                continue;
            }
            if r.start < first {
                out.push(r.start..first);
            }
            if r.end > old_end {
                out.push(first.saturating_add(new_len)..moved(r.end));
            }
        }
        *self = Self::new(out);
    }
}
