//! Word-part moves and deletes (Ctrl+Alt+Left/Right, Ctrl+Alt+Backspace on macOS), which stop
//! inside `camelCase`, `snake_case` and `kebab-case` words. Ported from VS Code 1.143.0
//! `WordPartOperations` (`ACe`, WB 520672; 1.141.0 `Vye`, 519258) and `WordOperations`
//! (`ey`): `_moveWordPartLeft` / `_moveWordPartRight` WB 513256 / 514322 (512223 / 513289);
//! the commands at WB 3703056–3704630.
//!
//! - `cursorWordPartLeft`: the nearest (greatest) of `moveWordLeft` type 0 (word start), type 2
//!   (word end, pre-audit T9-05) and `_moveWordPartLeft`.
//! - `cursorWordPartRight`: the nearest (least) of `moveWordRight` type 0 (next word start),
//!   type 2 (word end) and `_moveWordPartRight`.
//! - `deleteWordPartLeft`: of `deleteWordLeft` types 0 and 2 and `_deleteWordPartLeft`, the
//!   range ending furthest right, then starting furthest right (`compareRangesUsingEnds`,
//!   `[2]`): the auto-closed pair when there is one (T9-08), else the nearest start (T9-06).
//! - `deleteWordPartRight`: of `deleteWordRight` types 0 and 2 and `_deleteWordPartRight`, the
//!   one starting first, then ending first (`compareRangesUsingStarts`, `[0]`). Every range
//!   starts at the cursor and type 0 never ends before type 2, so it is the nearer of
//!   [`words::delete_word_right_target`] and [`part_right`] (T9-07).
//!
//! The deletes run one `ReplaceCommand(range, "")` per selection through `executeCommands`.
use crate::editing::autoclosed_pair_at;
use crate::multi_edit::{self, Op};
use crate::{Editor, EditorError, movement, words};
use nv_command::Args;
use nv_text::SelRange;
use std::ops::Range;

type R = Result<(), EditorError>;

/// `isLowerAsciiLetter || isAsciiDigit` (WB `i3` / `igt`): ASCII only.
fn lower_or_digit(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

/// `isUpperAsciiLetter` (WB `VM`).
fn upper(c: char) -> bool {
    c.is_ascii_uppercase()
}

/// The line's chars with their byte columns, and the char index of `col` (clamped to the line,
/// then down to a char boundary).
fn chars_at(line: &str, col: usize) -> (Vec<(usize, char)>, usize) {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let k = chars.partition_point(|&(b, _)| b <= col.min(line.len()));
    let k = if col >= line.len() {
        chars.len()
    } else {
        k.saturating_sub(1)
    };
    (chars, k)
}

/// The two-capitals rule: `a` and `c` upper and the char after `c` lower or a digit
/// (`XML|Http`).
fn upper_run_ends(chars: &[(usize, char)], b: usize) -> bool {
    upper(chars[b - 1].1)
        && upper(chars[b].1)
        && chars.get(b + 1).is_some_and(|&(_, c)| lower_or_digit(c))
}

/// `_moveWordPartLeft` within a line: walking left from the boundary before the char left of
/// `col` down to the line's second char, the first boundary between `a` and `c` where `a` is
/// `_` (or `-`) and `c` is not, `a` is lower or a digit and `c` upper, or the two-capitals rule
/// holds; else 0. A byte column.
pub fn part_left(line: &str, col: usize) -> usize {
    let (chars, k) = chars_at(line, col);
    for b in (1..k).rev() {
        let (a, c) = (chars[b - 1].1, chars[b].1);
        if (a == '_' && c != '_')
            || (a == '-' && c != '-')
            || (lower_or_digit(a) && upper(c))
            || upper_run_ends(&chars, b)
        {
            return chars[b].0;
        }
    }
    0
}

/// `_moveWordPartRight` within a line: walking right from the boundary after the char at
/// `col`, the first boundary where `c` is `_` (or `-`) and `a` is not, `a` is lower or a digit
/// and `c` upper, or the two-capitals rule holds; else the line's end. A byte column.
pub fn part_right(line: &str, col: usize) -> usize {
    let (chars, k) = chars_at(line, col);
    for b in k + 1..chars.len() {
        let (a, c) = (chars[b - 1].1, chars[b].1);
        if (a != '_' && c == '_')
            || (a != '-' && c == '-')
            || (lower_or_digit(a) && upper(c))
            || upper_run_ends(&chars, b)
        {
            return chars[b].0;
        }
    }
    line.len()
}

/// `moveWordRight` type 0 (WordStart) within the line: the start of the next word that starts
/// after `col` (the word the cursor is in or at the start of is skipped); else the line's end.
pub fn next_word_start(line: &str, col: usize, separators: &str) -> usize {
    words::tokens(line, separators)
        .iter()
        .find(|t| t.start > col)
        .map_or(line.len(), |t| t.start)
}

/// Where a word-part move from `o` lands. At a line start (end) every candidate is the
/// previous line's end (the next line's start), and `_moveWordPartLeft` (`Right`) is the one
/// that gets there first.
fn move_target(ed: &Editor, o: usize, left: bool) -> usize {
    let row = ed.row_of(o);
    let range = ed.line_range(row);
    if left && o <= range.start {
        return if row > 0 {
            ed.line_range(row - 1).end
        } else {
            o
        };
    }
    if !left && o >= range.end {
        return if row + 1 < ed.row_count() {
            ed.line_start(row + 1)
        } else {
            o
        };
    }
    let line = ed.line_text(row);
    let col = o - range.start;
    let seps = ed.options.word_separators.as_str();
    range.start
        + if left {
            words::word_start_left(&line, col, seps, true)
                .max(words::word_end_left(&line, col, seps))
                .max(part_left(&line, col))
        } else {
            next_word_start(&line, col, seps)
                .min(words::word_end_right(&line, col, seps))
                .min(part_right(&line, col))
        }
}

fn move_part(ed: &mut Editor, select: bool, left: bool) -> R {
    movement::move_each(ed, select, |ed, r| (move_target(ed, r.head, left), None));
    Ok(())
}

pub fn cursor_word_part_left(ed: &mut Editor, _: &Args) -> R {
    move_part(ed, false, true)
}
pub fn cursor_word_part_left_select(ed: &mut Editor, _: &Args) -> R {
    move_part(ed, true, true)
}
pub fn cursor_word_part_right(ed: &mut Editor, _: &Args) -> R {
    move_part(ed, false, false)
}
pub fn cursor_word_part_right_select(ed: &mut Editor, _: &Args) -> R {
    move_part(ed, true, false)
}

/// `ACe.deleteWordPartLeft` for a cursor at `o`.
fn delete_left_range(ed: &Editor, o: usize) -> Range<usize> {
    if let Some(pair) = autoclosed_pair_at(ed, o) {
        return pair;
    }
    let row = ed.row_of(o);
    let start = ed.line_start(row);
    if o == start {
        // Every candidate joins the lines; at the start of the text there is nothing.
        return if row > 0 {
            ed.line_range(row - 1).end..o
        } else {
            o..o
        };
    }
    let line = ed.line_text(row);
    let col = o - start;
    let seps = ed.options.word_separators.as_str();
    let to = words::delete_word_left_target(&line, col, seps)
        .max(words::delete_word_end_left_target(&line, col, seps))
        .max(part_left(&line, col));
    start + to..o
}

/// `ACe.deleteWordPartRight` for a cursor at `o`.
fn delete_right_range(ed: &Editor, o: usize) -> Range<usize> {
    let row = ed.row_of(o);
    let range = ed.line_range(row);
    if o >= range.end {
        // `_deleteWordPartRight` stops at the next line's start; at the end of the text
        // nothing is deleted.
        return o..ed.next_line_start(row).max(o);
    }
    let line = ed.line_text(row);
    let col = o - range.start;
    let seps = ed.options.word_separators.as_str();
    let to = words::delete_word_right_target(&line, col, seps).min(part_right(&line, col));
    o..range.start + to
}

/// One `ReplaceCommand(range, "")` per selection (a selection is its own range), through
/// `executeCommands`; each cursor ends at its deletion.
fn delete_each(ed: &mut Editor, f: impl Fn(&Editor, usize) -> Range<usize>) -> R {
    let primary = ed.selections.primary_index();
    let sels: Vec<SelRange> = ed.selections.ranges().to_vec();
    let mut ops = Vec::new();
    let mut majors = Vec::new();
    for (i, r) in sels.iter().enumerate() {
        let major = multi_edit::vs_index(i, primary);
        majors.push(Some(major));
        let range = if r.is_empty() {
            f(ed, r.head)
        } else {
            r.range()
        };
        ops.push(Op {
            major,
            minor: 0,
            range,
            text: String::new(),
        });
    }
    multi_edit::execute_commands(ed, ops, &majors, |applied, i, major| {
        match applied.of(major).first() {
            Some(&k) => SelRange::cursor(applied.inverse(k).end),
            // Nothing to delete: the cursor stays.
            None => applied.track_selection(&sels[i]),
        }
    })
}

pub fn delete_word_part_left(ed: &mut Editor, _: &Args) -> R {
    delete_each(ed, delete_left_range)
}
pub fn delete_word_part_right(ed: &mut Editor, _: &Args) -> R {
    delete_each(ed, delete_right_range)
}
