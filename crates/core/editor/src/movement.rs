//! Cursor movement (`cursorLeft` … `cursorPageDown`) and their `…Select` twins.
//! Plain moves collapse a selection, `…Select` moves the head and keeps the anchor.
use crate::{Editor, EditorError, words};
use nv_command::Args;
use nv_display::DisplayPoint;
use nv_text::{Affinity, Bias, SelRange, Selections};
use unicode_segmentation::UnicodeSegmentation;

type R = Result<(), EditorError>;

/// Previous grapheme boundary; from a line start, the end of the previous line.
pub(crate) fn prev_grapheme(ed: &Editor, offset: usize) -> usize {
    let row = ed.row_of(offset);
    let start = ed.line_start(row);
    if offset == start {
        return if row == 0 {
            0
        } else {
            ed.line_range(row - 1).end
        };
    }
    let line = ed.line_text(row);
    let col = offset - start;
    start
        + line[..col]
            .grapheme_indices(true)
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
}

/// Next grapheme boundary; from a line end, the start of the next line.
pub(crate) fn next_grapheme(ed: &Editor, offset: usize) -> usize {
    let row = ed.row_of(offset);
    let range = ed.line_range(row);
    if offset >= range.end {
        return ed.next_line_start(row).max(offset);
    }
    let line = ed.line_text(row);
    let col = offset - range.start;
    range.start
        + line[col..]
            .graphemes(true)
            .next()
            .map(|g| col + g.len())
            .unwrap_or(line.len())
}

impl Editor {
    /// The grapheme cluster that starts at `offset` within its line: empty at a line end.
    /// Reads a bounded window, so a cursor on a huge line costs nothing.
    pub fn grapheme_at(&self, offset: usize) -> std::ops::Range<usize> {
        const WINDOW: usize = 64;
        let rope = self.rope();
        let end = rope.line_range(rope.byte_to_line(offset)).end;
        if offset >= end {
            return offset..offset;
        }
        let text = rope.slice(offset..(offset + WINDOW).min(end));
        let len = text.graphemes(true).next().map_or(0, str::len);
        offset..offset + len
    }
}

/// Replace every range with `f(range)` = (new head, goal). `select` keeps anchors. The
/// affinity of a moved head is `After`.
pub(crate) fn move_each(
    ed: &mut Editor,
    select: bool,
    f: impl Fn(&Editor, &SelRange) -> (usize, Option<f32>),
) {
    move_each_affine(ed, select, |ed, r| {
        let (head, goal) = f(ed, r);
        (head, goal, Affinity::After)
    });
}

/// [`move_each`] where the move also says which row a head on a wrap boundary belongs to.
fn move_each_affine(
    ed: &mut Editor,
    select: bool,
    f: impl Fn(&Editor, &SelRange) -> (usize, Option<f32>, Affinity),
) {
    let ranges: Vec<SelRange> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let (head, goal, affinity) = f(ed, r);
            let anchor = if select { r.anchor } else { head };
            SelRange {
                affinity,
                ..SelRange::new(anchor, head).with_goal_x(goal)
            }
        })
        .collect();
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
}

/// [`prev_grapheme`] for a cursor move: from a line start, the end of the previous *visible*
/// line (VS Code's `_moveLeft` works on view positions, so a fold is stepped over).
fn prev_visible_grapheme(ed: &Editor, offset: usize) -> usize {
    let row = ed.row_of(offset);
    if offset != ed.line_start(row) {
        return prev_grapheme(ed, offset);
    }
    let mut prev = row;
    while prev > 0 {
        prev -= 1;
        if !ed.display_map.is_hidden(prev as u32) {
            return ed.line_range(prev).end;
        }
    }
    0
}

/// [`next_grapheme`] for a cursor move: from a line end, the start of the next *visible* line
/// (`_moveRight`).
fn next_visible_grapheme(ed: &Editor, offset: usize) -> usize {
    let row = ed.row_of(offset);
    if offset < ed.line_range(row).end {
        return next_grapheme(ed, offset);
    }
    let mut next = row + 1;
    while next < ed.row_count() && ed.display_map.is_hidden(next as u32) {
        next += 1;
    }
    if next < ed.row_count() {
        ed.line_start(next)
    } else if row + 1 < ed.row_count() {
        // Every row after this one is folded away: the move has nowhere to go.
        offset
    } else {
        ed.rope().len_bytes().max(offset)
    }
}

fn horizontal(ed: &mut Editor, select: bool, left: bool) -> R {
    move_each(ed, select, |ed, r| {
        let head = match (select, r.is_empty(), left) {
            (false, false, true) => r.start(),
            (false, false, false) => r.end(),
            (_, _, true) => prev_visible_grapheme(ed, r.head),
            (_, _, false) => next_visible_grapheme(ed, r.head),
        };
        (head, None)
    });
    Ok(())
}

/// Moves `delta` display rows keeping the goal column (v1 stores a visual column in
/// `goal_x`; there is no pixel x headlessly). Plain moves start from the selection edge in the
/// direction of travel. Past the first row → document start; past the last → document end,
/// keeping the goal unless the move started at that document edge (VS Code `vertical`).
pub(crate) fn vertical(ed: &mut Editor, select: bool, delta: i64) -> R {
    let last_row = ed.display_map.row_count(&ed.rope()).saturating_sub(1) as i64;
    let len = ed.rope().len_bytes();
    move_each_affine(ed, select, |ed, r| {
        let (from, affinity) = match (select || r.is_empty(), delta < 0) {
            (true, _) => (r.head, r.affinity),
            (false, true) => (r.start(), Affinity::After),
            (false, false) => (r.end(), Affinity::After),
        };
        let p = ed.display_point_with(from, affinity);
        let goal = r.goal_x.unwrap_or(p.column as f32);
        let row = p.row as i64 + delta;
        if row < 0 {
            return (0, (from != 0).then_some(goal), Affinity::After);
        }
        if row > last_row {
            return (len, (from != len).then_some(goal), Affinity::After);
        }
        let (offset, affinity) = nearest_offset(ed, row as u32, goal);
        (offset, Some(goal), affinity)
    });
    Ok(())
}

/// The boundary on display `row` nearest to visual column `goal`, ties to the left (VS Code
/// `columnFromVisibleColumn`), and the affinity that keeps a landing on the row's end on that
/// row: a vertical move's result is a view position.
pub(crate) fn nearest_offset(ed: &Editor, row: u32, goal: f32) -> (usize, Affinity) {
    let target = DisplayPoint::new(row, goal.round() as u32);
    let left = ed.offset_at(target, Bias::Left);
    let right = ed.offset_at(target, Bias::Right);
    // The column of `o` as drawn on `row`: the row's end is also the next row's start.
    let column = |o: usize| {
        let p = ed.display_point_with(o, Affinity::After);
        let p = if p.row == row {
            p
        } else {
            ed.display_point_with(o, Affinity::Before)
        };
        p.column as f32
    };
    let offset = if right != left && column(right) - goal < goal - column(left) {
        right
    } else {
        left
    };
    let ends_row = offset == ed.display_map.row_range(&ed.rope(), row).end && ed.row_continues(row);
    (
        offset,
        if ends_row {
            Affinity::Before
        } else {
            Affinity::After
        },
    )
}

fn word(ed: &mut Editor, select: bool, left: bool) -> R {
    let multi_cursor = ed.selections.len() > 1;
    move_each(ed, select, |ed, r| {
        let seps = ed.options.word_separators.as_str();
        let mut row = ed.row_of(r.head);
        let mut col = r.head - ed.line_start(row);
        let line_len = ed.line_range(row).len();
        if left && col == 0 && row > 0 {
            row -= 1;
            col = ed.line_range(row).len();
        } else if !left && col == line_len && row + 1 < ed.row_count() {
            row += 1;
            col = 0;
        }
        let line = ed.line_text(row);
        let target = if left {
            words::word_start_left(&line, col, seps, multi_cursor)
        } else {
            words::word_end_right(&line, col, seps)
        };
        (ed.line_start(row) + target, None)
    });
    Ok(())
}

/// The first blank-skipping boundary of `range`: its first char that is not a space or tab,
/// if it has one.
fn first_non_blank(ed: &Editor, range: &std::ops::Range<usize>) -> Option<usize> {
    let mut at = range.start;
    for chunk in ed.rope().chunks_in(range.clone()) {
        for c in chunk.chars() {
            if c != ' ' && c != '\t' {
                return Some(at);
            }
            at += 1;
        }
    }
    None
}

/// UTF-16 units of the buffer between two offsets: the columns VS Code's `_moveToLineStart`
/// compares.
fn chars_between(ed: &Editor, from: usize, to: usize) -> usize {
    ed.rope()
        .chunks_in(from.min(to)..to)
        .flat_map(str::chars)
        .map(char::len_utf16)
        .sum()
}

/// VS Code `_moveToLineStart` and "smart home". With `i` the view column of the head, `n` its
/// model column and `c` the first non-blank column of its row: a head not on the first row of
/// its line (`i != n`) and not at the row's first non-blank (`i != c`) goes to the first
/// non-blank of the row, or to the row's start when it is there. Anything else works on the
/// buffer line: its first non-blank, or its start when the head is there.
fn home(ed: &mut Editor, select: bool) -> R {
    move_each(ed, select, |ed, r| {
        let p = ed.display_point_with(r.head, r.affinity);
        let range = ed.display_map.row_range(&ed.rope(), p.row);
        let indent = ed.display_map.row_indent(&ed.rope(), p.row) as usize;
        let line = ed.line_range(ed.row_of(r.head));
        let view_column = indent + chars_between(ed, range.start, r.head);
        let model_column = chars_between(ed, line.start, r.head);
        let row_first = first_non_blank(ed, &range);
        let row_first_column = row_first.map(|o| indent + chars_between(ed, range.start, o));
        if view_column != model_column && Some(view_column) != row_first_column {
            let first = row_first.unwrap_or(range.start);
            return (if r.head == first { range.start } else { first }, None);
        }
        let first = first_non_blank(ed, &line).unwrap_or(line.start);
        (if r.head == first { line.start } else { first }, None)
    });
    Ok(())
}

/// VS Code `_moveToLineEnd`: a head at its row's end, or on the last row of its line, goes to
/// the end of the buffer line; otherwise to the end of the row (the break), where it stays
/// drawn.
fn end(ed: &mut Editor, select: bool) -> R {
    move_each_affine(ed, select, |ed, r| {
        let p = ed.display_point_with(r.head, r.affinity);
        let row_end = ed.display_map.row_range(&ed.rope(), p.row).end;
        let line_end = ed.line_range(ed.row_of(r.head)).end;
        if r.head == row_end || row_end == line_end {
            (line_end, None, Affinity::After)
        } else {
            (row_end, None, Affinity::Before)
        }
    });
    Ok(())
}

fn doc_edge(ed: &mut Editor, select: bool, top: bool) -> R {
    let target = if top { 0 } else { ed.rope().len_bytes() };
    move_each(ed, select, |_, _| (target, None));
    Ok(())
}

/// Moves VS Code's `pageSize` rows: `max(1, visible rows - 2)`. The viewport does not page;
/// `Editor::run` reveals the cursor with a minimal scroll, as VS Code's `revealAllCursors`.
fn page(ed: &mut Editor, select: bool, down: bool) -> R {
    let rows = ed.viewport_rows().saturating_sub(2).max(1) as i64;
    vertical(ed, select, if down { rows } else { -rows })
}

pub fn cursor_left(ed: &mut Editor, _: &Args) -> R {
    horizontal(ed, false, true)
}
pub fn cursor_left_select(ed: &mut Editor, _: &Args) -> R {
    horizontal(ed, true, true)
}
pub fn cursor_right(ed: &mut Editor, _: &Args) -> R {
    horizontal(ed, false, false)
}
pub fn cursor_right_select(ed: &mut Editor, _: &Args) -> R {
    horizontal(ed, true, false)
}
pub fn cursor_up(ed: &mut Editor, _: &Args) -> R {
    vertical(ed, false, -1)
}
pub fn cursor_up_select(ed: &mut Editor, _: &Args) -> R {
    vertical(ed, true, -1)
}
pub fn cursor_down(ed: &mut Editor, _: &Args) -> R {
    vertical(ed, false, 1)
}
pub fn cursor_down_select(ed: &mut Editor, _: &Args) -> R {
    vertical(ed, true, 1)
}
pub fn cursor_word_left(ed: &mut Editor, _: &Args) -> R {
    word(ed, false, true)
}
pub fn cursor_word_left_select(ed: &mut Editor, _: &Args) -> R {
    word(ed, true, true)
}
/// `cursorWordRight` and `cursorWordEndRight` (alt+right on macOS) both stop at word ends.
pub fn cursor_word_right(ed: &mut Editor, _: &Args) -> R {
    word(ed, false, false)
}
pub fn cursor_word_right_select(ed: &mut Editor, _: &Args) -> R {
    word(ed, true, false)
}
pub fn cursor_home(ed: &mut Editor, _: &Args) -> R {
    home(ed, false)
}
pub fn cursor_home_select(ed: &mut Editor, _: &Args) -> R {
    home(ed, true)
}
pub fn cursor_end(ed: &mut Editor, _: &Args) -> R {
    end(ed, false)
}
pub fn cursor_end_select(ed: &mut Editor, _: &Args) -> R {
    end(ed, true)
}
pub fn cursor_top(ed: &mut Editor, _: &Args) -> R {
    doc_edge(ed, false, true)
}
pub fn cursor_top_select(ed: &mut Editor, _: &Args) -> R {
    doc_edge(ed, true, true)
}
pub fn cursor_bottom(ed: &mut Editor, _: &Args) -> R {
    doc_edge(ed, false, false)
}
pub fn cursor_bottom_select(ed: &mut Editor, _: &Args) -> R {
    doc_edge(ed, true, false)
}
pub fn cursor_page_up(ed: &mut Editor, _: &Args) -> R {
    page(ed, false, false)
}
pub fn cursor_page_up_select(ed: &mut Editor, _: &Args) -> R {
    page(ed, true, false)
}
pub fn cursor_page_down(ed: &mut Editor, _: &Args) -> R {
    page(ed, false, true)
}
pub fn cursor_page_down_select(ed: &mut Editor, _: &Args) -> R {
    page(ed, true, true)
}
