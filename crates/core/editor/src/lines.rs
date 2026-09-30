//! Whole-line commands: insert line above/below, copy/move/delete lines, indent/outdent,
//! toggle line comment. They work on *line blocks*: the rows each selection touches, where a
//! multi-line selection ending at column 0 does not include that last row (VS Code rule).
//! Blocks sharing a row are merged; delete and move also merge blocks that touch.
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_text::{Point, SelRange, Selections, UndoGroup};
use std::ops::{Range, RangeInclusive};

type R = Result<(), EditorError>;

/// The rows selection `r` covers: a multi-line selection ending at column 0 stops a row early.
fn selection_rows(ed: &Editor, r: &SelRange) -> RangeInclusive<usize> {
    let s = ed.row_of(r.start());
    let mut e = ed.row_of(r.end());
    if e > s && r.end() == ed.line_start(e) {
        e -= 1;
    }
    s..=e
}

/// Sorted row blocks with the indices of the selections inside each. Blocks sharing a row are
/// merged, and with `touching` so are adjacent ones (VS Code's delete-lines rule; copy lines
/// and line comments keep adjacent rows apart, one command per selection).
pub(crate) fn line_blocks(ed: &Editor, touching: bool) -> Vec<(RangeInclusive<usize>, Vec<usize>)> {
    let mut blocks: Vec<(RangeInclusive<usize>, Vec<usize>)> = Vec::new();
    for (i, r) in ed.selections.ranges().iter().enumerate() {
        let (s, e) = selection_rows(ed, r).into_inner();
        match blocks.last_mut() {
            Some((b, ids)) if s <= *b.end() + usize::from(touching) => {
                *b = *b.start()..=e.max(*b.end());
                ids.push(i);
            }
            _ => blocks.push((s..=e, vec![i])),
        }
    }
    blocks
}

/// `r` moved by `by` bytes.
fn shifted(r: &SelRange, by: isize) -> SelRange {
    let f = |o: usize| (o as isize + by) as usize;
    SelRange::new(f(r.anchor), f(r.head))
}

/// Apply one edit per block, moving each block's selections by the shift `plan` returns.
/// `plan(block) -> Option<(edit, shift for selections in this block)>`; `None` skips it.
/// Offsets that land past the new text are clipped by `edit_then_select`.
fn edit_blocks(
    ed: &mut Editor,
    touching: bool,
    plan: impl Fn(&Editor, &RangeInclusive<usize>) -> Option<((Range<usize>, String), isize)>,
) -> R {
    let blocks = line_blocks(ed, touching);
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

/// The rows of the cursor heads, deduplicated, and the index of the primary's row among them.
fn cursor_rows(ed: &Editor) -> (Vec<usize>, usize) {
    let mut rows: Vec<usize> = Vec::new();
    let mut primary = 0;
    for (i, r) in ed.selections.ranges().iter().enumerate() {
        let row = ed.row_of(r.head);
        if rows.last() != Some(&row) {
            rows.push(row);
        }
        if i == ed.selections.primary_index() {
            primary = rows.len() - 1;
        }
    }
    (rows, primary)
}

/// One edit per cursor row; the cursor lands `cursor_at(text)` bytes into its edit's text.
fn insert_lines(
    ed: &mut Editor,
    edit_for: impl Fn(&Editor, usize) -> (usize, String),
    cursor_at: impl Fn(&str) -> usize,
) -> R {
    let (rows, primary) = cursor_rows(ed);
    let edits: Vec<(Range<usize>, String)> = rows
        .iter()
        .map(|&row| {
            let (at, text) = edit_for(ed, row);
            (at..at, text)
        })
        .collect();
    let offsets: Vec<usize> = edits.iter().map(|(_, t)| cursor_at(t)).collect();
    edit_placing(ed, &edits, &offsets, primary, UndoGroup::Break)
}

pub fn insert_line_after(ed: &mut Editor, _: &Args) -> R {
    let eol = ed.eol();
    insert_lines(
        ed,
        |ed, row| {
            let indent = leading_ws(&ed.line_text(row)).to_string();
            (ed.line_range(row).end, format!("{eol}{indent}"))
        },
        str::len,
    )
}

pub fn insert_line_before(ed: &mut Editor, _: &Args) -> R {
    let eol = ed.eol();
    insert_lines(
        ed,
        |ed, row| {
            let indent = leading_ws(&ed.line_text(row)).to_string();
            (ed.line_start(row), format!("{indent}{eol}"))
        },
        |t| t.len() - eol.len(),
    )
}

/// Apply sorted, non-overlapping `edits`; cursor `i` lands `offsets[i]` bytes into the new
/// text of edit `i`, and cursor `primary` is the primary.
pub(crate) fn edit_placing(
    ed: &mut Editor,
    edits: &[(Range<usize>, String)],
    offsets: &[usize],
    primary: usize,
    group: UndoGroup,
) -> R {
    let spans: Vec<(usize, usize, usize, usize)> = edits
        .iter()
        .zip(offsets)
        .map(|((r, t), &o)| (r.start, r.len(), t.len(), o))
        .collect();
    ed.edit_then_select(edits, group, |_, _| {
        let mut delta: isize = 0;
        let ranges = spans
            .iter()
            .map(|&(start, removed, added, offset)| {
                let at = (start as isize + delta) as usize + offset;
                delta += added as isize - removed as isize;
                SelRange::cursor(at)
            })
            .collect();
        Selections::from_ranges(ranges, primary)
    })
}

/// Duplicate each block below (selections move to the copy) or above (they stay on the top
/// copy, which is the new text).
fn copy_lines(ed: &mut Editor, down: bool) -> R {
    let eol = ed.eol();
    edit_blocks(ed, false, |ed, rows| {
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
    edit_blocks(ed, true, |ed, rows| {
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
/// takes the block's place, at the first selection's column (UTF-16 units, as VS Code's
/// `positionColumn`) clamped to that line. The first block's cursor is the primary.
pub fn delete_lines(ed: &mut Editor, _: &Args) -> R {
    let blocks = line_blocks(ed, true);
    let mut edits = Vec::new();
    let mut targets = Vec::new();
    let mut removed_rows = 0usize;
    for (rows, ids) in &blocks {
        let (start, content_end, next) = block_bounds(ed, rows);
        let head = ed.selections.ranges()[ids[0]].head;
        let line_start = ed.line_start(ed.row_of(head));
        let col = utf16_len(&ed.rope().slice(line_start..head));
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
            .map(|&(row, col)| {
                let line = rope.line_text(row);
                let byte_col = utf16_to_byte_col(&line, col);
                SelRange::cursor(rope.point_to_offset(Point::new(row, byte_col)))
            })
            .collect();
        Selections::from_ranges(ranges, 0)
    })
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Byte column of UTF-16 column `col` in `line`, clamped to its end, never inside a char.
fn utf16_to_byte_col(line: &str, col: usize) -> usize {
    let mut units = 0;
    for (i, c) in line.char_indices() {
        if units + c.len_utf16() > col {
            return i;
        }
        units += c.len_utf16();
    }
    line.len()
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

/// Indent or outdent (`indent: false`) every row the selections cover to the next/previous
/// tab stop, each row once. Like VS Code's ShiftCommand, indenting skips an empty row only
/// when the selection covering it spans several rows.
fn shift_lines(ed: &mut Editor, indent: bool) -> R {
    let tab = ed.options.tab_size as usize;
    let spaces = ed.options.insert_spaces;
    let mut rows: Vec<usize> = Vec::new();
    for r in ed.selections.ranges() {
        let span = selection_rows(ed, r);
        let multi = span.start() != span.end();
        rows.extend(span.filter(|&row| !(multi && ed.line_range(row).is_empty())));
    }
    rows.sort_unstable();
    rows.dedup();
    let mut edits = Vec::new();
    for row in rows {
        let line = ed.line_text(row);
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
    for (rows, _) in line_blocks(ed, false) {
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
