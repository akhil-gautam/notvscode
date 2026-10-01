//! Indent guides (`editor.guides.indentation`), from the text model's
//! `getLinesIndentGuides` and `getActiveIndentGuide`.
//!
//! The indentation of a line is `cY` (`computeIndentLevel`): the visual width of its leading
//! spaces and tabs, or -1 when nothing else is on it.
//!
//! ```text
//! function cY(s,o){let e=0,t=0,i=s.length;for(;t<i;){let n=s.charCodeAt(t);if(n===32)e++;
//!   else if(n===9)e=e-e%o+o;else break;t++}return t===i?-1:e}
//! ```
//!
//! A line with text has `ceil(indent / indentSize)` guides. A blank line takes its guides
//! from the nearest lines with text above and below it:
//!
//! ```text
//! _getIndentLevelForWhitespaceLine(e,t,i){let n=this.textModel.getOptions();
//!   return t===-1||i===-1?0:t<i?1+Math.floor(t/n.indentSize)
//!     :t===i||e?Math.ceil(i/n.indentSize):1+Math.floor(i/n.indentSize)}
//! ```
//!
//! with `t` the indentation above, `i` the one below and `e` the language's
//! `foldingRules.offSide`.
//!
//! What is bounded. VS Code looks for those neighbours however far they are, and scans up to
//! 5e4 lines each way for the active guide. Here the neighbour search stops after
//! [`MAX_BLANK_SEARCH`] lines (a blank line with no neighbour in reach has no guides), the
//! active guide's scan after [`MAX_ACTIVE_SCAN`] lines each way, and the indentation of a line
//! is read from at most [`MAX_INDENT_BYTES`] bytes. A frame's work is bounded by those, not by
//! the file.
use crate::Editor;

/// How many lines a blank line looks above and below for its neighbours.
pub const MAX_BLANK_SEARCH: usize = 10_000;
/// How many lines the active guide's scan walks above and below the cursor
/// (VS Code: `F>5e4`).
pub const MAX_ACTIVE_SCAN: usize = 5_000;
/// Leading whitespace read per line: more is as deep as that.
pub const MAX_INDENT_BYTES: usize = 10_000;

/// The line range of the active guide and its level: `getActiveIndentGuide`'s
/// `{startLineNumber, endLineNumber, indent}`, with 0-based lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveGuide {
    pub start_line: usize,
    pub end_line: usize,
    pub indent: u32,
}

/// `cY`: the width of `line`'s indentation, `None` for a line with only spaces and tabs.
pub fn indent_width(line: &str, tab_size: u32) -> Option<u32> {
    width_of(line.bytes(), tab_size)
}

fn width_of(bytes: impl Iterator<Item = u8>, tab_size: u32) -> Option<u32> {
    let tab = tab_size.max(1);
    let mut width = 0u32;
    for (read, b) in bytes.enumerate() {
        match b {
            b' ' => width = width.saturating_add(1),
            b'\t' => width = width.saturating_add(tab - width % tab),
            _ => return Some(width),
        }
        if read >= MAX_INDENT_BYTES {
            return Some(width);
        }
    }
    None
}

/// `_getIndentLevelForWhitespaceLine`; -1 is "no line".
fn whitespace_line_level(off_side: bool, above: i64, below: i64, indent_size: i64) -> i64 {
    if above == -1 || below == -1 {
        0
    } else if above < below {
        1 + above / indent_size
    } else if above == below || off_side {
        (below + indent_size - 1) / indent_size
    } else {
        1 + below / indent_size
    }
}

/// The nearest line with text before `line` (exclusive) and its indentation, within
/// [`MAX_BLANK_SEARCH`] lines.
fn nearest_above(line: i64, level: &dyn Fn(i64) -> i64) -> (i64, i64) {
    let mut at = line - 1;
    let stop = (line - MAX_BLANK_SEARCH as i64).max(0);
    while at >= stop {
        let l = level(at);
        if l >= 0 {
            return (at, l);
        }
        at -= 1;
    }
    (-1, -1)
}

/// The nearest line with text from `line` (inclusive) to the end, and its indentation,
/// within [`MAX_BLANK_SEARCH`] lines.
fn nearest_below(line: i64, count: i64, level: &dyn Fn(i64) -> i64) -> (i64, i64) {
    let stop = (line + MAX_BLANK_SEARCH as i64).min(count);
    let mut at = line;
    while at < stop {
        let l = level(at);
        if l >= 0 {
            return (at, l);
        }
        at += 1;
    }
    (-1, -1)
}

fn as_level<'a>(level: &'a dyn Fn(usize) -> Option<u32>) -> impl Fn(i64) -> i64 + 'a {
    move |i| {
        usize::try_from(i)
            .ok()
            .and_then(level)
            .map_or(-1, i64::from)
    }
}

/// `getLinesIndentGuides` for `rows` (0-based, ascending; consecutive rows share the search
/// for their blank neighbours, as the model's loop over a line range does): the number of
/// guides of each. `level` is the indentation of a line (`None`: blank) and `count` the
/// number of lines; rows at or past it have no guides.
pub fn lines_indent_guides(
    rows: &[usize],
    count: usize,
    level: &dyn Fn(usize) -> Option<u32>,
    indent_size: u32,
    off_side: bool,
) -> Vec<u32> {
    let level = as_level(level);
    let size = i64::from(indent_size.max(1));
    let n = count as i64;
    // The nearest line with text above and below, as the model's `l, u, p, m`: -2 is "not
    // searched yet".
    let (mut above, mut above_level, mut below, mut below_level) = (-2i64, -1i64, -2i64, -1i64);
    let mut last: Option<usize> = None;
    let mut out = Vec::with_capacity(rows.len());
    for &row in rows {
        if row >= count {
            out.push(0);
            continue;
        }
        let g = row as i64;
        if last.is_none_or(|l| l + 1 != row) {
            // Not the line after the last one: what was found above is not its neighbour.
            above = -2;
        }
        last = Some(row);
        let v = level(g);
        if v >= 0 {
            above = g;
            above_level = v;
            out.push(((v + size - 1) / size) as u32);
            continue;
        }
        if above == -2 {
            (above, above_level) = nearest_above(g, &level);
        }
        if below != -1 && (below == -2 || below < g) {
            (below, below_level) = nearest_below(g + 1, n, &level);
        }
        out.push(whitespace_line_level(off_side, above_level, below_level, size) as u32);
    }
    out
}

/// What the scan of one side of the active guide knows of the lines with text around the
/// line it is at (`m` and `S` in the model).
struct Side {
    /// The line with text above, its indentation (-2: not searched, -1: none).
    above: i64,
    above_level: i64,
    below: i64,
    below_level: i64,
}

impl Side {
    fn new() -> Side {
        Side {
            above: -2,
            above_level: -1,
            below: -2,
            below_level: -1,
        }
    }
}

/// `getActiveIndentGuide(lineNumber, minLineNumber, maxLineNumber)` with 0-based lines: the
/// guide of the cursor's line, as the lines around it that are at least as deep. The scan
/// reads one line past either end of `min..=max` and no more, and at most
/// [`MAX_ACTIVE_SCAN`] lines each way.
pub fn active_indent_guide(
    line: usize,
    min: usize,
    max: usize,
    count: usize,
    level: &dyn Fn(usize) -> Option<u32>,
    indent_size: u32,
    off_side: bool,
) -> ActiveGuide {
    let level = as_level(level);
    let size = i64::from(indent_size.max(1));
    let n = count as i64;
    let whole = |v: i64| (v + size - 1) / size;
    // The model counts lines from 1.
    let (e, t, i) = (line as i64 + 1, min as i64 + 1, max as i64 + 1);
    // `m`, the upward side: the line above is searched again when it is not above the line
    // looked at any more, the line below once.
    let mut up = Side::new();
    up.above = -2;
    // `S`, the downward side: the line above once, the line below when it is not below.
    let mut down = Side::new();
    let up_refresh = |up: &mut Side, f: i64| {
        if up.above != -1 && (up.above == -2 || up.above > f - 1) {
            (up.above, up.above_level) = nearest_above(f - 1, &level);
        }
        if up.below == -2 {
            (up.below, up.below_level) = nearest_below(f, n, &level);
        }
    };
    let down_refresh = |down: &mut Side, f: i64| {
        if down.above == -2 {
            (down.above, down.above_level) = nearest_above(f - 1, &level);
        }
        if down.below != -1 && (down.below == -2 || down.below < f - 1) {
            (down.below, down.below_level) = nearest_below(f, n, &level);
        }
    };
    let (mut start, mut end, mut indent) = (0i64, 0i64, 0i64);
    let (mut w, mut k) = (true, true);
    let (mut z_first, mut f) = (0i64, 0i64);
    loop {
        if !(w || k) {
            break;
        }
        let h = e - f;
        let u = e + f;
        if f > 1 && (h < 1 || h < t) {
            w = false;
        }
        if f > 1 && (u > n || u > i) {
            k = false;
        }
        if f > MAX_ACTIVE_SCAN as i64 {
            w = false;
            k = false;
        }
        let mut z = -1;
        if w && h >= 1 {
            let oe = level(h - 1);
            if oe >= 0 {
                up.below = h - 1;
                up.below_level = oe;
                z = whole(oe);
            } else {
                up_refresh(&mut up, h);
                z = whitespace_line_level(off_side, up.above_level, up.below_level, size);
            }
        }
        let mut d = -1;
        if k && u <= n {
            let oe = level(u - 1);
            if oe >= 0 {
                down.above = u - 1;
                down.above_level = oe;
                d = whole(oe);
            } else {
                down_refresh(&mut down, u);
                d = whitespace_line_level(off_side, down.above_level, down.below_level, size);
            }
        }
        if f == 0 {
            z_first = z;
            f += 1;
            continue;
        }
        if f == 1 {
            if u <= n && d >= 0 && z_first + 1 == d {
                w = false;
                (start, end, indent) = (u, u, d);
                f += 1;
                continue;
            }
            if h >= 1 && z >= 0 && z - 1 == z_first {
                k = false;
                (start, end, indent) = (h, h, z);
                f += 1;
                continue;
            }
            (start, end, indent) = (e, e, z_first);
            if indent == 0 {
                break;
            }
        }
        if w {
            if z >= indent {
                start = h;
            } else {
                w = false;
            }
        }
        if k {
            if d >= indent {
                end = u;
            } else {
                k = false;
            }
        }
        f += 1;
    }
    ActiveGuide {
        start_line: (start - 1).max(0) as usize,
        end_line: (end - 1).max(0) as usize,
        indent: indent.max(0) as u32,
    }
}

impl Editor {
    /// The indentation of buffer row `row`: `None` for a blank line.
    fn row_indent(&self, row: usize) -> Option<u32> {
        let rope = self.buffer.rope();
        let range = rope.line_range(row);
        width_of(
            rope.chunks_in(range).flat_map(str::bytes),
            self.options.tab_size,
        )
    }

    /// The number of indent guides on each of `rows` (buffer rows, ascending): VS Code's
    /// `getLinesIndentGuides`, with the indent size being the tab size.
    pub fn indent_guides(&self, rows: &[usize]) -> Vec<u32> {
        let count = self.buffer.rope().len_lines();
        lines_indent_guides(
            rows,
            count,
            &|r| self.row_indent(r),
            self.options.tab_size,
            self.language().brackets.off_side,
        )
    }

    /// `getActiveIndentGuide(row + 1, min_row + 1, max_row + 1)`: the lines and the level of
    /// the guide to highlight for a cursor on `row`, when `min_row..=max_row` is shown.
    pub fn active_indent_guide(&self, row: usize, min_row: usize, max_row: usize) -> ActiveGuide {
        let count = self.buffer.rope().len_lines();
        active_indent_guide(
            row.min(count.saturating_sub(1)),
            min_row,
            max_row,
            count,
            &|r| self.row_indent(r),
            self.options.tab_size,
            self.language().brackets.off_side,
        )
    }
}
