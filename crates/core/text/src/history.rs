use crate::{ChangeSet, Op, Rope, Selections};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Transaction {
    pub changes: ChangeSet,
    pub selections_before: Selections,
    pub selections_after: Selections,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoGroup {
    Auto,
    Break,
    /// Join the newest group whatever the edit kind or elapsed time (IME composition updates
    /// and their commit), unless a break was requested or this edit inserts a line break.
    Merge,
    /// Join the newest group whatever the edit kind or line breaks, unless a break was
    /// requested (a snippet inserted in the same step as the edits before it).
    Join,
    /// Caller-declared typing: groups like `Auto` but counts as an insert whatever its ops,
    /// so typing over a selection (delete + insert) joins the typing that follows.
    Typing,
    /// Caller-declared deletion: groups with the deletions around it, like `Auto`.
    Deleting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Insert,
    Delete,
    Mixed,
}

fn kind_of(cs: &ChangeSet) -> EditKind {
    let has_insert = cs.ops().iter().any(|o| matches!(o, Op::Insert(_)));
    let has_delete = cs.ops().iter().any(|o| matches!(o, Op::Delete(_)));
    match (has_insert, has_delete) {
        (true, false) => EditKind::Insert,
        (false, true) => EditKind::Delete,
        _ => EditKind::Mixed,
    }
}

fn inserts_newline(cs: &ChangeSet) -> bool {
    cs.ops()
        .iter()
        .any(|o| matches!(o, Op::Insert(s) if s.contains('\n') || s.contains('\r')))
}

#[derive(Clone, Debug)]
struct Group {
    /// Composed forward change over the text as it was before the group.
    changes: ChangeSet,
    /// Inverse of `changes`, kept so undo needs no access to old text.
    inverse: ChangeSet,
    selections_before: Selections,
    selections_after: Selections,
    kind: EditKind,
    last_edit: Instant,
    /// The text state this group leaves behind; changes whenever the group does.
    id: u64,
}

#[derive(Debug)]
pub struct History {
    undo: Vec<Group>,
    redo: Vec<Group>,
    interval: Duration,
    force_break: bool,
    /// The newest group holds the last edit and nothing (undo, redo) has happened since.
    amendable: bool,
    next_id: u64,
}

impl History {
    pub fn new(group_interval: Duration) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            interval: group_interval,
            force_break: false,
            amendable: false,
            next_id: 1,
        }
    }

    /// VS Code's `alternativeVersionId`: names the text state, so undoing back to a state
    /// yields its id again (0 for the state with nothing to undo). Any edit gives a new id.
    pub fn alternative_version(&self) -> u64 {
        self.undo.last().map_or(0, |g| g.id)
    }

    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn break_group(&mut self) {
        self.force_break = true;
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// `original` is the text *before* `tx.changes` was applied.
    pub fn push(&mut self, tx: Transaction, original: &Rope, now: Instant, group: UndoGroup) {
        self.redo.clear();
        self.amendable = true;
        let kind = match group {
            UndoGroup::Typing => EditKind::Insert,
            UndoGroup::Deleting => EditKind::Delete,
            _ => kind_of(&tx.changes),
        };
        let inverse = tx.changes.invert(original);
        // VS Code's Enter pushes an undo stop before the line break but not after it
        // (`shouldPushStackElementBefore: true, shouldPushStackElementAfter: false`), so an
        // edit inserting a line break starts a group and the typing after it may join.
        let line_break = inserts_newline(&tx.changes);
        let can_group = match group {
            UndoGroup::Break => false,
            UndoGroup::Merge => !self.force_break && !line_break && !self.undo.is_empty(),
            UndoGroup::Join => !self.force_break && !self.undo.is_empty(),
            UndoGroup::Auto | UndoGroup::Typing | UndoGroup::Deleting => {
                !self.force_break
                    && kind != EditKind::Mixed
                    && !line_break
                    && self.undo.last().is_some_and(|g| {
                        g.kind == kind && now.duration_since(g.last_edit) <= self.interval
                    })
            }
        };
        self.force_break = false;
        let id = self.fresh_id();
        if can_group {
            let g = self.undo.last_mut().unwrap();
            g.id = id;
            g.changes = g.changes.compose(&tx.changes);
            g.inverse = inverse.compose(&g.inverse);
            g.selections_after = tx.selections_after;
            g.last_edit = now;
            if g.kind != kind {
                g.kind = EditKind::Mixed;
            }
        } else {
            self.undo.push(Group {
                changes: tx.changes,
                inverse,
                selections_before: tx.selections_before,
                selections_after: tx.selections_after,
                kind,
                last_edit: now,
                id,
            });
        }
    }

    /// Overwrite `selections_after` of the group holding the last pushed edit. No-op when no
    /// edit was pushed, or after an undo, redo or [`History::seal`] since that push.
    pub fn amend_selections_after(&mut self, selections: Selections) {
        if !self.amendable {
            return;
        }
        if let Some(g) = self.undo.last_mut() {
            g.selections_after = selections;
        }
    }

    /// Stop [`History::amend_selections_after`] from reaching the last pushed edit (an edit
    /// attempt that pushed nothing came after it).
    pub(crate) fn seal(&mut self) {
        self.amendable = false;
    }

    /// Pops the newest group; returns the transaction that undoes it.
    pub fn undo(&mut self) -> Option<Transaction> {
        let g = self.undo.pop()?;
        let tx = Transaction {
            changes: g.inverse.clone(),
            selections_before: g.selections_after.clone(),
            selections_after: g.selections_before.clone(),
        };
        self.redo.push(g);
        self.force_break = true;
        self.amendable = false;
        Some(tx)
    }

    /// Reverts the stack move of the last successful [`History::undo`] after its transaction
    /// could not be applied, so the group stays undoable.
    pub(crate) fn cancel_undo(&mut self) {
        if let Some(g) = self.redo.pop() {
            self.undo.push(g);
        }
    }

    /// Reverts the stack move of the last successful [`History::redo`].
    pub(crate) fn cancel_redo(&mut self) {
        if let Some(g) = self.undo.pop() {
            self.redo.push(g);
        }
    }

    pub fn redo(&mut self) -> Option<Transaction> {
        let g = self.redo.pop()?;
        let tx = Transaction {
            changes: g.changes.clone(),
            selections_before: g.selections_before.clone(),
            selections_after: g.selections_after.clone(),
        };
        self.undo.push(g);
        self.force_break = true;
        self.amendable = false;
        Some(tx)
    }
}
