//! Column (box) selection: visual columns (`CursorColumns` / `il`, 1.143.0 WB 484627),
//! keyboard column-select commands (`cursorColumnSelect*`, WB 690996), mouse column-select
//! model, and `editor.action.toggleColumnSelection` (1.143.0 WB 6567020).
use crate::{Editor, EditorError};
use nv_command::Args;
use nv_display::is_fullwidth;
use nv_text::{SelRange, Selections};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

/// VS Code `isEmojiImprecise` (`ogt`, 1.143.0 WB 101015; `zlt` in 1.141.0).
fn is_emoji_imprecise(c: char) -> bool {
    let x = c as u32;
    (127462..=127487).contains(&x)
        || x == 8986
        || x == 8987
        || x == 9200
        || x == 9203
        || (9728..=10175).contains(&x)
        || x == 11088
        || x == 11093
        || (127744..=128591).contains(&x)
        || (128640..=128764).contains(&x)
        || (128992..=129008).contains(&x)
        || (129280..=129535).contains(&x)
        || (129648..=129782).contains(&x)
}

fn next_visible_column(first: char, col: usize, tab_size: usize) -> usize {
    if first == '\t' {
        col + tab_size - col % tab_size
    } else if is_fullwidth(first) || is_emoji_imprecise(first) {
        col + 2
    } else {
        col + 1
    }
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Visual column of byte `column` in `line`, walking grapheme clusters (tabs expand to the
/// next multiple of `tab_size`; full-width CJK and emoji are 2 wide; combining marks are 0;
/// other graphemes are 1 wide). VS Code `CursorColumns.visibleColumnFromColumn` (1.143.0 WB 484627).
pub fn visible_column(line: &str, column: usize, tab_size: u32) -> usize {
    let tab = tab_size.max(1) as usize;
    let limit = floor_char_boundary(line, column.min(line.len()));
    let mut vis = 0usize;
    for (_, g) in line[..limit].grapheme_indices(true) {
        if let Some(first) = g.chars().next() {
            vis = next_visible_column(first, vis, tab);
        }
    }
    vis
}

/// The byte column of `line` nearest to visual column `visual` (ties go left; past the end
/// gives `line.len()`). Never splits a grapheme cluster. VS Code `CursorColumns.columnFromVisibleColumn`.
pub fn column_from_visible(line: &str, visual: usize, tab_size: u32) -> usize {
    if visual == 0 {
        return 0;
    }
    let tab = tab_size.max(1) as usize;
    let mut cur_vis = 0usize;
    let mut cur_byte = 0usize;
    for (i, g) in line.grapheme_indices(true) {
        let Some(first) = g.chars().next() else {
            continue;
        };
        let next_byte = i + g.len();
        let next_vis = next_visible_column(first, cur_vis, tab);
        if next_vis >= visual {
            let left_dist = visual - cur_vis;
            let right_dist = next_vis - visual;
            return if right_dist < left_dist {
                next_byte
            } else {
                cur_byte
            };
        }
        cur_vis = next_vis;
        cur_byte = next_byte;
    }
    line.len()
}

/// Pure box builder (`Yre.columnSelect`, 1.141.0 WB 490002): generates up to `limit`
/// selections from `from_row` toward `to_row` inclusive, with the first generated selection
/// as index 0 (primary).
pub fn column_select_box<'a, F>(
    from_row: usize,
    from_visual: usize,
    to_row: usize,
    to_visual: usize,
    tab_size: u32,
    limit: usize,
    row_info: F,
) -> Vec<SelRange>
where
    F: Fn(usize) -> (usize, Cow<'a, str>),
{
    let limit = limit.max(1);
    let mut out = Vec::new();
    let step: isize = if from_row <= to_row { 1 } else { -1 };
    let mut row = from_row as isize;
    let end = to_row as isize;
    loop {
        if out.len() >= limit {
            break;
        }
        let (base, text) = row_info(row as usize);
        let f = column_from_visible(&text, from_visual, tab_size);
        let v = column_from_visible(&text, to_visual, tab_size);
        let b = visible_column(&text, f, tab_size);
        let s = visible_column(&text, v, tab_size);
        let skip = (from_visual < to_visual && (b > to_visual || s < from_visual))
            || (from_visual > to_visual && (s > from_visual || b < to_visual));
        if !skip {
            out.push(SelRange::new(base + f, base + v));
        }
        if row == end {
            break;
        }
        row += step;
    }
    if out.is_empty() {
        let mut row = from_row as isize;
        loop {
            if out.len() >= limit {
                break;
            }
            let (base, text) = row_info(row as usize);
            out.push(SelRange::cursor(base + text.len()));
            if row == end {
                break;
            }
            row += step;
        }
    }
    out
}

#[derive(Clone, Debug)]
pub(crate) struct ColumnSelectState {
    from_row: usize,
    from_visual: usize,
    to_row: usize,
    to_visual: usize,
    set: Selections,
    version: u64,
}

impl Editor {
    fn derived_column_state(&self) -> (usize, usize, usize, usize) {
        let rope = self.rope();
        let tab = self.options.tab_size;
        let primary = self.selections.primary();
        let from_row = self.display_map.to_display_row(&rope, primary.anchor) as usize;
        let from_range = self.display_map.row_range(&rope, from_row as u32);
        let from_vis = visible_column(
            &rope.slice(from_range.clone()),
            primary.anchor.saturating_sub(from_range.start),
            tab,
        );
        let to_row = self.display_map.to_display_row(&rope, primary.head) as usize;
        let to_range = self.display_map.row_range(&rope, to_row as u32);
        let to_vis = visible_column(
            &rope.slice(to_range.clone()),
            primary.head.saturating_sub(to_range.start),
            tab,
        );
        (from_row, from_vis, to_row, to_vis)
    }

    fn current_column_state(&self) -> (usize, usize, usize, usize) {
        if let Some(st) = &self.column_select
            && st.version == self.version()
            && st.set == self.selections
        {
            return (st.from_row, st.from_visual, st.to_row, st.to_visual);
        }
        self.derived_column_state()
    }

    fn apply_column_select(
        &mut self,
        from_row: usize,
        from_visual: usize,
        to_row: usize,
        to_visual: usize,
    ) {
        let rope = self.rope();
        let last_row = self.display_map.row_count(&rope).saturating_sub(1) as usize;
        let from_row = from_row.min(last_row);
        let to_row = to_row.min(last_row);
        let tab = self.options.tab_size;
        let limit = self.options.multi_cursor_limit.max(1);
        let ranges = column_select_box(from_row, from_visual, to_row, to_visual, tab, limit, |r| {
            let range = self.display_map.row_range(&rope, r as u32);
            (range.start, rope.slice(range))
        });
        self.selections = Selections::from_ranges(ranges, 0);
        self.column_select = Some(ColumnSelectState {
            from_row,
            from_visual,
            to_row,
            to_visual,
            set: self.selections.clone(),
            version: self.version(),
        });
    }

    /// Mouse down with the column-select modifier at display (`row`, `visual`): the box is
    /// one cursor. `visual` may lie past the end of the line (a virtual column).
    pub fn column_select_start(&mut self, row: usize, visual: usize) {
        self.apply_column_select(row, visual, row, visual);
    }

    /// Mouse drag to display (`row`, `visual`): the box from the stored start to here.
    pub fn column_select_extend(&mut self, row: usize, visual: usize) {
        let (from_row, from_vis, _, _) = self.current_column_state();
        self.apply_column_select(from_row, from_vis, row, visual);
    }
}

type R = Result<(), EditorError>;

pub(crate) fn left(ed: &mut Editor, _: &Args) -> R {
    let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
    ed.apply_column_select(from_row, from_vis, to_row, to_vis.saturating_sub(1));
    Ok(())
}

pub(crate) fn right(ed: &mut Editor, _: &Args) -> R {
    let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
    let rope = ed.rope();
    let tab = ed.options.tab_size;
    let tab_usize = tab.max(1) as usize;
    let lo = from_row.min(to_row);
    let hi = from_row.max(to_row);
    let mut max_vis = 0usize;
    for r in lo..=hi {
        let range = ed.display_map.row_range(&rope, r as u32);
        // R4: byte length * tab_size is an upper bound on visual width; skip short lines.
        if range.len().saturating_mul(tab_usize) <= max_vis {
            continue;
        }
        let vis = visible_column(&rope.slice(range.clone()), range.len(), tab);
        if vis > max_vis {
            max_vis = vis;
        }
    }
    let next_vis = if to_vis < max_vis { to_vis + 1 } else { to_vis };
    ed.apply_column_select(from_row, from_vis, to_row, next_vis);
    Ok(())
}

pub(crate) fn up(ed: &mut Editor, _: &Args) -> R {
    let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
    ed.apply_column_select(from_row, from_vis, to_row.saturating_sub(1), to_vis);
    Ok(())
}

pub(crate) fn down(ed: &mut Editor, _: &Args) -> R {
    let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
    let last = ed.display_map.row_count(&ed.rope()).saturating_sub(1) as usize;
    ed.apply_column_select(from_row, from_vis, (to_row + 1).min(last), to_vis);
    Ok(())
}

pub(crate) fn page_up(ed: &mut Editor, _: &Args) -> R {
    let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
    let page = ed.viewport_rows().saturating_sub(2).max(1) as usize;
    ed.apply_column_select(from_row, from_vis, to_row.saturating_sub(page), to_vis);
    Ok(())
}

pub(crate) fn page_down(ed: &mut Editor, _: &Args) -> R {
    let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
    let page = ed.viewport_rows().saturating_sub(2).max(1) as usize;
    let last = ed.display_map.row_count(&ed.rope()).saturating_sub(1) as usize;
    ed.apply_column_select(
        from_row,
        from_vis,
        to_row.saturating_add(page).min(last),
        to_vis,
    );
    Ok(())
}

pub(crate) fn toggle(ed: &mut Editor, _: &Args) -> R {
    ed.options.column_selection = !ed.options.column_selection;
    if ed.options.column_selection {
        let (from_row, from_vis, to_row, to_vis) = ed.derived_column_state();
        ed.apply_column_select(from_row, from_vis, to_row, to_vis);
    } else {
        let (from_row, from_vis, to_row, to_vis) = ed.current_column_state();
        let rope = ed.rope();
        let tab = ed.options.tab_size;
        let from_range = ed.display_map.row_range(&rope, from_row as u32);
        let anchor = from_range.start + column_from_visible(&rope.slice(from_range), from_vis, tab);
        let to_range = ed.display_map.row_range(&rope, to_row as u32);
        let head = to_range.start + column_from_visible(&rope.slice(to_range), to_vis, tab);
        ed.selections = Selections::single(SelRange::new(anchor, head));
        ed.column_select = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_skipped_falls_back_to_line_ends() {
        let lines = ["ab", "ab"];
        let bases = [0usize, 3];
        let sels = column_select_box(0, 5, 1, 9, 4, 100, |r| (bases[r], Cow::Borrowed(lines[r])));
        assert_eq!(sels, vec![SelRange::cursor(2), SelRange::cursor(5)]);
    }
}
