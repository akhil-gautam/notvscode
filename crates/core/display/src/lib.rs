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

/// VS Code's `editor.stopRenderingLineAfter` default: longer lines are cut for painting.
pub const MAX_RENDER_LINE_BYTES: usize = 10_000;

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
/// Control Pictures symbol (U+2400 block, like VS Code's `renderControlCharacters`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Subst {
    buffer_col: usize,
    buffer_len: usize,
    text_col: usize,
    text_len: usize,
}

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
        (buffer_col as isize + delta) as usize
    }

    /// Byte column of the buffer line for an index into `text`. Inside a tab or control-char
    /// substitution, `Bias::Left` gives the char's start and `Bias::Right` its end.
    pub fn buffer_col(&self, text_ix: usize, bias: Bias) -> usize {
        let text_ix = text_ix.min(self.text.len());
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

fn control_picture(c: char) -> Option<char> {
    match c {
        '\u{0}'..='\u{1f}' => char::from_u32(0x2400 + c as u32),
        '\u{7f}' => Some('\u{2421}'),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct DisplayMap {
    tab_size: u32,
}

impl DisplayMap {
    pub fn new(tab_size: u32) -> Self {
        Self {
            tab_size: tab_size.max(1),
        }
    }

    pub fn tab_size(&self) -> u32 {
        self.tab_size
    }

    pub fn set_tab_size(&mut self, tab_size: u32) {
        self.tab_size = tab_size.max(1);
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

    pub fn to_display(&self, rope: &Rope, offset: usize) -> DisplayPoint {
        let p = rope.offset_to_point(offset);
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
        start..end_line.end.min(end_line.start + MAX_RENDER_LINE_BYTES)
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
        let line = rope.slice(range.clone());
        let mut end = line.len();
        let truncated = end > MAX_RENDER_LINE_BYTES;
        if truncated {
            end = MAX_RENDER_LINE_BYTES;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
        }
        let mut text = String::with_capacity(end);
        let mut chunks: SmallVec<[Chunk; 8]> = SmallVec::new();
        let mut substs: SmallVec<[Subst; 4]> = SmallVec::new();
        let mut column = 0;
        for (i, ch) in line[..end].char_indices() {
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
            } else if let Some(pic) = control_picture(ch) {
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
