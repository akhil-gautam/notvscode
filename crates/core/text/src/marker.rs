use crate::{Assoc, Bias, ChangeSet, Rope};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MarkerId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub range: Range<usize>,
    pub start_bias: Assoc,
    pub end_bias: Assoc,
    pub kind: u32,
}

/// Positions that follow the text through edits (diagnostics, decorations, folds, LSP anchors).
/// O(n) remap per edit; swap for a sum-tree index if profiling demands it.
#[derive(Clone, Debug, Default)]
pub struct MarkerSet {
    markers: Vec<(MarkerId, Marker)>,
    next: u64,
}

impl MarkerSet {
    pub fn insert(&mut self, marker: Marker) -> MarkerId {
        let id = MarkerId(self.next);
        self.next += 1;
        self.markers.push((id, marker));
        id
    }

    pub fn get(&self, id: MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|(i, _)| *i == id).map(|(_, m)| m)
    }

    pub fn remove(&mut self, id: MarkerId) -> Option<Marker> {
        let ix = self.markers.iter().position(|(i, _)| *i == id)?;
        Some(self.markers.remove(ix).1)
    }

    pub fn remap(&mut self, cs: &ChangeSet) {
        for (_, m) in &mut self.markers {
            let start = cs.map(m.range.start, m.start_bias);
            let end = cs.map(m.range.end, m.end_bias).max(start);
            m.range = start..end;
        }
    }

    /// Moves every endpoint that splits a `\r\n` pair (or lies past the end) to the nearest
    /// boundary on its left, i.e. before the `\r`. Left for both ends keeps `start <= end`.
    pub(crate) fn clip(&mut self, rope: &Rope) {
        for (_, m) in &mut self.markers {
            let start = rope.clip(m.range.start, Bias::Left);
            let end = rope.clip(m.range.end, Bias::Left).max(start);
            m.range = start..end;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (MarkerId, &Marker)> {
        self.markers.iter().map(|(id, m)| (*id, m))
    }

    pub fn len(&self) -> usize {
        self.markers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }
}
