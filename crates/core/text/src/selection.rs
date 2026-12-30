use crate::{Assoc, ChangeSet};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Affinity {
    Before,
    After,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelRange {
    pub anchor: usize,
    pub head: usize,
    /// Preferred x (pixels) for vertical movement across shorter lines / tabs / wraps.
    pub goal_x: Option<f32>,
    /// Which visual row a position on a wrap boundary belongs to.
    pub affinity: Affinity,
}

impl SelRange {
    pub fn cursor(offset: usize) -> Self {
        Self::new(offset, offset)
    }
    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal_x: None,
            affinity: Affinity::After,
        }
    }
    pub fn with_goal_x(mut self, goal_x: Option<f32>) -> Self {
        self.goal_x = goal_x;
        self
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    fn map(&self, cs: &ChangeSet) -> SelRange {
        let (start_assoc, end_assoc) = (Assoc::Before, Assoc::After);
        let (a, h) = if self.is_reversed() {
            (
                cs.map(self.anchor, end_assoc),
                cs.map(self.head, start_assoc),
            )
        } else if self.is_empty() {
            let p = cs.map(self.head, Assoc::After);
            (p, p)
        } else {
            (
                cs.map(self.anchor, start_assoc),
                cs.map(self.head, end_assoc),
            )
        };
        // An edit at the head is a new position on whichever row the text lands.
        let touched = cs
            .changed_ranges()
            .iter()
            .any(|r| r.start <= h && h <= r.end);
        SelRange {
            anchor: a,
            head: h,
            goal_x: None,
            affinity: if touched {
                Affinity::After
            } else {
                self.affinity
            },
        }
    }
}

#[derive(Clone)]
pub struct Selections {
    ranges: Vec<SelRange>,
    primary: usize,
    rev: u64,
}

fn next_rev() -> u64 {
    static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl std::fmt::Debug for Selections {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Selections")
            .field("ranges", &self.ranges)
            .field("primary", &self.primary)
            .finish()
    }
}

impl PartialEq for Selections {
    fn eq(&self, other: &Self) -> bool {
        self.ranges == other.ranges && self.primary == other.primary
    }
}

impl Selections {
    pub fn single(range: SelRange) -> Self {
        Self {
            ranges: vec![range],
            primary: 0,
            rev: next_rev(),
        }
    }

    pub fn from_ranges(ranges: Vec<SelRange>, primary: usize) -> Self {
        assert!(!ranges.is_empty(), "at least one selection is required");
        let mut s = Self {
            ranges,
            primary,
            rev: 0,
        };
        s.normalize();
        s
    }

    /// A value that changes whenever the selection ranges or primary index change
    /// (a cache key without hashing or reading the ranges).
    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn ranges(&self) -> &[SelRange] {
        &self.ranges
    }
    pub fn primary(&self) -> &SelRange {
        &self.ranges[self.primary]
    }
    pub fn primary_index(&self) -> usize {
        self.primary
    }
    /// Never zero: a `Selections` always holds at least one range.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn push(&mut self, range: SelRange) {
        self.ranges.push(range);
        self.primary = self.ranges.len() - 1;
        self.normalize();
    }

    pub fn retain_primary_only(&self) -> Selections {
        Selections::single(*self.primary())
    }

    pub fn map(&self, cs: &ChangeSet) -> Selections {
        let ranges = self.ranges.iter().map(|r| r.map(cs)).collect();
        Selections::from_ranges(ranges, self.primary)
    }

    fn normalize(&mut self) {
        let primary_before = self.primary.min(self.ranges.len() - 1);
        // tag each range with its original index so the primary can be tracked through sort+merge
        let mut tagged: Vec<(SelRange, usize)> = self.ranges.iter().copied().zip(0..).collect();
        tagged.sort_by_key(|(r, ix)| (r.start(), r.end(), *ix));
        let mut merged: Vec<(SelRange, Vec<usize>)> = Vec::new();
        for (r, ix) in tagged {
            if let Some((last, ids)) = merged.last_mut() {
                let strict_overlap = r.start() < last.end();
                let touching = r.start() <= last.end();
                let either_empty = r.is_empty() || last.is_empty();
                if strict_overlap || (touching && either_empty) {
                    let start = last.start().min(r.start());
                    let end = last.end().max(r.end());
                    // A cursor absorbed into a selection must not flip its direction, so
                    // direction, affinity and goal column come from the non-empty range.
                    let absorbed_cursor = last.is_empty() != r.is_empty();
                    let base = if last.is_empty() && !r.is_empty() {
                        r
                    } else {
                        *last
                    };
                    let reversed = base.is_reversed();
                    *last = SelRange {
                        anchor: if reversed { end } else { start },
                        head: if reversed { start } else { end },
                        goal_x: if absorbed_cursor { base.goal_x } else { None },
                        affinity: base.affinity,
                    };
                    ids.push(ix);
                    continue;
                }
            }
            merged.push((r, vec![ix]));
        }
        self.primary = merged
            .iter()
            .position(|(_, ids)| ids.contains(&primary_before))
            .unwrap_or(0);
        self.ranges = merged.into_iter().map(|(r, _)| r).collect();
        self.rev = next_rev();
    }
}
