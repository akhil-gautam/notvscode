//! Cursor movement (`cursorLeft` … `cursorPageDown`) and their `…Select` twins.
//! Plain moves collapse a selection, `…Select` moves the head and keeps the anchor.
use crate::{Editor, EditorError, words};
use nv_command::Args;
use nv_display::DisplayPoint;
use nv_text::{Bias, SelRange, Selections};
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

/// Replace every range with `f(range)` = (new head, goal). `select` keeps anchors.
fn move_each(
    ed: &mut Editor,
    select: bool,
    f: impl Fn(&Editor, &SelRange) -> (usize, Option<f32>),
) {
    let ranges: Vec<SelRange> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| {
            let (head, goal) = f(ed, r);
            let anchor = if select { r.anchor } else { head };
            SelRange::new(anchor, head).with_goal_x(goal)
        })
        .collect();
    ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
}

fn horizontal(ed: &mut Editor, select: bool, left: bool) -> R {
    move_each(ed, select, |ed, r| {
        let head = match (select, r.is_empty(), left) {
            (false, false, true) => r.start(),
            (false, false, false) => r.end(),
            (_, _, true) => prev_grapheme(ed, r.head),
            (_, _, false) => next_grapheme(ed, r.head),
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
    move_each(ed, select, |ed, r| {
        let from = match (select || r.is_empty(), delta < 0) {
            (true, _) => r.head,
            (false, true) => r.start(),
            (false, false) => r.end(),
        };
        let p = ed.display_point(from);
        let goal = r.goal_x.unwrap_or(p.column as f32);
        let row = p.row as i64 + delta;
        if row < 0 {
            return (0, (from != 0).then_some(goal));
        }
        if row > last_row {
            return (len, (from != len).then_some(goal));
        }
        (nearest_offset(ed, row as u32, goal), Some(goal))
    });
    Ok(())
}

/// The boundary on display `row` nearest to visual column `goal`, ties to the left (VS Code
/// `columnFromVisibleColumn`).
pub(crate) fn nearest_offset(ed: &Editor, row: u32, goal: f32) -> usize {
    let target = DisplayPoint::new(row, goal.round() as u32);
    let left = ed.offset_at(target, Bias::Left);
    let right = ed.offset_at(target, Bias::Right);
    let column = |o: usize| ed.display_point(o).column as f32;
    if right != left && column(right) - goal < goal - column(left) {
        right
    } else {
        left
    }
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

/// VS Code "smart home": first non-whitespace char, or column 0 when already there.
fn home(ed: &mut Editor, select: bool) -> R {
    move_each(ed, select, |ed, r| {
        let row = ed.row_of(r.head);
        let start = ed.line_start(row);
        let line = ed.line_text(row);
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let first = if indent == line.len() { 0 } else { indent };
        let col = r.head - start;
        (start + if col == first { 0 } else { first }, None)
    });
    Ok(())
}

fn end(ed: &mut Editor, select: bool) -> R {
    move_each(ed, select, |ed, r| {
        (ed.line_range(ed.row_of(r.head)).end, None)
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
