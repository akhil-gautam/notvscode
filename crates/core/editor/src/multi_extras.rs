//! Multi-cursor extras and selection anchor (7A-2 Task 18; 1.143.0 WB 3598149 / 2305262).
use crate::{Editor, EditorError, multi};
use nv_command::Args;
use nv_text::{Assoc, ChangeSet, SelRange, Selections};
use std::ops::Range;

type R = Result<(), EditorError>;

const MATCH_LIMIT: usize = 1 << 30;

impl Editor {
    /// The selection anchor, a byte offset kept through edits with `Assoc::After` (T18-07).
    pub fn selection_anchor(&self) -> Option<usize> {
        self.selection_anchor
    }

    /// `"Anchor set at {line}:{column}"` (1.143.0 nls 998), 1-based line and UTF-16 column.
    pub fn selection_anchor_message(&self) -> Option<String> {
        let a = self.selection_anchor?.min(self.rope().len_bytes());
        let row = self.row_of(a);
        let line_start = self.line_start(row);
        let utf16_col: usize = self
            .rope()
            .slice(line_start..a)
            .chars()
            .map(char::len_utf16)
            .sum();
        Some(format!("Anchor set at {}:{}", row + 1, utf16_col + 1))
    }

    /// Map the selection anchor through `changes` using `Assoc::After` (T18-07, AM1).
    pub(crate) fn map_anchor(&mut self, changes: &ChangeSet) {
        if let Some(a) = &mut self.selection_anchor {
            *a = changes.map(*a, Assoc::After);
        }
    }
}

/// Selections in VS Code's order: primary first, then the remaining selections in document order.
fn vscode_order(selections: &Selections) -> Vec<SelRange> {
    let primary_ix = selections.primary_index();
    let ranges = selections.ranges();
    let mut out = Vec::with_capacity(ranges.len());
    if let Some(&p) = ranges.get(primary_ix) {
        out.push(p);
    }
    for (i, &r) in ranges.iter().enumerate() {
        if i != primary_ix {
            out.push(r);
        }
    }
    out
}

fn next_match(ed: &mut Editor) -> Option<Range<usize>> {
    if let Some(m) = ed
        .find_session
        .as_mut()
        .and_then(|s| s.current_match.take())
    {
        return Some(m);
    }
    let from = ed.find_session.as_ref().map_or(0, |s| s.last.end);
    let len = ed.rope().len_bytes();
    multi::find(ed, from..len, 1)
        .pop()
        .or_else(|| multi::find(ed, 0..len, 1).pop())
}

fn previous_match(ed: &mut Editor) -> Option<Range<usize>> {
    if let Some(m) = ed
        .find_session
        .as_mut()
        .and_then(|s| s.current_match.take())
    {
        return Some(m);
    }
    let last = ed.find_session.as_ref()?.last.clone();
    let len = ed.rope().len_bytes();
    multi::find(ed, 0..last.start, MATCH_LIMIT)
        .pop()
        .or_else(|| multi::find(ed, last.end..len, MATCH_LIMIT).pop())
}

fn is_already_selected(ed: &Editor, m: &Range<usize>) -> bool {
    ed.selections.ranges().iter().any(|r| r.range() == *m)
}

/// Replace the last-added selection (`FindSession::last`, or last in document order) with `m`,
/// keeping the primary selection unless it was the replaced one.
fn replace_last_selection(ed: &mut Editor, m: Range<usize>) {
    let ranges = ed.selections.ranges();
    let primary_ix = ed.selections.primary_index();
    let last_range = ed.find_session.as_ref().map(|s| s.last.clone());
    let remove_ix = last_range
        .and_then(|last| ranges.iter().rposition(|r| r.range() == last))
        .unwrap_or_else(|| ranges.len().saturating_sub(1));
    let keep_primary = if remove_ix == primary_ix {
        SelRange::new(m.start, m.end)
    } else {
        ranges[primary_ix]
    };
    let mut new_ranges: Vec<SelRange> = ranges
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != remove_ix)
        .map(|(_, &r)| r)
        .collect();
    new_ranges.push(SelRange::new(m.start, m.end));
    let new_primary = new_ranges
        .iter()
        .position(|r| *r == keep_primary)
        .unwrap_or(0);
    ed.selections = Selections::from_ranges(new_ranges, new_primary);
    if let Some(s) = &mut ed.find_session {
        s.last = m;
    }
}

pub fn add_selection_to_previous_find_match(ed: &mut Editor, _: &Args) -> R {
    if ed.find_session.is_none() && ed.selections.len() > 1 && !multi::same_text(ed) {
        let ranges = ed
            .selections
            .ranges()
            .iter()
            .map(
                |r| match multi::word_at(ed, r.head).filter(|_| r.is_empty()) {
                    Some(w) => SelRange::new(w.start, w.end),
                    None => *r,
                },
            )
            .collect();
        ed.selections = Selections::from_ranges(ranges, ed.selections.primary_index());
        return Ok(());
    }
    if !multi::begin_session(ed) {
        return Ok(());
    }
    let Some(m) = previous_match(ed) else {
        return Ok(());
    };
    if is_already_selected(ed, &m) {
        return Ok(());
    }
    let primary = *ed.selections.primary();
    let mut ranges = ed.selections.ranges().to_vec();
    ranges.push(SelRange::new(m.start, m.end));
    let primary_ix = ranges.iter().position(|r| *r == primary).unwrap_or(0);
    ed.selections = Selections::from_ranges(ranges, primary_ix);
    if let Some(s) = &mut ed.find_session {
        s.last = m;
    }
    Ok(())
}

pub fn move_selection_to_next_find_match(ed: &mut Editor, _: &Args) -> R {
    if !multi::begin_session(ed) {
        return Ok(());
    }
    let Some(m) = next_match(ed) else {
        return Ok(());
    };
    replace_last_selection(ed, m);
    Ok(())
}

pub fn move_selection_to_previous_find_match(ed: &mut Editor, _: &Args) -> R {
    if !multi::begin_session(ed) {
        return Ok(());
    }
    let Some(m) = previous_match(ed) else {
        return Ok(());
    };
    replace_last_selection(ed, m);
    Ok(())
}

/// `Qqi.getCursorsForSelection` (1.143.0): for each non-empty selection in VS Code order, add a
/// cursor at the end of each line before `end_row`, plus at `end` when end col > 1.
pub fn insert_cursor_at_end_of_each_line_selected(ed: &mut Editor, _: &Args) -> R {
    let ordered = vscode_order(&ed.selections);
    let mut cursors: Vec<SelRange> = Vec::new();
    for sel in ordered {
        if sel.is_empty() {
            continue;
        }
        let start = sel.start();
        let end = sel.end();
        let start_row = ed.row_of(start);
        let end_row = ed.row_of(end);
        for row in start_row..end_row {
            let eol = ed.line_start(row) + ed.line_text(row).len();
            cursors.push(SelRange::cursor(eol));
        }
        if end > ed.line_start(end_row) {
            cursors.push(SelRange::cursor(end));
        }
    }
    if let Some(&first) = cursors.first() {
        ed.selections = Selections::from_ranges(cursors, 0);
        // Ensure `first` is primary after `from_ranges` sorts by document order.
        if let Some(ix) = ed.selections.ranges().iter().position(|r| *r == first) {
            let ranges = ed.selections.ranges().to_vec();
            ed.selections = Selections::from_ranges(ranges, ix);
        }
    }
    Ok(())
}

/// Byte offset on `row` after advancing `char_col` chars, clamped to the line's end.
fn offset_at_char_col(ed: &Editor, row: usize, char_col: usize) -> usize {
    let start = ed.line_start(row);
    let text = ed.line_text(row);
    let byte_col = text
        .char_indices()
        .nth(char_col)
        .map_or(text.len(), |(i, _)| i);
    start + byte_col
}

/// `Yqi` / `Xqi` (`addCursorsToBottom` / `addCursorsToTop`, T18-06, R4).
fn add_cursors_vertical(ed: &mut Editor, down: bool) -> R {
    let primary = *ed.selections.primary();
    let start = primary.start();
    let end = primary.end();
    let start_row = ed.row_of(start);
    let end_row = ed.row_of(end);
    let start_col = ed
        .rope()
        .slice(ed.line_start(start_row)..start)
        .chars()
        .count();
    let end_col = ed.rope().slice(ed.line_start(end_row)..end).chars().count();
    let limit = ed.options.multi_cursor_limit.max(1);
    let total_lines = ed.rope().len_lines();

    let mut ranges: Vec<SelRange> = Vec::new();
    let primary_sel = SelRange::new(
        offset_at_char_col(ed, start_row, start_col),
        offset_at_char_col(ed, start_row, end_col),
    );
    if down {
        for row in start_row..total_lines {
            if ranges.len() >= limit {
                break;
            }
            ranges.push(SelRange::new(
                offset_at_char_col(ed, row, start_col),
                offset_at_char_col(ed, row, end_col),
            ));
        }
    } else {
        for row in (0..=start_row).rev() {
            if ranges.len() >= limit {
                break;
            }
            ranges.push(SelRange::new(
                offset_at_char_col(ed, row, start_col),
                offset_at_char_col(ed, row, end_col),
            ));
        }
    }
    if ranges.is_empty() {
        return Ok(());
    }
    // `Selections::from_ranges` sorts by document order; find `primary_sel` afterwards.
    let tmp = Selections::from_ranges(ranges, 0);
    let primary_ix = tmp
        .ranges()
        .iter()
        .position(|r| *r == primary_sel)
        .unwrap_or(0);
    ed.selections = Selections::from_ranges(tmp.ranges().to_vec(), primary_ix);
    Ok(())
}

pub fn add_cursors_to_bottom(ed: &mut Editor, _: &Args) -> R {
    add_cursors_vertical(ed, true)
}

pub fn add_cursors_to_top(ed: &mut Editor, _: &Args) -> R {
    add_cursors_vertical(ed, false)
}

pub fn set_selection_anchor(ed: &mut Editor, _: &Args) -> R {
    ed.selection_anchor = Some(ed.selections.primary().head);
    Ok(())
}

pub fn go_to_selection_anchor(ed: &mut Editor, _: &Args) -> R {
    if let Some(a) = ed.selection_anchor {
        let pos = a.min(ed.rope().len_bytes());
        ed.selections = Selections::single(SelRange::cursor(pos));
    }
    Ok(())
}

pub fn select_from_anchor_to_cursor(ed: &mut Editor, _: &Args) -> R {
    if let Some(a) = ed.selection_anchor.take() {
        let len = ed.rope().len_bytes();
        let pos = a.min(len);
        let head = ed.selections.primary().head.min(len);
        ed.selections = Selections::single(SelRange::new(pos, head));
    }
    Ok(())
}

pub fn cancel_selection_anchor(ed: &mut Editor, _: &Args) -> R {
    ed.selection_anchor = None;
    Ok(())
}
