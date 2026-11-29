//! Go to Bracket, Select to Bracket and Remove Brackets: VS Code 1.143.0's bracket matching
//! controller (`k8`; 1.141.0 `a5`): `jumpToBracket` WB 2308543, `selectToBracket` 2309214,
//! `removeBrackets` 2309915, over the model's `matchBracket`, `findEnclosingBrackets` and
//! `findNextBracket`.
//!
//! The lookups are the existing scanners (pre-audit T12-06): [`brackets::match_pair`] (the
//! touching bracket that starts last), [`brackets::enclosing_pair`] and the new
//! [`brackets::next_bracket`], each bounded by `MAX_PAIR_REACH` and `PAIR_CALL_BUDGET`, and
//! skipping strings, comments and too-long lines. One command stops looking once its lookups
//! have read [`BRACKET_CALL_BUDGET`] bytes (T12-09, R3): the remaining selections are treated
//! as having no bracket.
//!
//! Deviation (T12-08): VS Code reads its bracket-pair tree with no distance limit; a pair here
//! is found only within the scan window.
use crate::brackets::{self, BRACKET_CALL_BUDGET};
use crate::{Editor, EditorError, multi_edit};
use nv_command::Args;
use nv_text::{SelRange, Selections};
use std::ops::Range;

type R = Result<(), EditorError>;

/// One matched pair: the ranges of the opening and the closing bracket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BracketPair {
    pub open: Range<usize>,
    pub close: Range<usize>,
}

impl BracketPair {
    fn of((open, close): brackets::Pair) -> Self {
        BracketPair { open, close }
    }
}

/// `Range.containsPosition`: the ends count.
fn touches(r: &Range<usize>, p: usize) -> bool {
    r.start <= p && p <= r.end
}

impl Editor {
    /// The pair with a bracket touching `offset` (`matchBracket`): of the touching brackets,
    /// the one that starts last; `open` is always the opening bracket.
    pub fn match_bracket(&mut self, offset: usize) -> Option<BracketPair> {
        let rope = self.rope();
        let config = self.language.brackets;
        brackets::match_pair(
            &mut self.brackets,
            &rope,
            self.syntax.borrow_mut().as_mut(),
            config,
            offset,
        )
        .map(BracketPair::of)
    }

    /// The innermost pair around `offset` (`findEnclosingBrackets`).
    pub fn enclosing_brackets(&mut self, offset: usize) -> Option<BracketPair> {
        let rope = self.rope();
        let config = self.language.brackets;
        brackets::enclosing_pair(
            &mut self.brackets,
            &rope,
            self.syntax.borrow_mut().as_mut(),
            config,
            offset,
        )
        .map(BracketPair::of)
    }

    /// The first bracket ending after `offset` outside strings and comments
    /// (`findNextBracket`).
    pub fn next_bracket(&mut self, offset: usize) -> Option<Range<usize>> {
        let rope = self.rope();
        let config = self.language.brackets;
        brackets::next_bracket(
            &mut self.brackets,
            &rope,
            self.syntax.borrow_mut().as_mut(),
            config,
            offset,
        )
    }
}

/// The command's lookups, which stop once they have read [`BRACKET_CALL_BUDGET`] bytes.
struct Lookups {
    start: usize,
}

impl Lookups {
    fn new(ed: &Editor) -> Self {
        Lookups {
            start: ed.brackets.scanned,
        }
    }

    fn spent(&self, ed: &Editor) -> bool {
        ed.brackets.scanned - self.start > BRACKET_CALL_BUDGET
    }

    fn match_bracket(&self, ed: &mut Editor, p: usize) -> Option<BracketPair> {
        if self.spent(ed) {
            return None;
        }
        ed.match_bracket(p)
    }

    fn enclosing(&self, ed: &mut Editor, p: usize) -> Option<BracketPair> {
        if self.spent(ed) {
            return None;
        }
        ed.enclosing_brackets(p)
    }

    fn next(&self, ed: &mut Editor, p: usize) -> Option<Range<usize>> {
        if self.spent(ed) {
            return None;
        }
        ed.next_bracket(p)
    }
}

/// `jumpToBracket` (Shift+Cmd+\), per selection start `p`: with a pair touching `p`, to the
/// closer's start from the opener and to the opener's start from the closer; else to the
/// enclosing pair's closer start; else to the next bracket's start; else to `p`. Every
/// selection becomes a cursor.
pub(crate) fn jump_to_bracket(ed: &mut Editor, _: &Args) -> R {
    let look = Lookups::new(ed);
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut out = Vec::with_capacity(sels.len());
    for s in &sels {
        let p = s.start();
        let to = match look.match_bracket(ed, p) {
            Some(pair) => {
                if touches(&pair.open, p) && !touches(&pair.close, p) {
                    Some(pair.close.start)
                } else if touches(&pair.close, p) {
                    Some(pair.open.start)
                } else {
                    None
                }
            }
            None => match look.enclosing(ed, p) {
                Some(pair) => Some(pair.close.start),
                None => look.next(ed, p).map(|r| r.start),
            },
        };
        out.push(SelRange::cursor(to.unwrap_or(p)));
    }
    ed.selections = Selections::from_ranges(out, ed.selections.primary_index());
    Ok(())
}

/// `selectToBracket` (args `{"selectBrackets": bool}`, default true), per selection start `p`:
/// the pair touching `p`, else the enclosing pair, else the pair of the next bracket; selected
/// from the opener to the closer (with the brackets, or just inside them), reversed when the
/// closer touches `p`. A selection with no pair is dropped; with none at all nothing changes.
/// The primary is the first result in VS Code's selection order (the old primary first).
pub(crate) fn select_to_bracket(ed: &mut Editor, args: &Args) -> R {
    let with_brackets = args.get::<bool>("selectBrackets") != Some(false);
    let look = Lookups::new(ed);
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let primary = ed.selections.primary_index();
    let mut out: Vec<(usize, SelRange)> = Vec::new();
    for (i, s) in sels.iter().enumerate() {
        let p = s.start();
        let pair = look
            .match_bracket(ed, p)
            .or_else(|| look.enclosing(ed, p))
            .or_else(|| {
                let next = look.next(ed, p)?;
                look.match_bracket(ed, next.start)
            });
        let Some(pair) = pair else { continue };
        let (mut a, mut c) = if with_brackets {
            (pair.open.start, pair.close.end)
        } else {
            (pair.open.end, pair.close.start)
        };
        if touches(&pair.close, p) {
            std::mem::swap(&mut a, &mut c);
        }
        out.push((multi_edit::vs_index(i, primary), SelRange::new(a, c)));
    }
    let Some(first) = out.iter().min_by_key(|(major, _)| *major).map(|(_, r)| *r) else {
        return Ok(());
    };
    let ranges: Vec<SelRange> = out.into_iter().map(|(_, r)| r).collect();
    let primary = ranges.iter().position(|r| *r == first).unwrap_or(0);
    ed.selections = Selections::from_ranges(ranges, primary);
    Ok(())
}

/// `removeBrackets` (Cmd+Alt+Backspace), per selection head: the pair touching it, else the
/// enclosing pair; both brackets are deleted, and the cursors follow their markers.
///
/// Deviation (plan, pre-audit T12-05): VS Code runs one `executeEdits` per selection, looking
/// each pair up in the text the previous ones left with the selections from before; here every
/// pair is looked up in the original text, a pair found twice is removed once, and all go in
/// one undo step.
pub(crate) fn remove_brackets(ed: &mut Editor, _: &Args) -> R {
    let look = Lookups::new(ed);
    let heads: Vec<usize> = ed.selections.ranges().iter().map(|s| s.head).collect();
    let mut pairs: Vec<BracketPair> = Vec::new();
    for head in heads {
        if let Some(pair) = look
            .match_bracket(ed, head)
            .or_else(|| look.enclosing(ed, head))
            && !pairs.contains(&pair)
        {
            pairs.push(pair);
        }
    }
    let edits: Vec<(Range<usize>, String)> = pairs
        .into_iter()
        .flat_map(|p| [(p.open, String::new()), (p.close, String::new())])
        .collect();
    multi_edit::execute_edits_to_markers(ed, edits)
}
