//! The Emacs and macOS line keys (Ctrl+A, Ctrl+E, Ctrl+K, Ctrl+O, Ctrl+T, Cmd+L) and the
//! transposes, ported from VS Code 1.143.0 (1.141.0 offsets in brackets):
//!
//! - `cursorLineStart` / `cursorLineEnd` (+ `Select`): WB 699143 / 700947 (696366 / 698170),
//!   `modelState.move(select, line, 1 | maxColumn, 0)`, the model line of the head.
//! - `deleteAllRight`: `w7i`, base `rXt`, WB 3102095 (`V$i` / `x3t`, 3095247).
//! - `expandLineSelection`: WB 522902 (521869).
//! - `lineBreakInsert`: WB 711788 (709011), `_enter(…, keepPosition = true, …)` WB 668246.
//! - `editor.action.transposeLetters`: `N8i`, WB 2313696 (`eqi`, 2308674).
//! - `editor.action.transpose`: `k7i`, WB 3104931 (`z$i`, 3098083).
use crate::editing::{self, own_undo_step};
use crate::movement::{self, next_grapheme, prev_grapheme};
use crate::multi_edit::{self, Op};
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{SelRange, Selections, UndoGroup};
use std::ops::Range;

type R = Result<(), EditorError>;

pub fn cursor_line_start(ed: &mut Editor, _: &Args) -> R {
    line_edge(ed, false, true)
}
pub fn cursor_line_start_select(ed: &mut Editor, _: &Args) -> R {
    line_edge(ed, true, true)
}
pub fn cursor_line_end(ed: &mut Editor, _: &Args) -> R {
    line_edge(ed, false, false)
}
pub fn cursor_line_end_select(ed: &mut Editor, _: &Args) -> R {
    line_edge(ed, true, false)
}

/// Column 1 or the end of the head's model line: no smart Home, no wrapped rows (pre-audit
/// T8-01).
fn line_edge(ed: &mut Editor, select: bool, start: bool) -> R {
    movement::move_each(ed, select, |ed, r| {
        let line = ed.line_range(ed.row_of(r.head));
        (if start { line.start } else { line.end }, None)
    });
    Ok(())
}

/// Ctrl+K / Cmd+Delete. A selection is deleted as it is; a cursor deletes to its line's end,
/// or at the end of a line its line break (none at the end of the text). The ranges are
/// sorted and merged when they intersect or touch, each leaves a cursor at its start, and the
/// one that holds the old primary is the primary. One undo step.
///
/// Deviation (pre-audit T8-06): VS Code's `_getEndCursorState` places cursor *i* on its
/// range's start line minus a count of removed line breaks that it never increments, so later
/// cursors land on stale lines; here every cursor is at its range's start in the new text.
pub fn delete_all_right(ed: &mut Editor, _: &Args) -> R {
    let mut ranges: Vec<Range<usize>> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            if !r.is_empty() {
                return r.range();
            }
            let row = ed.row_of(r.head);
            let end = ed.line_range(row).end;
            if r.head >= end {
                r.head..ed.next_line_start(row)
            } else {
                r.head..end
            }
        })
        .collect();
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        match merged.last_mut() {
            // `Range.intersectRanges` is not null for touching ranges.
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    let p = ed.selections.primary().start();
    let primary = merged
        .iter()
        .rposition(|r| r.start <= p && p <= r.end)
        .unwrap_or(0);
    let mut removed = 0;
    let cursors: Vec<SelRange> = merged
        .iter()
        .map(|r| {
            let at = r.start - removed;
            removed += r.len();
            SelRange::cursor(at)
        })
        .collect();
    let edits: Vec<(Range<usize>, String)> = merged
        .into_iter()
        .filter(|r| !r.is_empty())
        .map(|r| (r, String::new()))
        .collect();
    own_undo_step(ed, |ed| {
        ed.edit_then_select(&edits, UndoGroup::Break, |_, _| {
            Selections::from_ranges(cursors, primary)
        })
    })
}

/// Cmd+L: the anchor goes to column 1 of the selection's first line, the head to column 1 of
/// the line after its last line, or to the end of the last line of the text. Always forward.
pub fn expand_line_selection(ed: &mut Editor, _: &Args) -> R {
    let last = ed.row_count() - 1;
    let ranges: Vec<SelRange> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let first = ed.row_of(r.start());
            let end = ed.row_of(r.end());
            let head = if end == last {
                ed.line_range(end).end
            } else {
                ed.line_start(end + 1)
            };
            SelRange::new(ed.line_start(first), head)
        })
        .collect();
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
    Ok(())
}

/// Ctrl+O: Enter's edit for every selection (the same builder, pre-audit T8-09) with each
/// cursor left at the start of its edit (`ReplaceCommandWithoutChangingPosition`). The bundle
/// pushes an undo stop before it.
pub fn line_break_insert(ed: &mut Editor, _: &Args) -> R {
    let (edits, offsets) = editing::newline_edits(ed);
    let at_start = vec![0; offsets.len()];
    let primary = ed.selections.primary_index();
    ed.edit_placing(&edits, &at_start, primary, UndoGroup::Break)
}

/// How a transpose command's cursor is computed.
#[derive(Clone, Copy)]
enum Place {
    /// `ReplaceCommand`: the end of the replacement.
    End,
    /// `ReplaceCommandThatPreservesSelection`: this old offset, tracked.
    Tracked(usize),
}

/// Ctrl+T, for each cursor (a selection is left alone): not on line 1 column 1, nor at the end
/// of a one-character line 1. `u` is the cursor at a line end, else one grapheme right; `p` is
/// one step left of `u` and `m` one step left of `p` (from a line start a step crosses the
/// line break as one unit). `[m, u)` becomes `text[p..u] + text[m..p]`, the cursor after it.
/// Steps are grapheme clusters (`leftPosition` / `rightPosition`, pre-audit T8-11).
pub fn transpose_letters(ed: &mut Editor, _: &Args) -> R {
    let rope = ed.rope();
    let mut cmds = Vec::new();
    for i in vs_order(ed) {
        let r = ed.selections.ranges()[i];
        if !r.is_empty() {
            continue;
        }
        let o = r.head;
        let row = ed.row_of(o);
        let line = ed.line_range(row);
        if row == 0 && (o == line.start || (o == line.end && prev_grapheme(ed, o) == line.start)) {
            continue;
        }
        let u = if o >= line.end {
            o
        } else {
            next_grapheme(ed, o)
        };
        let p = prev_grapheme(ed, u);
        let m = prev_grapheme(ed, p);
        let text = format!("{}{}", rope.slice(p..u), rope.slice(m..p));
        cmds.push((i, m..u, text, Place::End));
    }
    // `transposeLetters` pushes its undo stops only when it has an edit.
    if cmds.is_empty() {
        return Ok(());
    }
    run_commands(ed, cmds)
}

/// `editor.action.transpose`, for each cursor: inside a line, the graphemes before and after
/// it swap and the cursor ends after them (at a line start only the next one is "swapped");
/// at a line end (not the last line) the grapheme before it and the line break swap, so the
/// break comes first and the cursor ends after the grapheme. On an empty line that is the
/// break alone (pre-audit T8-13).
///
/// Deviation: VS Code reverses UTF-16 code units, which splits a surrogate pair and turns
/// `\r\n` into `\n\r`; this port swaps grapheme clusters and keeps a line break whole.
pub fn transpose(ed: &mut Editor, _: &Args) -> R {
    let rope = ed.rope();
    let mut cmds = Vec::new();
    for i in vs_order(ed) {
        let r = ed.selections.ranges()[i];
        if !r.is_empty() {
            continue;
        }
        let o = r.head;
        let row = ed.row_of(o);
        let line = ed.line_range(row);
        // `max(1, column - 1)` on the cursor's own line.
        let before = if o == line.start {
            o
        } else {
            prev_grapheme(ed, o)
        };
        if o >= line.end {
            if row + 1 >= ed.row_count() {
                continue;
            }
            let next = ed.line_start(row + 1);
            let text = format!("{}{}", rope.slice(line.end..next), rope.slice(before..o));
            cmds.push((i, before..next, text, Place::End));
        } else {
            let after = next_grapheme(ed, o);
            let text = format!("{}{}", rope.slice(o..after), rope.slice(before..o));
            cmds.push((i, before..after, text, Place::Tracked(after)));
        }
    }
    // `transpose` pushes its undo stops even when it has no edit.
    own_undo_step(ed, |ed| run_commands(ed, cmds))
}

/// The selection indices in VS Code's `getSelections()` order: the primary first.
fn vs_order(ed: &Editor) -> Vec<usize> {
    let primary = ed.selections.primary_index();
    let n = ed.selections.ranges().len();
    std::iter::once(primary)
        .chain((0..n).filter(|&i| i != primary))
        .collect()
}

/// `executeCommands` with one single-operation command per entry `(selection, range, text,
/// cursor)`, built in VS Code's selection order (the command index is the major).
fn run_commands(ed: &mut Editor, cmds: Vec<(usize, Range<usize>, String, Place)>) -> R {
    let mut majors = vec![None; ed.selections.ranges().len()];
    let mut places = vec![Place::End; majors.len()];
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut ops = Vec::new();
    for (major, (i, range, text, place)) in cmds.into_iter().enumerate() {
        majors[i] = Some(major);
        places[i] = place;
        ops.push(Op {
            major,
            minor: 0,
            range,
            text,
        });
    }
    multi_edit::execute_commands(ed, ops, &majors, |applied, i, major| {
        match (places[i], applied.of(major).as_slice()) {
            (Place::End, [k]) => SelRange::cursor(applied.inverse(*k).end),
            (Place::Tracked(at), _) => applied.track_selection(&SelRange::cursor(at)),
            // An operation that changed nothing was never applied: the cursor stays.
            (Place::End, _) => applied.track_selection(&sels[i]),
        }
    })
}
