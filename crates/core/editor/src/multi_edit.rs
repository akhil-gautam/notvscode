//! How VS Code applies one command's edits for many selections, before `Editor::edit`:
//!
//! - `executeCommands` (WB `_getLoserCursorMap`): every selection contributes operations; when
//!   two selections' operations overlap, the one with the greater index loses all of its
//!   operations and its selection is dropped. If the primary (index 0) loses, nothing happens.
//!   Inserts at the same point and touching ranges do not conflict.
//! - `executeEdits` (`Overlapping ranges are not allowed!`): any overlap and nothing changes.
//!
//! Tracked ranges (`trackSelection`, cursor markers) follow the IntervalTree's
//! `nodeAcceptEdit` rule, which [`track`] ports.
use crate::editing::own_undo_step;
use crate::{Editor, EditorError};
use nv_text::{Bias, Rope, SelRange, Selections, UndoGroup};
use std::ops::Range;

/// One operation of one selection's command: `major` is the selection's index in VS Code's
/// order (the primary is 0), `minor` the operation's order within the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Op {
    pub major: usize,
    pub minor: usize,
    pub range: Range<usize>,
    pub text: String,
}

/// VS Code's selection index of the selection at document index `i`: the primary is 0 (it
/// comes first in `getSelections()`), the others follow in document order. (VS Code keeps
/// the secondaries in the order they were added, which the editor does not record.)
pub(crate) fn vs_index(i: usize, primary: usize) -> usize {
    match i.cmp(&primary) {
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Less => i + 1,
        std::cmp::Ordering::Greater => i,
    }
}

/// `executeCommands`: drop the losing selections' operations. Returns the kept operations
/// sorted for `Editor::edit` (by range, then in command order) and the VS Code indices of
/// the losers, or `None` when the primary's command loses ("Ignoring commands").
pub(crate) fn drop_losers(ops: Vec<Op>) -> Option<(Vec<Op>, Vec<usize>)> {
    // An empty range with empty text is not an operation (`addEditOperation` skips it).
    let mut ops: Vec<Op> = ops
        .into_iter()
        .filter(|o| !(o.range.is_empty() && o.text.is_empty()))
        .collect();
    // `-compareRangesUsingEnds`: by end, then by start, descending.
    let mut o: Vec<usize> = (0..ops.len()).collect();
    o.sort_by(|&a, &b| {
        let (ra, rb) = (&ops[a].range, &ops[b].range);
        (rb.end, rb.start).cmp(&(ra.end, ra.start))
    });
    let mut losers: Vec<usize> = Vec::new();
    let mut t = 1;
    while t < o.len() {
        let (i, n) = (&ops[o[t - 1]], &ops[o[t]]);
        if i.range.start < n.range.end {
            let r = i.major.max(n.major);
            losers.push(r);
            let mut a = 0;
            while a < o.len() {
                if ops[o[a]].major == r {
                    o.remove(a);
                    if a < t {
                        t -= 1;
                    }
                } else {
                    a += 1;
                }
            }
            t = t.saturating_sub(1);
        }
        t += 1;
    }
    if losers.contains(&0) {
        return None;
    }
    ops.retain(|op| !losers.contains(&op.major));
    ops.sort_by(|a, b| {
        (a.range.start, a.range.end, a.major, a.minor).cmp(&(
            b.range.start,
            b.range.end,
            b.major,
            b.minor,
        ))
    });
    Some((ops, losers))
}

/// `TrackedRangeStickiness`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stick {
    /// 0: a cursor's own markers (the selections an `executeEdits` without an end state
    /// leaves to the model).
    AlwaysGrows,
    /// 1: `trackSelection` of a non-empty selection.
    NeverGrows,
    /// 2: `trackSelection` of an empty selection at its line's end.
    GrowsOnlyBefore,
    /// 3: `trackSelection` of any other empty selection.
    GrowsOnlyAfter,
}

/// `trackSelection(sel)`'s stickiness: a non-empty selection never grows; an empty one at the
/// end of its line grows only when typing before it, elsewhere only after it.
pub(crate) fn selection_stick(empty: bool, at_line_end: bool) -> Stick {
    match (empty, at_line_end) {
        (false, _) => Stick::NeverGrows,
        (true, true) => Stick::GrowsOnlyBefore,
        (true, false) => Stick::GrowsOnlyAfter,
    }
}

/// `adjustMarkerBeforeColumn`: whether a marker at `marker` stays put for an edit at `check`.
fn stays(marker: usize, stick_prev: bool, check: usize, force_stay: bool) -> bool {
    match marker.cmp(&check) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => force_stay || stick_prev,
    }
}

/// The range `start..end` after `edits` (sorted by start, not overlapping; each is the
/// replaced range and the length of its new text), as VS Code's IntervalTree moves a
/// tracked range (`nodeAcceptEdit` with `forceMoveMarkers` false).
pub(crate) fn track(
    edits: &[(Range<usize>, usize)],
    start: usize,
    end: usize,
    stick: Stick,
) -> Range<usize> {
    let start_prev = matches!(stick, Stick::AlwaysGrows | Stick::GrowsOnlyBefore);
    let end_prev = matches!(stick, Stick::NeverGrows | Stick::GrowsOnlyBefore);
    let (mut s, mut e) = (start, end);
    // Later edits first, so the offsets of the earlier ones still hold.
    for (range, inserted) in edits.iter().rev() {
        let (es, ee, ins) = (range.start, range.end, *inserted);
        let deleting = ee - es;
        let common = deleting.min(ins);
        let (mut s_done, mut e_done) = (false, false);
        // At the edit's start: a replace keeps a marker there (`ForceStay`).
        let force = deleting > 0;
        if stays(s, start_prev, es, force) {
            s_done = true;
        }
        if stays(e, end_prev, es, force) {
            e_done = true;
        }
        if common > 0 {
            let force = deleting > ins;
            if !s_done && stays(s, start_prev, es + common, force) {
                s_done = true;
            }
            if !e_done && stays(e, end_prev, es + common, force) {
                e_done = true;
            }
        }
        if !s_done && stays(s, start_prev, ee, false) {
            s = es + ins;
            s_done = true;
        }
        if !e_done && stays(e, end_prev, ee, false) {
            e = es + ins;
            e_done = true;
        }
        if !s_done {
            s = (s + ins).saturating_sub(deleting);
        }
        if !e_done {
            e = (e + ins).saturating_sub(deleting);
        }
        if s > e {
            e = s;
        }
    }
    s..e
}

/// Where each of `ops` (sorted, as [`drop_losers`] returns them) starts in the new text.
pub(crate) fn new_starts(ops: &[Op]) -> Vec<usize> {
    let mut delta: isize = 0;
    ops.iter()
        .map(|o| {
            let at = (o.range.start as isize + delta) as usize;
            delta += o.text.len() as isize - o.range.len() as isize;
            at
        })
        .collect()
}

/// The edit list `Editor::edit` takes.
pub(crate) fn edits(ops: &[Op]) -> Vec<(Range<usize>, String)> {
    ops.iter()
        .map(|o| (o.range.clone(), o.text.clone()))
        .collect()
}

/// What a command's `computeCursorState` sees once [`execute_commands`] applied the kept
/// operations.
pub(crate) struct Applied<'a> {
    /// The text after the edit.
    pub new: &'a Rope,
    /// The kept operations, sorted as [`drop_losers`] returns them.
    pub kept: &'a [Op],
    /// Where each kept operation's text starts in `new`.
    pub starts: &'a [usize],
    /// The kept operations as the model's tracked ranges see them.
    pub tracker: Tracker<'a>,
}

impl Applied<'_> {
    /// Indices into `kept` of command `major`'s operations, in command order
    /// (`getInverseEditOperations`).
    pub fn of(&self, major: usize) -> Vec<usize> {
        let mut mine: Vec<usize> = (0..self.kept.len())
            .filter(|&k| self.kept[k].major == major)
            .collect();
        mine.sort_by_key(|&k| self.kept[k].minor);
        mine
    }

    /// The inverse range of kept operation `k`: its new text in `new`.
    pub fn inverse(&self, k: usize) -> Range<usize> {
        self.starts[k]..self.starts[k] + self.kept[k].text.len()
    }

    /// `trackSelection(sel)` read back with `getTrackedSelection`.
    pub fn track_selection(&self, sel: &SelRange) -> SelRange {
        self.tracker.track_selection(sel)
    }
}

/// Edits as the model's tracked ranges (the IntervalTree) see them: offsets and lengths in
/// UTF-16 code units, as VS Code counts them, so the common-length rules of [`track`] apply
/// to the same text. Selections go in and come out as byte offsets.
pub(crate) struct Tracker<'a> {
    old: &'a Rope,
    new: &'a Rope,
    spans: Vec<(Range<usize>, usize)>,
}

impl<'a> Tracker<'a> {
    /// `edits` are byte ranges into `old` (sorted, not overlapping) and their new texts;
    /// `new` is the text after them.
    pub fn new<'e>(
        old: &'a Rope,
        new: &'a Rope,
        edits: impl IntoIterator<Item = (Range<usize>, &'e str)>,
    ) -> Self {
        let spans = edits
            .into_iter()
            .map(|(r, text)| {
                let units: usize = text.chars().map(char::len_utf16).sum();
                (old.byte_to_utf16(r.start)..old.byte_to_utf16(r.end), units)
            })
            .collect();
        Self { old, new, spans }
    }

    /// `sel` through the edits with the given stickiness, direction kept.
    pub fn track(&self, sel: &SelRange, stick: Stick) -> SelRange {
        let (s, e) = (
            self.old.byte_to_utf16(sel.start()),
            self.old.byte_to_utf16(sel.end()),
        );
        let r = track(&self.spans, s, e, stick);
        let (s, e) = (
            self.new.utf16_to_byte(r.start),
            self.new.utf16_to_byte(r.end),
        );
        if sel.is_reversed() {
            SelRange::new(e, s)
        } else {
            SelRange::new(s, e)
        }
    }

    /// `trackSelection(sel)` read back with `getTrackedSelection`: the stickiness comes from
    /// `sel` in the old text.
    pub fn track_selection(&self, sel: &SelRange) -> SelRange {
        let at_end = sel.head == self.old.line_range(self.old.byte_to_line(sel.head)).end;
        self.track(sel, selection_stick(sel.is_empty(), at_end))
    }

    /// A cursor's own markers (`_selTrackedRange`, AlwaysGrows) after an edit that set no
    /// cursor state; `readSelectionFromMarkers` collapses a cursor that grew to the end.
    pub fn cursor_marker(&self, sel: &SelRange) -> SelRange {
        let r = self.track(sel, Stick::AlwaysGrows);
        if sel.is_empty() {
            SelRange::cursor(r.end())
        } else {
            r
        }
    }
}

/// `pushUndoStop(); executeEdits(edits); pushUndoStop()` with no end cursor state: nothing
/// when two edits overlap; otherwise one undo step, and the cursors follow their own markers
/// ([`Tracker::cursor_marker`]). Edits that leave their text as it is are skipped.
pub(crate) fn execute_edits_to_markers(
    ed: &mut Editor,
    edits: Vec<(Range<usize>, String)>,
) -> Result<(), EditorError> {
    let ranges: Vec<Range<usize>> = edits.iter().map(|(r, _)| r.clone()).collect();
    if overlapping(&ranges) {
        return Ok(());
    }
    let old = ed.rope();
    let mut edits: Vec<(Range<usize>, String)> = edits
        .into_iter()
        .filter(|(r, t)| old.slice(r.clone()) != t.as_str())
        .collect();
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    if edits.is_empty() {
        return Ok(());
    }
    let sels = ed.selections.clone();
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |new, _| {
            let tracker = Tracker::new(
                &old,
                new,
                edits.iter().map(|(r, t)| (r.clone(), t.as_str())),
            );
            let ranges = sels
                .ranges()
                .iter()
                .map(|s| tracker.cursor_marker(s))
                .collect();
            Selections::from_ranges(ranges, sels.primary_index())
        })
    })
}

/// `executeEdits`' check (`Overlapping ranges are not allowed!`, WB `applyEdits`): sorted by
/// start then end, a range starting before the previous one ends overlaps it. Touching ranges
/// and inserts at one point do not.
pub(crate) fn overlapping(ranges: &[Range<usize>]) -> bool {
    let mut sorted: Vec<&Range<usize>> = ranges.iter().collect();
    sorted.sort_by_key(|r| (r.start, r.end));
    sorted.windows(2).any(|w| w[1].start < w[0].end)
}

/// `pushUndoStop(); executeCommands(…); pushUndoStop()` (WB `gle._innerExecuteCommands`) for
/// commands built per selection. `commands[i]` is the major of selection `i`'s command
/// (document order), when it has one. The model validates every range; the losing commands'
/// operations and selections are dropped and nothing happens when major 0 loses; the rest is
/// one undo step. Selection `i` then becomes `cursor_state(applied, i, major)`, or, without a
/// command, its own range tracked through the edits.
///
/// Deviation: VS Code pairs command `k` with selection `k` of `getSelections()` (primary
/// first), even when a command list skips selections or is sorted (transposeLetters,
/// transpose, the comment actions); a selection with no operations then gets an old
/// selection's raw position. Here every selection gets its own command's result.
pub(crate) fn execute_commands(
    ed: &mut Editor,
    mut ops: Vec<Op>,
    commands: &[Option<usize>],
    cursor_state: impl Fn(&Applied, usize, usize) -> SelRange,
) -> Result<(), EditorError> {
    let old = ed.rope();
    let len = old.len_bytes();
    for op in &mut ops {
        let s = old.clip(op.range.start.min(len), Bias::Left);
        let e = old.clip(op.range.end.min(len), Bias::Right).max(s);
        op.range = s..e;
    }
    let Some((kept, losers)) = drop_losers(ops) else {
        return Ok(());
    };
    if kept.is_empty() {
        return Ok(());
    }
    let starts = new_starts(&kept);
    let edits = edits(&kept);
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let primary = ed.selections.primary_index();
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |new, _| {
            let applied = Applied {
                new,
                kept: &kept,
                starts: &starts,
                tracker: Tracker::new(
                    &old,
                    new,
                    kept.iter().map(|o| (o.range.clone(), o.text.as_str())),
                ),
            };
            let mut ranges = Vec::new();
            let mut new_primary = 0;
            for (i, sel) in sels.iter().enumerate() {
                let major = commands.get(i).copied().flatten();
                if major.is_some_and(|m| losers.contains(&m)) {
                    continue;
                }
                if i == primary {
                    new_primary = ranges.len();
                }
                ranges.push(match major {
                    Some(m) => cursor_state(&applied, i, m),
                    None => applied.track_selection(sel),
                });
            }
            Selections::from_ranges(ranges, new_primary)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(major: usize, range: Range<usize>, text: &str) -> Op {
        Op {
            major,
            minor: 0,
            range,
            text: text.to_string(),
        }
    }

    #[test]
    fn the_later_selection_loses_an_overlap_and_the_primary_never_does() {
        let (kept, losers) = drop_losers(vec![op(0, 0..3, "x"), op(1, 2..4, "y")]).unwrap();
        assert_eq!(losers, [1]);
        assert_eq!(kept, [op(0, 0..3, "x")]);
        // Touching ranges and inserts at one point do not conflict.
        let (kept, losers) = drop_losers(vec![
            op(0, 0..2, "a"),
            op(1, 2..4, "b"),
            op(2, 5..5, "c"),
            op(3, 5..5, "d"),
        ])
        .unwrap();
        assert!(losers.is_empty());
        assert_eq!(kept.len(), 4);
        // An insert inside another selection's replaced range conflicts.
        let (_, losers) = drop_losers(vec![op(1, 0..4, "a"), op(2, 2..2, "b")]).unwrap();
        assert_eq!(losers, [2]);
    }

    #[test]
    fn the_primary_losing_ignores_the_command() {
        // A command whose own operations overlap loses to itself; for the primary that
        // ignores every command.
        assert!(drop_losers(vec![op(0, 0..3, "x"), op(0, 1..2, "y")]).is_none());
        let (_, losers) = drop_losers(vec![op(1, 0..3, "x"), op(1, 1..2, "y")]).unwrap();
        assert_eq!(losers, [1]);
        assert_eq!(vs_index(2, 2), 0);
        assert_eq!(vs_index(0, 2), 1);
        assert_eq!(vs_index(3, 2), 3);
    }

    #[test]
    fn tracking_follows_the_interval_tree_rules() {
        // Insert at the start of a non-empty selection: NeverGrows moves the start after it.
        assert_eq!(track(&[(0..0, 3)], 0, 2, Stick::NeverGrows), 3..5);
        // Insert at its end: the end stays before the insert.
        assert_eq!(track(&[(2..2, 3)], 0, 2, Stick::NeverGrows), 0..2);
        // An empty marker inside a replaced range's common length keeps its offset.
        assert_eq!(track(&[(0..5, 5)], 3, 3, Stick::AlwaysGrows), 3..3);
        // Past the common length it moves to the end of the new text.
        assert_eq!(track(&[(0..5, 2)], 4, 4, Stick::AlwaysGrows), 2..2);
        // A deletion moves a marker inside it to its start.
        assert_eq!(track(&[(1..4, 0)], 2, 2, Stick::GrowsOnlyAfter), 1..1);
        // GrowsOnlyBefore stays before an insert at it, GrowsOnlyAfter moves after it.
        assert_eq!(track(&[(2..2, 3)], 2, 2, Stick::GrowsOnlyBefore), 2..2);
        assert_eq!(track(&[(2..2, 3)], 2, 2, Stick::GrowsOnlyAfter), 5..5);
    }
}
