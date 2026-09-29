//! Whole-line commands: insert line above/below, copy/move/delete lines, indent/outdent,
//! toggle line comment. They work on *line blocks*: the rows each selection touches, where a
//! multi-line selection ending at column 0 does not include that last row (VS Code rule), and
//! blocks that overlap or touch are merged.
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{Point, SelRange, Selections, UndoGroup};
use std::ops::{Range, RangeInclusive};

type R = Result<(), EditorError>;

/// Sorted, merged row blocks with the indices of the selections inside each.
pub(crate) fn line_blocks(ed: &Editor) -> Vec<(RangeInclusive<usize>, Vec<usize>)> {
    let mut blocks: Vec<(RangeInclusive<usize>, Vec<usize>)> = Vec::new();
    for (i, r) in ed.selections.ranges().iter().enumerate() {
        let s = ed.row_of(r.start());
        let mut e = ed.row_of(r.end());
        if e > s && r.end() == ed.line_start(e) {
            e -= 1;
        }
        match blocks.last_mut() {
            Some((b, ids)) if s <= *b.end() + 1 => {
                *b = *b.start()..=e.max(*b.end());
                ids.push(i);
            }
            _ => blocks.push((s..=e, vec![i])),
        }
    }
    blocks
}

/// Shift selection `ids` by `by` bytes.
fn shifted(r: &SelRange, by: isize) -> SelRange {
    let f = |o: usize| (o as isize + by) as usize;
    SelRange::new(f(r.anchor), f(r.head))
}

/// Apply one edit per block, moving each block's selections by the shift `plan` returns.
/// `plan(block) -> Option<(edit, shift for selections in this block)>`; `None` skips it.
fn edit_blocks(
    ed: &mut Editor,
    plan: impl Fn(&Editor, &RangeInclusive<usize>) -> Option<((Range<usize>, String), isize)>,
) -> R {
    let blocks = line_blocks(ed);
    let old = ed.selections.clone();
    let mut edits = Vec::new();
    let mut new_ranges: Vec<SelRange> = old.ranges().to_vec();
    let mut delta: isize = 0;
    for (rows, ids) in &blocks {
        let Some(((range, text), shift)) = plan(ed, rows) else {
            for &i in ids {
                new_ranges[i] = shifted(&old.ranges()[i], delta);
            }
            continue;
        };
        for &i in ids {
            new_ranges[i] = shifted(&old.ranges()[i], delta + shift);
        }
        delta += text.len() as isize - range.len() as isize;
        edits.push((range, text));
    }
    if edits.is_empty() {
        return Ok(());
    }
    let primary = old.primary_index();
    ed.edit_then_select(&edits, UndoGroup::Break, |_, _| {
        Selections::from_ranges(new_ranges, primary)
    })
}

/// (block start, content end of last row, start of the row after the block or doc end).
fn block_bounds(ed: &Editor, rows: &RangeInclusive<usize>) -> (usize, usize, usize) {
    (
        ed.line_start(*rows.start()),
        ed.line_range(*rows.end()).end,
        ed.next_line_start(*rows.end()),
    )
}

fn leading_ws(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

pub fn insert_line_after(ed: &mut Editor, _: &Args) -> R {
    let eol = ed.eol();
    let mut rows: Vec<usize> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| ed.row_of(r.head))
        .collect();
    rows.dedup();
    let edits: Vec<(Range<usize>, String)> = rows
        .iter()
        .map(|&row| {
            let end = ed.line_range(row).end;
            let indent = leading_ws(&ed.line_text(row)).to_string();
            (end..end, format!("{eol}{indent}"))
        })
        .collect();
    let lens: Vec<(usize, usize)> = edits.iter().map(|(r, t)| (r.start, t.len())).collect();
    ed.edit_then_select(&edits, UndoGroup::Break, |_, mapped| {
        let mut delta = 0;
        let ranges = lens
            .iter()
            .map(|(at, len)| {
                delta += len;
                SelRange::cursor(at + delta)
            })
            .collect();
        Selections::from_ranges(ranges, mapped.primary_index().min(lens.len() - 1))
    })
}

pub fn insert_line_before(ed: &mut Editor, _: &Args) -> R {
    let eol = ed.eol();
    let mut rows: Vec<usize> = ed
        .selections
        .ranges()
        .iter()
        .map(|r| ed.row_of(r.head))
        .collect();
    rows.dedup();
    let edits: Vec<(Range<usize>, String)> = rows
        .iter()
        .map(|&row| {
            let start = ed.line_start(row);
            let indent = leading_ws(&ed.line_text(row)).to_string();
            (start..start, format!("{indent}{eol}"))
        })
        .collect();
    let lens: Vec<(usize, usize, usize)> = edits
        .iter()
        .map(|(r, t)| (r.start, t.len(), t.len() - eol.len()))
        .collect();
    ed.edit_then_select(&edits, UndoGroup::Break, |_, mapped| {
        let mut delta = 0;
        let ranges = lens
            .iter()
            .map(|(at, len, indent)| {
                let cursor = at + delta + indent;
                delta += len;
                SelRange::cursor(cursor)
            })
            .collect();
        Selections::from_ranges(ranges, mapped.primary_index().min(lens.len() - 1))
    })
}

/// Duplicate each block below (selections move to the copy) or above (they stay on the top
/// copy, which is the new text).
fn copy_lines(ed: &mut Editor, down: bool) -> R {
    let eol = ed.eol();
    edit_blocks(ed, |ed, rows| {
        let (start, content_end, next) = block_bounds(ed, rows);
        let has_eol = next > content_end;
        let body = ed.rope().slice(start..content_end).into_owned();
        let sep = ed.rope().slice(content_end..next).into_owned();
        let (range, text) = match (down, has_eol) {
            (true, true) => (next..next, format!("{body}{sep}")),
            (true, false) => (content_end..content_end, format!("{eol}{body}")),
            (false, true) => (start..start, format!("{body}{sep}")),
            (false, false) => (start..start, format!("{body}{eol}")),
        };
        let shift = if down { text.len() as isize } else { 0 };
        Some(((range, text), shift))
    })
}

pub fn copy_lines_down(ed: &mut Editor, _: &Args) -> R {
    copy_lines(ed, true)
}
pub fn copy_lines_up(ed: &mut Editor, _: &Args) -> R {
    copy_lines(ed, false)
}

/// Swap each block with the line below/above it; blocks at the document edge stay put.
fn move_lines(ed: &mut Editor, down: bool) -> R {
    edit_blocks(ed, |ed, rows| {
        let (start, content_end, next) = block_bounds(ed, rows);
        let body = ed.rope().slice(start..content_end).into_owned();
        if down {
            let n = *rows.end() + 1;
            if n >= ed.row_count() {
                return None;
            }
            let sep = ed.rope().slice(content_end..next).into_owned();
            let below = ed.line_range(n);
            let below_text = ed.rope().slice(below.clone()).into_owned();
            let tail_end = ed.next_line_start(n);
            let tail = ed.rope().slice(below.end..tail_end).into_owned();
            let shift = (below_text.len() + sep.len()) as isize;
            Some((
                (start..tail_end, format!("{below_text}{sep}{body}{tail}")),
                shift,
            ))
        } else {
            let a = rows.start().checked_sub(1)?;
            let above = ed.line_range(a);
            let above_text = ed.rope().slice(above.clone()).into_owned();
            let sep = ed.rope().slice(above.end..start).into_owned();
            let shift = -((above_text.len() + sep.len()) as isize);
            Some((
                (above.start..content_end, format!("{body}{sep}{above_text}")),
                shift,
            ))
        }
    })
}

pub fn move_lines_down(ed: &mut Editor, _: &Args) -> R {
    move_lines(ed, true)
}
pub fn move_lines_up(ed: &mut Editor, _: &Args) -> R {
    move_lines(ed, false)
}

/// Shift+Cmd+K: delete each block including its line break; the cursor lands on the line that
/// takes the block's place, at the primary column clamped to that line.
pub fn delete_lines(ed: &mut Editor, _: &Args) -> R {
    let blocks = line_blocks(ed);
    let mut edits = Vec::new();
    let mut targets = Vec::new();
    let mut removed_rows = 0usize;
    for (rows, ids) in &blocks {
        let (start, content_end, next) = block_bounds(ed, rows);
        let head = ed.selections.ranges()[ids[0]].head;
        let col = head - ed.line_start(ed.row_of(head));
        let is_last = next == content_end;
        let (range, row_after) = if !is_last {
            (start..next, *rows.start())
        } else if *rows.start() > 0 {
            let prev_end = ed.line_range(*rows.start() - 1).end;
            (prev_end..content_end, *rows.start() - 1)
        } else {
            (0..content_end, 0)
        };
        targets.push((row_after - removed_rows, col));
        removed_rows += rows.end() - rows.start() + 1;
        edits.push((range, String::new()));
    }
    ed.edit_then_select(&edits, UndoGroup::Break, |rope, _| {
        let ranges = targets
            .iter()
            .map(|&(row, col)| SelRange::cursor(rope.point_to_offset(Point::new(row, col))))
            .collect();
        Selections::from_ranges(ranges, targets.len() - 1)
    })
}

/// Visual width of leading whitespace.
fn ws_width(ws: &str, tab: usize) -> usize {
    ws.chars()
        .fold(0, |w, c| if c == '\t' { w - w % tab + tab } else { w + 1 })
}

fn ws_for_width(width: usize, tab: usize, spaces: bool) -> String {
    if spaces {
        " ".repeat(width)
    } else {
        format!("{}{}", "\t".repeat(width / tab), " ".repeat(width % tab))
    }
}

/// Minimal edit turning leading whitespace `old` at `at` into `new`.
fn ws_edit(at: usize, old: &str, new: &str) -> (Range<usize>, String) {
    if let Some(rest) = new.strip_prefix(old) {
        (at + old.len()..at + old.len(), rest.to_string())
    } else if old.starts_with(new) {
        (at + new.len()..at + old.len(), String::new())
    } else {
        (at..at + old.len(), new.to_string())
    }
}

/// Indent (`dir = 1`) or outdent (`dir = -1`) every block row to the next/previous tab stop.
/// Empty rows inside multi-row blocks are skipped.
fn shift_lines(ed: &mut Editor, indent: bool) -> R {
    let tab = ed.options.tab_size as usize;
    let spaces = ed.options.insert_spaces;
    let mut edits = Vec::new();
    for (rows, _) in line_blocks(ed) {
        let multi = rows.start() != rows.end();
        for row in rows {
            let line = ed.line_text(row);
            if multi && line.is_empty() {
                continue;
            }
            let ws = leading_ws(&line);
            let w = ws_width(ws, tab);
            let target = if indent {
                w - w % tab + tab
            } else if w == 0 {
                continue;
            } else {
                (w - 1) / tab * tab
            };
            let new = ws_for_width(target, tab, spaces);
            edits.push(ws_edit(ed.line_start(row), ws, &new));
        }
    }
    ed.edit(&edits, UndoGroup::Break)
}

pub fn indent_lines(ed: &mut Editor, _: &Args) -> R {
    shift_lines(ed, true)
}
pub fn outdent_lines(ed: &mut Editor, _: &Args) -> R {
    shift_lines(ed, false)
}

/// Cmd+/: if every non-blank block row starts with the language's line comment, remove it
/// (and one following space); otherwise insert `token + " "` at the block's minimum indent.
/// Blank rows are left alone unless the block is all blank. No-op without a line comment.
pub fn comment_line(ed: &mut Editor, _: &Args) -> R {
    let Some(token) = ed.language().line_comment else {
        return Ok(());
    };
    let mut edits = Vec::new();
    for (rows, _) in line_blocks(ed) {
        let lines: Vec<(usize, String)> = rows.map(|r| (r, ed.line_text(r))).collect();
        let non_blank: Vec<&(usize, String)> =
            lines.iter().filter(|(_, l)| !l.trim().is_empty()).collect();
        let targets: Vec<&(usize, String)> = if non_blank.is_empty() {
            lines.iter().collect()
        } else {
            non_blank
        };
        let commented = targets
            .iter()
            .all(|(_, l)| l.trim_start_matches([' ', '\t']).starts_with(token));
        if commented && !targets.iter().all(|(_, l)| l.trim().is_empty()) {
            for (row, line) in &targets {
                let at = ed.line_start(*row) + leading_ws(line).len();
                let rest = &line[leading_ws(line).len() + token.len()..];
                let len = token.len() + usize::from(rest.starts_with(' '));
                edits.push((at..at + len, String::new()));
            }
        } else {
            let indent = targets
                .iter()
                .map(|(_, l)| leading_ws(l).len())
                .min()
                .unwrap_or(0);
            for (row, _) in &targets {
                let at = ed.line_start(*row) + indent;
                edits.push((at..at, format!("{token} ")));
            }
        }
    }
    ed.edit(&edits, UndoGroup::Break)
}
