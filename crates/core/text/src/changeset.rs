use crate::{Rope, TextError};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Retain(usize),
    Delete(usize),
    Insert(String),
    /// This many bytes were added at the very end. Their text is only in the rope after the
    /// change: a file that is still loading grows by hundreds of megabytes at a time.
    Grow(usize),
}

impl Op {
    /// The bytes this adds to the text.
    pub fn inserted(&self) -> usize {
        match self {
            Op::Insert(s) => s.len(),
            Op::Grow(n) => *n,
            Op::Retain(_) | Op::Delete(_) => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assoc {
    Before,
    After,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeSet {
    ops: Vec<Op>,
    len_before: usize,
    len_after: usize,
}

impl ChangeSet {
    pub fn new(len_before: usize) -> Self {
        Self {
            ops: Vec::new(),
            len_before,
            len_after: 0,
        }
    }

    pub fn identity(len: usize) -> Self {
        let mut cs = Self::new(len);
        cs.retain(len);
        cs
    }

    /// A text of `len` bytes that grew by `by` bytes at its end.
    pub fn grown(len: usize, by: usize) -> Self {
        let mut cs = Self::identity(len);
        cs.grow(by);
        cs
    }

    fn grow(&mut self, by: usize) {
        if by > 0 {
            self.ops.push(Op::Grow(by));
            self.len_after += by;
        }
    }

    pub fn ops(&self) -> &[Op] {
        &self.ops
    }
    pub fn len_before(&self) -> usize {
        self.len_before
    }
    pub fn len_after(&self) -> usize {
        self.len_after
    }

    pub fn is_identity(&self) -> bool {
        self.ops.iter().all(|op| matches!(op, Op::Retain(_))) && self.len_before == self.len_after
    }

    pub fn retain(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        self.len_after += n;
        if let Some(Op::Retain(m)) = self.ops.last_mut() {
            *m += n
        } else {
            self.ops.push(Op::Retain(n))
        }
    }

    pub fn delete(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        if let Some(Op::Delete(m)) = self.ops.last_mut() {
            *m += n
        } else {
            self.ops.push(Op::Delete(n))
        }
    }

    pub fn insert(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.len_after += s.len();
        // Canonical form: inserted text precedes an adjacent trailing delete, so `[Delete, Insert]`
        // is never stored. This keeps `map` unambiguous for a replace.
        let n = self.ops.len();
        match self.ops.as_mut_slice() {
            [.., Op::Insert(t)] => t.push_str(s),
            [.., Op::Insert(t), Op::Delete(_)] => t.push_str(s),
            [.., Op::Delete(_)] => self.ops.insert(n - 1, Op::Insert(s.to_string())),
            _ => self.ops.push(Op::Insert(s.to_string())),
        }
    }

    /// Consumed length of the original text so far.
    fn consumed(&self) -> usize {
        self.ops
            .iter()
            .map(|op| match op {
                Op::Retain(n) | Op::Delete(n) => *n,
                Op::Insert(_) | Op::Grow(_) => 0,
            })
            .sum()
    }

    /// `edits` must be sorted by start and non-overlapping (touching allowed).
    pub fn from_edits(len_before: usize, edits: &[(Range<usize>, &str)]) -> Self {
        let mut cs = Self::new(len_before);
        let mut pos = 0;
        for (range, text) in edits {
            debug_assert!(
                range.start >= pos && range.end >= range.start && range.end <= len_before
            );
            cs.retain(range.start - pos);
            cs.delete(range.end - range.start);
            cs.insert(text);
            pos = range.end;
        }
        cs.retain(len_before - pos);
        debug_assert_eq!(cs.consumed(), len_before);
        cs
    }

    /// Applies the change set to `rope`.
    ///
    /// Offsets need only be char boundaries: an edit may legitimately create or destroy a
    /// `\r\n` pair, and its inverse must be able to undo that. The "never split CRLF" rule
    /// applies to user-supplied edit ranges and is enforced by `Buffer::edit_at`.
    ///
    /// Callers outside `Buffer` (syntax, display, tests) must validate offsets themselves:
    /// `apply` only rejects offsets that are not char boundaries.
    ///
    /// Not atomic: an `Err` returned mid-apply (only possible via a non-char-boundary offset)
    /// leaves the rope partially edited, so callers apply to a clone. A length mismatch is
    /// detected up front and leaves the rope untouched.
    pub fn apply(&self, rope: &mut Rope) -> Result<(), TextError> {
        if rope.len_bytes() != self.len_before {
            return Err(TextError::LengthMismatch {
                expected: self.len_before,
                actual: rope.len_bytes(),
            });
        }
        debug_assert_eq!(self.consumed(), self.len_before);
        let mut pos = 0;
        for op in &self.ops {
            match op {
                Op::Retain(n) => pos += n,
                Op::Delete(n) => rope.remove_unchecked_crlf(pos..pos + n)?,
                Op::Insert(s) => {
                    rope.insert_unchecked_crlf(pos, s)?;
                    pos += s.len();
                }
                // The text is not here: `Buffer::grow_to` takes the grown rope itself.
                Op::Grow(_) => {
                    return Err(TextError::LengthMismatch {
                        expected: self.len_after,
                        actual: rope.len_bytes(),
                    });
                }
            }
        }
        Ok(())
    }

    /// The change set that undoes `self`, given the text `self` was applied to.
    pub fn invert(&self, original: &Rope) -> ChangeSet {
        debug_assert_eq!(original.len_bytes(), self.len_before);
        let mut inv = ChangeSet::new(self.len_after);
        let mut pos = 0;
        for op in &self.ops {
            match op {
                Op::Retain(n) => {
                    inv.retain(*n);
                    pos += n;
                }
                Op::Delete(n) => {
                    // Exact bytes: `Rope::slice` would widen a range that splits `\r\n`.
                    let deleted = original
                        .slice_unchecked_crlf(pos..pos + n)
                        .unwrap_or_else(|| original.slice(pos..pos + n));
                    inv.insert(&deleted);
                    pos += n;
                }
                Op::Insert(s) => inv.delete(s.len()),
                Op::Grow(n) => inv.delete(*n),
            }
        }
        inv
    }

    /// `self` followed by `then` as one change set over the original text.
    ///
    /// Mapping an offset through a composed set is not equivalent to mapping it through the parts
    /// in sequence when an insert is adjacent to a delete: the composed set is a replace, and
    /// offsets at its boundary attach to the replacement. Undo history therefore stores explicit
    /// selections (`Transaction::selections_before/after`) instead of mapping through composed
    /// groups.
    ///
    /// Panics (`unreachable!`, or a slice out of range) are internal invariant violations:
    /// callers must pass a `then` built against exactly `self`'s output text.
    pub fn compose(&self, then: &ChangeSet) -> ChangeSet {
        debug_assert_eq!(self.len_after, then.len_before);
        let mut out = ChangeSet::new(self.len_before);
        let mut a = self.ops.iter().cloned();
        let mut b = then.ops.iter().cloned();
        let mut cur_a = a.next();
        let mut cur_b = b.next();
        loop {
            match (cur_a.take(), cur_b.take()) {
                (None, None) => break,
                // Deletions of original text are invisible to `then`.
                (Some(Op::Delete(n)), bo) => {
                    out.delete(n);
                    cur_a = a.next();
                    cur_b = bo;
                }
                // Insertions by `then` appear verbatim.
                (ao, Some(Op::Insert(s))) => {
                    out.insert(&s);
                    cur_a = ao;
                    cur_b = b.next();
                }
                (ao, Some(Op::Grow(n))) => {
                    out.grow(n);
                    cur_a = ao;
                    cur_b = b.next();
                }
                (Some(Op::Grow(_)), Some(_)) => {
                    unreachable!("compose: a text is not edited while it grows")
                }
                (Some(Op::Retain(na)), Some(Op::Retain(nb))) => {
                    let n = na.min(nb);
                    out.retain(n);
                    cur_a = if na > n {
                        Some(Op::Retain(na - n))
                    } else {
                        a.next()
                    };
                    cur_b = if nb > n {
                        Some(Op::Retain(nb - n))
                    } else {
                        b.next()
                    };
                }
                (Some(Op::Retain(na)), Some(Op::Delete(nb))) => {
                    let n = na.min(nb);
                    out.delete(n);
                    cur_a = if na > n {
                        Some(Op::Retain(na - n))
                    } else {
                        a.next()
                    };
                    cur_b = if nb > n {
                        Some(Op::Delete(nb - n))
                    } else {
                        b.next()
                    };
                }
                (Some(Op::Insert(s)), Some(Op::Retain(nb))) => {
                    let n = s.len().min(nb);
                    out.insert(&s[..n]);
                    cur_a = if s.len() > n {
                        Some(Op::Insert(s[n..].to_string()))
                    } else {
                        a.next()
                    };
                    cur_b = if nb > n {
                        Some(Op::Retain(nb - n))
                    } else {
                        b.next()
                    };
                }
                (Some(Op::Insert(s)), Some(Op::Delete(nb))) => {
                    let n = s.len().min(nb);
                    cur_a = if s.len() > n {
                        Some(Op::Insert(s[n..].to_string()))
                    } else {
                        a.next()
                    };
                    cur_b = if nb > n {
                        Some(Op::Delete(nb - n))
                    } else {
                        b.next()
                    };
                }
                (Some(op), None) | (None, Some(op)) => {
                    unreachable!(
                        "compose: dangling op {op:?}; len_after({}) != len_before({})",
                        self.len_after, then.len_before
                    )
                }
            }
        }
        out
    }

    /// Where an offset in the old text lands in the new text.
    pub fn map(&self, offset: usize, assoc: Assoc) -> usize {
        let mut old = 0;
        let mut new = 0;
        for op in &self.ops {
            match op {
                Op::Retain(n) => {
                    if offset < old + n {
                        return new + (offset - old);
                    }
                    old += n;
                    new += n;
                }
                Op::Delete(n) => {
                    if offset < old + n {
                        return new;
                    }
                    old += n;
                }
                Op::Insert(_) | Op::Grow(_) => {
                    if offset == old && assoc == Assoc::Before {
                        return new;
                    }
                    new += op.inserted();
                }
            }
        }
        new
    }

    /// Ranges in the new text touched by this change: inserted text spans, and empty
    /// ranges at the position of pure deletions.
    pub fn changed_ranges(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        let mut new = 0;
        for op in &self.ops {
            match op {
                Op::Retain(n) => new += n,
                Op::Delete(_) => {
                    if out.last().is_none_or(|r| r.end != new) {
                        out.push(new..new);
                    }
                }
                Op::Insert(_) | Op::Grow(_) => {
                    let end = new + op.inserted();
                    match out.last_mut() {
                        Some(r) if r.end == new => r.end = end,
                        _ => out.push(new..end),
                    }
                    new = end;
                }
            }
        }
        out
    }
}
