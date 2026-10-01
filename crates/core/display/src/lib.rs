//! Buffer ↔ display coordinates and the rows the editor view paints.
//!
//! v1 has one layer, tab expansion, so display row == buffer row. `DisplayMap` is the only type
//! the editor and the view talk to: folding (`FoldMap`), soft wrap (`WrapMap`) and block rows
//! (`BlockMap`) slot in as further layers inside it without changing this API, which is why
//! callers must never assume the row mapping is the identity.
use nv_syntax::HighlightId;
use nv_text::{Bias, Rope};
use smallvec::SmallVec;
use std::ops::Range;

/// VS Code's `editor.stopRenderingLineAfter` default, in UTF-16 code units like VS Code:
/// longer lines are cut for painting (at the char boundary at or before the limit).
pub const MAX_RENDER_LINE_UTF16: usize = 10_000;

/// VS Code's `editor.tabSize` maximum; tab sizes are clamped to `1..=MAX_TAB_SIZE`.
pub const MAX_TAB_SIZE: u32 = 100;

/// A display position. `column` is a visual column: one per char, tabs to the next stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayPoint {
    pub row: u32,
    pub column: u32,
}

impl DisplayPoint {
    pub fn new(row: u32, column: u32) -> Self {
        Self { row, column }
    }
}

/// One contiguous run of `DisplayLine::text` with one highlight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub range: Range<usize>,
    pub highlight: Option<HighlightId>,
}

/// A buffer char drawn as different text: a tab as spaces, a control char as its
/// Control Pictures symbol (U+2400 block, like VS Code's `renderControlCharacters`), and
/// U+2028, U+2029, U+0085 and U+FEFF as U+FFFD (VS Code's `viewLineRenderer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Subst {
    buffer_col: usize,
    buffer_len: usize,
    text_col: usize,
    text_len: usize,
}

/// A run of painted visual columns with one highlight: what the minimap draws for a row, one
/// cell per column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnRun {
    pub start: u32,
    pub len: u32,
    pub highlight: Option<HighlightId>,
}

/// A row's column runs, in column order.
pub type ColumnRuns = SmallVec<[ColumnRun; 8]>;

/// A display row ready to shape: `text` is what gets painted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayLine {
    pub row: u32,
    /// `None` for rows that are not buffer text (block rows, later).
    pub buffer_row: Option<u32>,
    /// Byte offset of the row's first char in the buffer.
    pub buffer_start: usize,
    /// Bytes of the buffer line that `text` covers (less than the line when truncated).
    pub buffer_len: usize,
    pub text: String,
    pub chunks: SmallVec<[Chunk; 8]>,
    pub truncated: bool,
    substs: SmallVec<[Subst; 4]>,
}

impl DisplayLine {
    /// Index into `text` for a byte column of the buffer line. Past the rendered part →
    /// `text.len()`.
    /// A column inside a char maps to that char's start.
    pub fn text_index(&self, buffer_col: usize) -> usize {
        if buffer_col >= self.buffer_len {
            return self.text.len();
        }
        let mut delta: isize = 0;
        for s in &self.substs {
            if s.buffer_col >= buffer_col {
                break;
            }
            delta += s.text_len as isize - s.buffer_len as isize;
        }
        // Outside substitutions `text` repeats the buffer bytes, so its char boundaries are
        // the buffer's.
        let mut ix = ((buffer_col as isize + delta) as usize).min(self.text.len());
        while !self.text.is_char_boundary(ix) {
            ix -= 1;
        }
        ix
    }

    /// Byte column of the buffer line for an index into `text`. Inside a tab or control-char
    /// substitution, or inside any other char, `Bias::Left` gives the char's start and
    /// `Bias::Right` its end.
    pub fn buffer_col(&self, text_ix: usize, bias: Bias) -> usize {
        let mut text_ix = text_ix.min(self.text.len());
        while !self.text.is_char_boundary(text_ix) {
            match bias {
                Bias::Left => text_ix -= 1,
                Bias::Right => text_ix += 1,
            }
        }
        let mut delta: isize = 0;
        for s in &self.substs {
            if text_ix <= s.text_col {
                break;
            }
            if text_ix < s.text_col + s.text_len {
                return match bias {
                    Bias::Left => s.buffer_col,
                    Bias::Right => s.buffer_col + s.buffer_len,
                };
            }
            delta += s.text_len as isize - s.buffer_len as isize;
        }
        ((text_ix as isize - delta) as usize).min(self.buffer_len)
    }
}

/// What a non-tab char is painted as when it is not painted as itself.
fn substitute(c: char) -> Option<char> {
    match c {
        '\u{0}'..='\u{1f}' => char::from_u32(0x2400 + c as u32),
        '\u{7f}' => Some('\u{2421}'),
        '\u{feff}' | '\u{2028}' | '\u{2029}' | '\u{85}' => Some('\u{fffd}'),
        _ => None,
    }
}

/// Bytes of the line at `range` that get painted, and whether that is less than the line:
/// the longest prefix of whole chars within [`MAX_RENDER_LINE_UTF16`] UTF-16 units.
fn render_len(rope: &Rope, range: Range<usize>) -> (usize, bool) {
    let (mut bytes, mut units) = (0, 0);
    for chunk in rope.chunks_in(range) {
        for ch in chunk.chars() {
            units += ch.len_utf16();
            if units > MAX_RENDER_LINE_UTF16 {
                return (bytes, true);
            }
            bytes += ch.len_utf8();
        }
    }
    (bytes, false)
}

#[derive(Clone, Debug)]
pub struct DisplayMap {
    tab_size: u32,
}

impl DisplayMap {
    pub fn new(tab_size: u32) -> Self {
        Self {
            tab_size: tab_size.clamp(1, MAX_TAB_SIZE),
        }
    }

    pub fn tab_size(&self) -> u32 {
        self.tab_size
    }

    pub fn set_tab_size(&mut self, tab_size: u32) {
        self.tab_size = tab_size.clamp(1, MAX_TAB_SIZE);
    }

    pub fn row_count(&self, rope: &Rope) -> u32 {
        rope.len_lines() as u32
    }

    fn advance(&self, column: u32, c: char) -> u32 {
        if c == '\t' {
            column + self.tab_size - column % self.tab_size
        } else {
            column + 1
        }
    }

    /// The display point of a buffer offset. An offset inside a char or a `\r\n` pair is
    /// clipped left first.
    pub fn to_display(&self, rope: &Rope, offset: usize) -> DisplayPoint {
        let p = rope.offset_to_point(rope.clip(offset, Bias::Left));
        let line = rope.line_text(p.row);
        let col = p.col.min(line.len());
        let column = line[..col].chars().fold(0, |c, ch| self.advance(c, ch));
        DisplayPoint::new(p.row as u32, column)
    }

    /// The buffer offset at a display point. A column inside a tab resolves to the tab's
    /// start (`Left`) or end (`Right`); a column past the end resolves to the line end; a row
    /// past the end resolves to the last row.
    pub fn to_buffer(&self, rope: &Rope, point: DisplayPoint, bias: Bias) -> usize {
        let row = (point.row as usize).min(rope.len_lines().saturating_sub(1));
        let range = rope.line_range(row);
        let line = rope.line_text(row);
        let mut column = 0;
        for (i, ch) in line.char_indices() {
            if column >= point.column {
                return range.start + i;
            }
            let next = self.advance(column, ch);
            if next > point.column {
                return match bias {
                    Bias::Left => range.start + i,
                    Bias::Right => range.start + i + ch.len_utf8(),
                };
            }
            column = next;
        }
        range.end
    }

    /// Byte range the rows `rows` render, for fetching highlights once per frame.
    pub fn render_range(&self, rope: &Rope, rows: Range<u32>) -> Range<usize> {
        let last = rows.end.min(self.row_count(rope));
        if rows.start >= last {
            return 0..0;
        }
        let start = rope.line_to_byte(rows.start as usize);
        let end_line = rope.line_range(last as usize - 1);
        start..end_line.start + render_len(rope, end_line).0
    }

    /// Byte range the first `columns` visual columns of `rows` cover, for fetching their
    /// highlights.
    pub fn column_range(&self, rope: &Rope, rows: Range<u32>, columns: u32) -> Range<usize> {
        let last = rows.end.min(self.row_count(rope));
        if rows.start >= last {
            return 0..0;
        }
        let start = rope.line_to_byte(rows.start as usize);
        let end_line = rope.line_range(last as usize - 1);
        start..self.columns_of(rope, end_line, columns, |_, _, _| {})
    }

    /// For each of `rows` (clamped to the document), the runs of its first `columns` visual
    /// columns that paint something, as `lines` renders them: tabs and other whitespace are
    /// gaps and a control char paints its picture. No row text is built.
    pub fn column_runs(
        &self,
        rope: &Rope,
        rows: Range<u32>,
        highlights: &[(Range<usize>, HighlightId)],
        columns: u32,
    ) -> Vec<ColumnRuns> {
        let end = rows.end.min(self.row_count(rope));
        let mut span_ix = 0;
        (rows.start..end.max(rows.start))
            .map(|row| {
                let mut runs = ColumnRuns::new();
                self.columns_of(
                    rope,
                    rope.line_range(row as usize),
                    columns,
                    |abs, column, ch| {
                        if ch == '\t' || (substitute(ch).is_none() && ch.is_whitespace()) {
                            return;
                        }
                        while span_ix < highlights.len() && highlights[span_ix].0.end <= abs {
                            span_ix += 1;
                        }
                        let highlight = highlights
                            .get(span_ix)
                            .filter(|(r, _)| r.start <= abs)
                            .map(|(_, id)| *id);
                        match runs.last_mut() {
                            Some(r) if r.highlight == highlight && r.start + r.len == column => {
                                r.len += 1
                            }
                            _ => runs.push(ColumnRun {
                                start: column,
                                len: 1,
                                highlight,
                            }),
                        }
                    },
                );
                runs
            })
            .collect()
    }

    /// Calls `f(byte offset, visual column, char)` for each char of the line at `range` that
    /// starts before column `columns` (and within the render limit), and returns the byte
    /// offset after the last one.
    fn columns_of(
        &self,
        rope: &Rope,
        range: Range<usize>,
        columns: u32,
        mut f: impl FnMut(usize, u32, char),
    ) -> usize {
        let (mut abs, mut column, mut units) = (range.start, 0, 0);
        for chunk in rope.chunks_in(range) {
            for ch in chunk.chars() {
                units += ch.len_utf16();
                if column >= columns || units > MAX_RENDER_LINE_UTF16 {
                    return abs;
                }
                f(abs, column, ch);
                column = self.advance(column, ch);
                abs += ch.len_utf8();
            }
        }
        abs
    }

    /// Display lines for `rows` (clamped to the document). `highlights` are sorted,
    /// non-overlapping buffer byte spans (as `SyntaxState::highlights` returns them).
    pub fn lines(
        &self,
        rope: &Rope,
        rows: Range<u32>,
        highlights: &[(Range<usize>, HighlightId)],
    ) -> Vec<DisplayLine> {
        let end = rows.end.min(self.row_count(rope));
        let mut span_ix = 0;
        (rows.start..end.max(rows.start))
            .map(|row| self.line(rope, row, highlights, &mut span_ix))
            .collect()
    }

    fn line(
        &self,
        rope: &Rope,
        row: u32,
        spans: &[(Range<usize>, HighlightId)],
        span_ix: &mut usize,
    ) -> DisplayLine {
        let range = rope.line_range(row as usize);
        let (end, truncated) = render_len(rope, range.clone());
        let line = rope.slice(range.start..range.start + end);
        let mut text = String::with_capacity(end);
        let mut chunks: SmallVec<[Chunk; 8]> = SmallVec::new();
        let mut substs: SmallVec<[Subst; 4]> = SmallVec::new();
        let mut column = 0;
        for (i, ch) in line.char_indices() {
            let abs = range.start + i;
            while *span_ix < spans.len() && spans[*span_ix].0.end <= abs {
                *span_ix += 1;
            }
            let highlight = spans
                .get(*span_ix)
                .filter(|(r, _)| r.start <= abs)
                .map(|(_, id)| *id);
            let text_col = text.len();
            if ch == '\t' {
                let width = (self.tab_size - column % self.tab_size) as usize;
                text.extend(std::iter::repeat_n(' ', width));
                substs.push(Subst {
                    buffer_col: i,
                    buffer_len: 1,
                    text_col,
                    text_len: width,
                });
            } else if let Some(pic) = substitute(ch) {
                text.push(pic);
                substs.push(Subst {
                    buffer_col: i,
                    buffer_len: ch.len_utf8(),
                    text_col,
                    text_len: pic.len_utf8(),
                });
            } else {
                text.push(ch);
            }
            column = self.advance(column, ch);
            match chunks.last_mut() {
                Some(c) if c.highlight == highlight && c.range.end == text_col => {
                    c.range.end = text.len()
                }
                _ => chunks.push(Chunk {
                    range: text_col..text.len(),
                    highlight,
                }),
            }
        }
        DisplayLine {
            row,
            buffer_row: Some(row),
            buffer_start: range.start,
            buffer_len: end,
            text,
            chunks,
            truncated,
            substs,
        }
    }
}
