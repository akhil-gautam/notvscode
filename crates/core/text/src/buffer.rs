use crate::{
    Bias, ChangeSet, History, Marker, MarkerId, MarkerSet, Rope, SelRange, Selections, TextError,
    Transaction, UndoGroup,
};
use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

pub const UNDO_GROUP_INTERVAL: Duration = Duration::from_millis(300);

/// A change log this long means some reader is not reading (an editor kept alive but not
/// followed): the buffer logs a warning naming it, since every entry holds the text after it.
pub const LOG_WARN_LEN: usize = 4096;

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

    /// `text` with every `\r\n`, `\r` and `\n` turned into this ending (VS Code
    /// normalizes the text of an edit to the model's EOL).
    pub fn normalize(self, text: &str) -> std::borrow::Cow<'_, str> {
        let eol = self.as_str();
        // Already uniform: no copy.
        let uniform = match self {
            LineEnding::Lf => !text.contains('\r'),
            LineEnding::CrLf => {
                text.matches('\n').count() == text.matches("\r\n").count()
                    && text.matches('\r').count() == text.matches("\r\n").count()
            }
            LineEnding::Cr => !text.contains('\n'),
        };
        if uniform {
            return std::borrow::Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    out.push_str(eol);
                }
                '\n' => out.push_str(eol),
                c => out.push(c),
            }
        }
        std::borrow::Cow::Owned(out)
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

/// One applied change, for consumers that follow the buffer (syntax trees now, LSP later).
#[derive(Clone, Debug)]
pub struct Change {
    /// Buffer version after the change.
    pub version: u64,
    /// Shared by every reader of the log, so a large paste's text exists once.
    pub changes: Rc<ChangeSet>,
    /// The text after the change (an O(1) clone).
    pub text_after: Rope,
}

/// One consumer of a buffer's change log (an editor view, a language server sync). Each reader
/// sees every change logged after it was opened exactly once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReaderId(u32);

/// The reader every `Buffer::new` starts with, which `take_changes` reads.
pub(crate) const IMPLICIT_READER: ReaderId = ReaderId(0);

#[derive(Debug)]
pub struct Buffer {
    rope: Rope,
    version: u64,
    line_ending: LineEnding,
    history: History,
    markers: MarkerSet,
    /// Changes not yet read by every reader; `log[0]` has sequence number `log_base`.
    log: VecDeque<Change>,
    log_base: u64,
    /// The sequence number each reader will read next.
    readers: BTreeMap<u32, u64>,
    next_reader: u32,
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
            log: VecDeque::new(),
            log_base: 0,
            readers: BTreeMap::from([(IMPLICIT_READER.0, 0)]),
            next_reader: IMPLICIT_READER.0 + 1,
        }
    }

    /// This buffer counting its versions from `version`: a buffer that replaces another one
    /// (a reload) goes on from the old one's, so a version recorded before is never taken for
    /// one of the new text.
    pub fn starting_at_version(mut self, version: u64) -> Self {
        self.version = version;
        self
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
    /// See [`History::alternative_version`].
    pub fn alternative_version(&self) -> u64 {
        self.history.alternative_version()
    }
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }
    pub fn markers(&self) -> &MarkerSet {
        &self.markers
    }
    /// Raw access for remapping and removal. Prefer [`Buffer::insert_marker`], which checks
    /// endpoints; markers inserted here are clipped at the next edit but never validated.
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
        // Only an edit that reaches history may be amended afterwards.
        self.history.seal();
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
        self.validate_selections(selections_before)?;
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
        self.log_change(cs.clone());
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
        self.apply_edits_in(edits, selections, UndoGroup::Break)
    }

    /// Like [`Buffer::apply_edits`], in the undo step the edits before it are in (unless an
    /// undo stop came between).
    pub fn apply_edits_joined(
        &mut self,
        edits: &[TextEdit],
        selections: &Selections,
    ) -> Result<(u64, Selections), TextError> {
        self.apply_edits_in(edits, selections, UndoGroup::Join)
    }

    fn apply_edits_in(
        &mut self,
        edits: &[TextEdit],
        selections: &Selections,
        group: UndoGroup,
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
        self.edit(&refs, selections, group)
    }

    /// Make every line break of the text `ending` (VS Code `pushEOL`): one undo step, and
    /// `ending` is what typing, pasting and saving use from now on. A text with no line break
    /// only changes the ending.
    pub fn set_line_ending(
        &mut self,
        ending: LineEnding,
        selections: &Selections,
    ) -> Result<(u64, Selections), TextError> {
        let target = ending.as_str();
        let mut edits = Vec::new();
        for row in 0..self.rope.len_lines().saturating_sub(1) {
            let start = self.rope.line_range(row).end;
            let end = self.rope.line_to_byte(row + 1);
            if &*self.rope.slice(start..end) != target {
                edits.push(TextEdit {
                    range: start..end,
                    new_text: target.to_string(),
                });
            }
        }
        let result = if edits.is_empty() {
            Ok((self.version, selections.clone()))
        } else {
            self.apply_edits_in(&edits, selections, UndoGroup::Break)
        };
        if result.is_ok() {
            self.line_ending = ending;
        }
        result
    }

    pub fn break_undo_group(&mut self) {
        self.history.break_group();
    }

    /// Takes `grown`, this text with more at its end, without an undo step or a change of the
    /// clean/dirty version: for a file that is still loading into a read-only document. The
    /// version and change log advance as for any edit so sibling editors `catch_up`. Costs
    /// nothing per byte, however much was added.
    pub fn grow_to(&mut self, grown: Rope) -> Result<(), TextError> {
        let (len, after) = (self.rope.len_bytes(), grown.len_bytes());
        if after < len {
            return Err(TextError::LengthMismatch {
                expected: len,
                actual: after,
            });
        }
        if after == len {
            return Ok(());
        }
        let cs = ChangeSet::grown(len, after - len);
        self.rope = grown;
        self.markers.remap(&cs);
        self.markers.clip(&self.rope);
        self.version += 1;
        self.log_change(cs);
        Ok(())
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
        self.log_change(tx.changes.clone());
        // An undone or redone end-of-line change brings its line breaks back, and the ending
        // goes with them (a text without a break has nothing to say).
        if self.rope.len_lines() > 1 {
            self.line_ending = LineEnding::detect(&self.rope);
        }
        Ok(())
    }

    /// Every anchor and head must be a boundary of the current text (never inside a UTF-8
    /// char or a `\r\n` pair, never past the end).
    fn validate_selections(&self, selections: &Selections) -> Result<(), TextError> {
        for r in selections.ranges() {
            for offset in [r.anchor, r.head] {
                if !self.rope.is_boundary(offset) {
                    return Err(TextError::InvalidOffset(offset));
                }
            }
        }
        Ok(())
    }

    /// Adds a marker after checking its endpoints: `start <= end`, both boundaries of the
    /// current text. Markers added through [`Buffer::markers_mut`] are not checked.
    pub fn insert_marker(&mut self, marker: Marker) -> Result<MarkerId, TextError> {
        let r = &marker.range;
        if r.start > r.end || !self.rope.is_boundary(r.start) || !self.rope.is_boundary(r.end) {
            return Err(TextError::InvalidRange(r.clone()));
        }
        Ok(self.markers.insert(marker))
    }

    fn log_change(&mut self, changes: ChangeSet) {
        if self.readers.is_empty() {
            // Nobody would read it.
            self.log_base += 1;
            return;
        }
        self.log.push_back(Change {
            version: self.version,
            changes: Rc::new(changes),
            text_after: self.rope.clone(),
        });
        // Once per crossing, so a stuck reader is one line in the log, not one per edit.
        if self.log.len() == LOG_WARN_LEN {
            tracing::warn!(
                lagging = ?self.lagging_readers(LOG_WARN_LEN),
                "the change log is {LOG_WARN_LEN} entries long: a reader is not reading"
            );
        }
    }

    fn log_end(&self) -> u64 {
        self.log_base + self.log.len() as u64
    }

    /// Drop the entries every remaining reader has read.
    fn trim_log(&mut self) {
        let keep_from = self
            .readers
            .values()
            .copied()
            .min()
            .unwrap_or(self.log_end());
        while self.log_base < keep_from && self.log.pop_front().is_some() {
            self.log_base += 1;
        }
        if self.readers.is_empty() {
            self.log_base = self.log_end();
            self.log.clear();
        }
    }

    /// A new reader that sees only changes logged after this call.
    pub fn open_reader(&mut self) -> ReaderId {
        let id = self.next_reader;
        self.next_reader += 1;
        self.readers.insert(id, self.log_end());
        ReaderId(id)
    }

    /// Forget a reader; the log drops entries every remaining reader has read.
    pub fn close_reader(&mut self, id: ReaderId) {
        self.readers.remove(&id.0);
        self.trim_log();
    }

    /// Changes logged since this reader last read, oldest first. Empty for an unknown reader.
    pub fn read_changes(&mut self, id: ReaderId) -> Vec<Change> {
        let end = self.log_end();
        let Some(next) = self.readers.get_mut(&id.0) else {
            return Vec::new();
        };
        let from = (*next).saturating_sub(self.log_base) as usize;
        *next = end;
        let out = self.log.iter().skip(from).cloned().collect();
        self.trim_log();
        out
    }

    /// The readers `behind` or more entries behind the newest change (a reader that never reads
    /// is `log_len()` behind).
    pub fn lagging_readers(&self, behind: usize) -> Vec<ReaderId> {
        let end = self.log_end();
        self.readers
            .iter()
            .filter(|(_, next)| end.saturating_sub(**next) >= behind as u64)
            .map(|(id, _)| ReaderId(*id))
            .collect()
    }

    /// Entries still held (a test hook for "the log shrinks").
    pub fn log_len(&self) -> usize {
        self.log.len()
    }

    /// Changes applied since the last call, oldest first: [`Buffer::read_changes`] for the
    /// implicit reader every `Buffer::new` starts with. The editor drains this after every
    /// command; a buffer nobody drains keeps growing (a shared buffer closes this reader).
    pub fn take_changes(&mut self) -> Vec<Change> {
        self.read_changes(IMPLICIT_READER)
    }

    /// Replace the selections the last edit's undo step restores on redo, for commands whose
    /// final selections are not the mapped ones (move lines, copy lines). Call it right after a
    /// non-identity edit: it is a no-op when the last buffer operation was an identity or failed
    /// edit, an undo or a redo, and on an empty history.
    pub fn amend_selections_after(&mut self, selections: Selections) {
        self.history.amend_selections_after(selections);
    }
}
