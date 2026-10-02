//! Code folding regions: nested row ranges with a collapsed flag, merged from a provider's
//! ranges on every update and moved through edits. Ports VS Code's `FoldingRegions` (`uk`),
//! `FoldingModel` (`Njt`) and `HiddenRangeModel` (`Wjt`). Rows are 0-based buffer rows and
//! `end` is inclusive.
use nv_text::{Assoc, ChangeSet, Rope};
use std::ops::Range;

/// VS Code `MAX_FOLDING_REGIONS` (`zKo`).
pub const MAX_FOLD_REGIONS: usize = 65_535;
/// VS Code `MAX_LINE_NUMBER` (`sW`), a 1-based line number.
pub const MAX_FOLD_LINE: u32 = 16_777_215;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldKind {
    Comment,
    Imports,
    Region,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub start: u32,
    pub end: u32,
    pub kind: Option<FoldKind>,
}

/// Who made a region: the provider, the user (`editor.createFoldingRangeFromSelection`) or
/// a collapsed provider region the provider no longer reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldSource {
    Provider,
    Manual,
    Recovered,
}

#[derive(Clone, Debug)]
pub struct FoldRegion {
    pub start: u32,
    pub end: u32,
    pub collapsed: bool,
    pub source: FoldSource,
    pub kind: Option<FoldKind>,
    pub parent: Option<usize>,
    /// Byte offsets of the start of the start and end rows; they follow edits and the rows
    /// are derived from them again.
    start_anchor: usize,
    end_anchor: usize,
}

impl FoldRegion {
    pub fn contains_line(&self, row: u32) -> bool {
        self.start <= row && row <= self.end
    }

    pub fn hides_line(&self, row: u32) -> bool {
        self.start < row && row <= self.end
    }

    pub fn contained_by(&self, other: &FoldRegion) -> bool {
        other.start <= self.start && other.end >= self.end
    }
}

#[derive(Clone, Debug, Default)]
pub struct FoldingModel {
    /// Sorted by `start`, nested.
    regions: Vec<FoldRegion>,
}

/// A region before the nesting filter.
#[derive(Clone)]
struct Candidate {
    start: u32,
    end: u32,
    collapsed: bool,
    source: FoldSource,
    kind: Option<FoldKind>,
}

impl FoldingModel {
    pub fn regions(&self) -> &[FoldRegion] {
        &self.regions
    }

    /// The innermost region containing `row`.
    pub fn region_at_line(&self, row: u32) -> Option<usize> {
        // Regions are sorted by start, so the last one starting at or before `row` that
        // still contains it is the innermost.
        let upto = self.regions.partition_point(|r| r.start <= row);
        let mut i = upto.checked_sub(1)?;
        loop {
            let r = &self.regions[i];
            if r.end >= row {
                return Some(i);
            }
            i = r.parent?;
        }
    }

    /// Regions containing `row`, innermost first; `filter(region, level)` with level 1 =
    /// innermost.
    pub fn all_regions_at_line(
        &self,
        row: u32,
        filter: &dyn Fn(&FoldRegion, u32) -> bool,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        let mut level = 1;
        let mut at = self.region_at_line(row);
        while let Some(i) = at {
            let r = &self.regions[i];
            if filter(r, level) {
                out.push(i);
            }
            level += 1;
            at = r.parent;
        }
        out
    }

    /// Regions inside `parent` (the top level for `None`) in document order;
    /// `filter(region, level)` with level 1 = the direct children.
    pub fn regions_inside(
        &self,
        parent: Option<usize>,
        filter: &dyn Fn(&FoldRegion, u32) -> bool,
    ) -> Vec<usize> {
        let (first, limit) = match parent {
            Some(p) => match self.regions.get(p) {
                Some(r) => (p + 1, r.end),
                None => return Vec::new(),
            },
            None => (0, u32::MAX),
        };
        let mut out = Vec::new();
        // Ends of the open ancestors below `parent`: the level is their count plus one.
        let mut open: Vec<u32> = Vec::new();
        for i in first..self.regions.len() {
            let r = &self.regions[i];
            if parent.is_some() && r.start >= limit {
                break;
            }
            while open.last().is_some_and(|&end| end < r.start) {
                open.pop();
            }
            if filter(r, open.len() as u32 + 1) {
                out.push(i);
            }
            open.push(r.end);
        }
        out
    }

    /// Flip each region's collapsed state. Returns whether the hidden ranges changed.
    pub fn toggle(&mut self, regions: &[usize]) -> bool {
        let before = self.hidden_ranges();
        // `toggleCollapseState` flips a region once however often it is listed.
        let mut regions = regions.to_vec();
        regions.sort_unstable();
        regions.dedup();
        for i in regions {
            if let Some(r) = self.regions.get_mut(i) {
                r.collapsed = !r.collapsed;
            }
        }
        self.hidden_ranges() != before
    }

    /// Set each region's collapsed state. Returns whether the hidden ranges changed.
    pub fn set_collapsed(&mut self, regions: &[usize], collapsed: bool) -> bool {
        let before = self.hidden_ranges();
        for &i in regions {
            if let Some(r) = self.regions.get_mut(i) {
                r.collapsed = collapsed;
            }
        }
        self.hidden_ranges() != before
    }

    /// `Wjt.updateHiddenRanges`, as half-open buffer row ranges.
    pub fn hidden_ranges(&self) -> Vec<Range<u32>> {
        let mut out: Vec<Range<u32>> = Vec::new();
        for r in self.regions.iter().filter(|r| r.collapsed) {
            let range = r.start + 1..r.end + 1;
            if out
                .last()
                .is_some_and(|last| range.start >= last.start && range.end <= last.end)
            {
                continue;
            }
            out.push(range);
        }
        out
    }

    /// Whether `row` is inside a collapsed region (not its first row).
    pub fn is_hidden(&self, row: u32) -> bool {
        let mut at = self.region_at_line(row);
        while let Some(i) = at {
            let r = &self.regions[i];
            if r.collapsed && r.hides_line(row) {
                return true;
            }
            at = r.parent;
        }
        false
    }

    /// Install the provider's ranges (in the order the provider gave them: by start, then
    /// by end descending), merged per `sanitizeAndMerge` with the current regions.
    /// `selection_start_rows` are the rows the selections start on. Returns whether the
    /// hidden ranges changed.
    pub fn update(
        &mut self,
        rope: &Rope,
        provider: &[FoldRange],
        selection_start_rows: &[u32],
    ) -> bool {
        let before = self.hidden_ranges();
        let max_row = (rope.len_lines() as u32).saturating_sub(1);
        let starts_inside = |from: u32, to: u32| {
            selection_start_rows
                .iter()
                .any(|&row| from <= row && row <= to)
        };
        // `_currentFoldedOrManualRanges`: only collapsed and non-provider regions take part
        // in the merge, and a collapsed one a selection starts inside of is opened.
        let current: Vec<Candidate> = self
            .regions
            .iter()
            .filter(|r| r.collapsed || r.source != FoldSource::Provider)
            .map(|r| Candidate {
                collapsed: r.collapsed && !starts_inside(r.start + 1, r.end),
                ..Candidate::from_region(r)
            })
            .collect();
        let (mut pi, mut ci) = (0, 0);
        let mut merged = Vec::new();
        while pi < provider.len() || ci < current.len() {
            let p = provider.get(pi);
            let c = current.get(ci);
            let take_current = match (p, c) {
                (_, None) => false,
                (None, Some(_)) => true,
                (Some(p), Some(c)) => p.start >= c.start,
            };
            let pick = match (p, c) {
                (_, Some(c)) if take_current => {
                    if let Some(p) = p.filter(|p| p.start == c.start) {
                        pi += 1;
                        ci += 1;
                        if c.source == FoldSource::Manual {
                            Some(c.clone())
                        } else {
                            Some(Candidate {
                                start: p.start,
                                end: p.end,
                                collapsed: c.collapsed
                                    && (c.end == p.end || !starts_inside(p.start + 1, p.end + 1)),
                                source: FoldSource::Provider,
                                kind: p.kind,
                            })
                        }
                    } else {
                        ci += 1;
                        let mut cand = c.clone();
                        if c.collapsed && c.source == FoldSource::Provider {
                            cand.source = FoldSource::Recovered;
                        }
                        Some(cand)
                    }
                }
                (Some(p), _) => {
                    pi += 1;
                    // Dropped when a manual region starts inside it and ends after it.
                    let clash = current[ci..]
                        .iter()
                        .take_while(|c| c.start <= p.end)
                        .any(|c| c.source == FoldSource::Manual && c.end > p.end);
                    (!clash).then_some(Candidate {
                        start: p.start,
                        end: p.end,
                        collapsed: false,
                        source: FoldSource::Provider,
                        kind: p.kind,
                    })
                }
                _ => break,
            };
            if let Some(cand) = pick {
                merged.push(cand);
            }
        }
        self.install(rope, merged, max_row);
        self.hidden_ranges() != before
    }

    /// Move every region's anchors through `changes` (`Assoc::After` for both anchors),
    /// re-derive rows and parents, and drop regions whose text collapsed to fewer than two
    /// rows.
    pub fn map_through(&mut self, rope_after: &Rope, changes: &ChangeSet) -> bool {
        if self.regions.is_empty() {
            return false;
        }
        let before = self.hidden_ranges();
        let max_row = (rope_after.len_lines() as u32).saturating_sub(1);
        let mut moved = Vec::with_capacity(self.regions.len());
        for r in &self.regions {
            let start = changes.map(r.start_anchor, Assoc::After);
            let end = changes.map(r.end_anchor, Assoc::After);
            moved.push((
                rope_after.byte_to_line(start) as u32,
                rope_after.byte_to_line(end) as u32,
                r,
            ));
        }
        let merged = moved
            .into_iter()
            .map(|(start, end, r)| Candidate {
                start,
                end,
                collapsed: r.collapsed,
                source: r.source,
                kind: r.kind,
            })
            .collect();
        self.install(rope_after, merged, max_row);
        self.hidden_ranges() != before
    }

    /// Add a manual region over `start..=end`, replacing the region that starts on `start`.
    pub fn add_manual(&mut self, rope: &Rope, start: u32, end: u32, collapsed: bool) -> bool {
        let before = self.hidden_ranges();
        let max_row = (rope.len_lines() as u32).saturating_sub(1);
        let mut cands: Vec<Candidate> = self
            .regions
            .iter()
            .filter(|r| r.start != start)
            .map(Candidate::from_region)
            .collect();
        let at = cands.partition_point(|c| c.start < start);
        cands.insert(
            at,
            Candidate {
                start,
                end,
                collapsed,
                source: FoldSource::Manual,
                kind: None,
            },
        );
        self.install(rope, cands, max_row);
        self.hidden_ranges() != before
    }

    /// Drop manual regions that intersect any of the (half-open, non-empty) row ranges.
    pub fn remove_manual(&mut self, rows: &[Range<u32>]) -> bool {
        let before = self.hidden_ranges();
        let len = self.regions.len();
        self.regions.retain(|r| {
            r.source != FoldSource::Manual
                || !rows
                    .iter()
                    .any(|x| x.start < x.end && x.start <= r.end && r.start < x.end)
        });
        if self.regions.len() == len {
            return false;
        }
        self.link_parents();
        self.hidden_ranges() != before
    }

    /// The nesting filter (`sanitizeAndMerge`'s tail), then anchors and parents.
    fn install(&mut self, rope: &Rope, merged: Vec<Candidate>, max_row: u32) {
        let mut kept: Vec<Candidate> = Vec::new();
        let mut stack: Vec<u32> = Vec::new(); // ends of the open ancestors
        let mut last_start: Option<u32> = None;
        for c in merged {
            while stack.last().is_some_and(|&end| end < c.start) {
                stack.pop();
            }
            if c.end > c.start
                && last_start.is_none_or(|s| c.start > s)
                && c.end <= max_row
                && c.end < MAX_FOLD_LINE
                && stack.last().is_none_or(|&end| end >= c.end)
            {
                last_start = Some(c.start);
                stack.push(c.end);
                kept.push(c);
                if kept.len() == MAX_FOLD_REGIONS {
                    break;
                }
            }
        }
        self.regions = kept
            .into_iter()
            .map(|c| FoldRegion {
                start: c.start,
                end: c.end,
                collapsed: c.collapsed,
                source: c.source,
                kind: c.kind,
                parent: None,
                start_anchor: rope.line_to_byte(c.start as usize),
                end_anchor: rope.line_to_byte(c.end as usize),
            })
            .collect();
        self.link_parents();
    }

    fn link_parents(&mut self) {
        let mut stack: Vec<usize> = Vec::new();
        for i in 0..self.regions.len() {
            let start = self.regions[i].start;
            while stack.last().is_some_and(|&p| self.regions[p].end < start) {
                stack.pop();
            }
            self.regions[i].parent = stack.last().copied();
            stack.push(i);
        }
    }
}

impl Candidate {
    fn from_region(r: &FoldRegion) -> Self {
        Candidate {
            start: r.start,
            end: r.end,
            collapsed: r.collapsed,
            source: r.source,
            kind: r.kind,
        }
    }
}
