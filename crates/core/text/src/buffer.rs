use crate::{
    Bias, ChangeSet, History, MarkerSet, Rope, SelRange, Selections, TextError, Transaction,
    UndoGroup,
};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

pub const UNDO_GROUP_INTERVAL: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    /// First line break (`\r\n`, `\n` or lone `\r`) decides; a file with no line break is `Lf`.
    pub fn detect(rope: &Rope) -> LineEnding {
        let end = rope.line_range(0).end;
        let len = rope.len_bytes();
        if end >= len {
            return LineEnding::Lf;
        }
        let brk = rope.slice(end..(end + 2).min(len));
        if brk.starts_with("\r\n") {
            LineEnding::CrLf
        } else if brk.starts_with('\r') {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }
}

/// Moves every selection end that splits a `\r\n` pair to the boundary on its left, i.e.
/// before the `\r`, so a cursor never lands where the next edit would be rejected.
fn clip_selections(rope: &Rope, sel: &Selections) -> Selections {
    let ranges = sel
        .ranges()
        .iter()
        .map(|r| {
            let (anchor, head) = (
                rope.clip(r.anchor, Bias::Left),
                rope.clip(r.head, Bias::Left),
            );
            if (anchor, head) == (r.anchor, r.head) {
                *r
            } else {
                SelRange {
                    anchor,
                    head,
                    goal_x: None,
                    affinity: r.affinity,
                }
            }
        })
        .collect();
    Selections::from_ranges(ranges, sel.primary_index())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub new_text: String,
}

#[derive(Debug)]
pub struct Buffer {
    rope: Rope,
    version: u64,
    line_ending: LineEnding,
    history: History,
    markers: MarkerSet,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Self::from_rope(Rope::from_str(text))
    }

    pub fn from_rope(rope: Rope) -> Self {
        let line_ending = LineEnding::detect(&rope);
        Self {
            rope,
            version: 0,
            line_ending,
            history: History::new(UNDO_GROUP_INTERVAL),
            markers: MarkerSet::default(),
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }
    pub fn text(&self) -> String {
        self.rope.to_string()
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }
    pub fn markers(&self) -> &MarkerSet {
        &self.markers
    }
    pub fn markers_mut(&mut self) -> &mut MarkerSet {
        &mut self.markers
    }
    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn edit(
        &mut self,
        edits: &[(Range<usize>, &str)],
        selections_before: &Selections,
        group: UndoGroup,
    ) -> Result<(u64, Selections), TextError> {
        self.edit_at(Instant::now(), edits, selections_before, group)
    }

    pub fn edit_at(
        &mut self,
        now: Instant,
        edits: &[(Range<usize>, &str)],
        selections_before: &Selections,
        group: UndoGroup,
    ) -> Result<(u64, Selections), TextError> {
        let mut prev_end = 0;
        for (r, _) in edits {
            if r.start > r.end
                || r.start < prev_end
                || !self.rope.is_boundary(r.start)
                || !self.rope.is_boundary(r.end)
            {
                return Err(TextError::InvalidRange(r.clone()));
            }
            prev_end = r.end;
        }
        let cs = ChangeSet::from_edits(self.rope.len_bytes(), edits);
        if cs.is_identity() {
            return Ok((self.version, selections_before.clone()));
        }
        // Apply to a clone (O(1)) and commit only on success so a failure never leaves a
        // half-edited rope behind.
        let mut next = self.rope.clone();
        cs.apply(&mut next)?;
        let original = std::mem::replace(&mut self.rope, next);
        self.markers.remap(&cs);
        self.markers.clip(&self.rope);
        self.version += 1;
        let selections_after = clip_selections(&self.rope, &selections_before.map(&cs));
        self.history.push(
            Transaction {
                changes: cs,
                selections_before: selections_before.clone(),
                selections_after: selections_after.clone(),
            },
            &original,
            now,
            group,
        );
        Ok((self.version, selections_after))
    }

    /// Edits from outside the editing loop (LSP, agents). Sorted here; always its own undo step.
    pub fn apply_edits(
        &mut self,
        edits: &[TextEdit],
        selections: &Selections,
    ) -> Result<(u64, Selections), TextError> {
        let mut sorted: Vec<&TextEdit> = edits.iter().collect();
        sorted.sort_by_key(|e| (e.range.start, e.range.end));
        for w in sorted.windows(2) {
            if w[0].range.end > w[1].range.start {
                return Err(TextError::InvalidRange(w[1].range.clone()));
            }
        }
        let refs: Vec<(Range<usize>, &str)> = sorted
            .iter()
            .map(|e| (e.range.clone(), e.new_text.as_str()))
            .collect();
        self.edit(&refs, selections, UndoGroup::Break)
    }

    pub fn break_undo_group(&mut self) {
        self.history.break_group();
    }

    /// `None` when there is nothing to undo, or when the undo step cannot be applied (logged;
    /// buffer and history are left unchanged).
    pub fn undo(&mut self) -> Option<Selections> {
        let tx = self.history.undo()?;
        if let Err(err) = self.apply_history_tx(&tx) {
            tracing::error!(%err, "undo failed; history left unchanged");
            self.history.cancel_undo();
            return None;
        }
        Some(clip_selections(&self.rope, &tx.selections_after))
    }

    /// `None` when there is nothing to redo, or when the redo step cannot be applied (logged;
    /// buffer and history are left unchanged).
    pub fn redo(&mut self) -> Option<Selections> {
        let tx = self.history.redo()?;
        if let Err(err) = self.apply_history_tx(&tx) {
            tracing::error!(%err, "redo failed; history left unchanged");
            self.history.cancel_redo();
            return None;
        }
        Some(clip_selections(&self.rope, &tx.selections_after))
    }

    /// Applies to a clone and commits only on success.
    fn apply_history_tx(&mut self, tx: &Transaction) -> Result<(), TextError> {
        let mut next = self.rope.clone();
        tx.changes.apply(&mut next)?;
        self.rope = next;
        self.markers.remap(&tx.changes);
        self.markers.clip(&self.rope);
        self.version += 1;
        Ok(())
    }
}
