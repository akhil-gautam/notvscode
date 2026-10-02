//! Buffer ↔ display coordinates and the rows the editor view paints.
//!
//! Tab expansion and hidden (folded) rows. `DisplayMap` is the only type the editor and the
//! view talk to: soft wrap and block rows slot in as further layers inside it without changing
//! this API, which is why callers must never assume display row == buffer row.
mod fold;
mod inject;
mod rows;

pub use fold::HiddenRows;
pub use inject::{InjectSide, InjectStyle, InjectedSpan, Injection, InlayKind};
use nv_syntax::HighlightId;
use nv_text::{Bias, Rope};
use rows::RowIndex;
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
    /// Injected text in `text`, in text order.
    pub injected: SmallVec<[InjectedSpan; 1]>,
    substs: SmallVec<[Subst; 4]>,
}

impl DisplayLine {
    /// Index into `text` for a byte column of the buffer line. Past the rendered part →
    /// `text.len()`. A column inside a char maps to that char's start. Where text is injected
    /// the caret goes after the last `Before` injection at the column, else before the first
    /// `After` one.
    pub fn text_index(&self, buffer_col: usize) -> usize {
        let col = buffer_col.min(self.buffer_len);
        let mut first_after = None;
        let mut last_before = None;
        let mut injected_before = 0;
        for span in &self.injected {
            if span.buffer_col < col {
                injected_before += span.text_range.len();
            } else if span.buffer_col == col {
                match span.side {
                    InjectSide::After => {
                        first_after.get_or_insert(span.text_range.start);
                    }
                    InjectSide::Before => last_before = Some(span.text_range.end),
                }
            } else {
                break;
            }
        }
        if let Some(end) = last_before {
            return end;
        }
        if let Some(start) = first_after {
            return start;
        }
        if buffer_col >= self.buffer_len {
            return self.text.len();
        }
        let mut delta = injected_before as isize;
        for s in &self.substs {
            if s.buffer_col >= buffer_col {
                break;
            }
            delta += s.text_len as isize - s.buffer_len as isize;
        }
        // Outside substitutions and injections `text` repeats the buffer bytes, so its char
        // boundaries are the buffer's.
        let mut ix = ((buffer_col as isize + delta) as usize).min(self.text.len());
        while !self.text.is_char_boundary(ix) {
            ix -= 1;
        }
        ix
    }

    /// Byte column of the buffer line for an index into `text`. Inside a tab or control-char
    /// substitution, or inside any other char, `Bias::Left` gives the char's start and
    /// `Bias::Right` its end. Inside injected text it is where the text is attached, for
    /// either bias: the cursor never enters it.
    pub fn buffer_col(&self, text_ix: usize, bias: Bias) -> usize {
        let mut text_ix = text_ix.min(self.text.len());
        while !self.text.is_char_boundary(text_ix) {
            match bias {
                Bias::Left => text_ix -= 1,
                Bias::Right => text_ix += 1,
            }
        }
        let mut delta: isize = 0;
        for span in &self.injected {
            if text_ix <= span.text_range.start {
                break;
            }
            if text_ix < span.text_range.end {
                return span.buffer_col;
            }
            delta += span.text_range.len() as isize;
        }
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
    hidden: HiddenRows,
    /// Present only while rows are hidden; with none, every method takes the identity path.
    index: Option<RowIndex>,
    generation: u64,
    replacements: u64,
}

impl DisplayMap {
    pub fn new(tab_size: u32) -> Self {
        Self {
            tab_size: tab_size.clamp(1, MAX_TAB_SIZE),
            hidden: HiddenRows::default(),
            index: None,
            generation: 0,
            replacements: 0,
        }
    }

    pub fn tab_size(&self) -> u32 {
        self.tab_size
    }

    pub fn set_tab_size(&mut self, tab_size: u32) {
        self.tab_size = tab_size.clamp(1, MAX_TAB_SIZE);
    }

    /// The index, when it describes `rope` (a caller that forgot `lines_replaced` gets the
    /// identity mapping instead of a panic).
    fn active(&self, rope: &Rope) -> Option<&RowIndex> {
        self.index
            .as_ref()
            .filter(|i| i.len() as usize == rope.len_lines())
    }

    fn last_buffer_row(rope: &Rope) -> u32 {
        rope.len_lines().saturating_sub(1) as u32
    }

    /// Replace the hidden rows (clamped to the text). Returns whether the display changed.
    pub fn set_hidden(&mut self, rope: &Rope, hidden: Vec<Range<u32>>) -> bool {
        let mut hidden = HiddenRows::new(hidden);
        hidden.clamp_to(rope.len_lines() as u32);
        if hidden == self.hidden {
            return false;
        }
        self.hidden = hidden;
        self.rebuild_index(rope);
        self.generation += 1;
        true
    }

    fn rebuild_index(&mut self, rope: &Rope) {
        self.index = (!self.hidden.is_empty()).then(|| {
            let mut weights = vec![1u32; rope.len_lines()];
            for r in self.hidden.ranges() {
                weights[r.start as usize..r.end as usize].fill(0);
            }
            RowIndex::build(weights)
        });
    }

    pub fn hidden(&self) -> &[Range<u32>] {
        self.hidden.ranges()
    }

    pub fn is_hidden(&self, buffer_row: u32) -> bool {
        self.hidden.contains(buffer_row)
    }

    /// Bumped whenever the mapping between display rows and buffer rows changes; caches key on
    /// it.
    /// How often [`DisplayMap::lines_replaced`] ran (tests check it runs once per change).
    pub fn replacements(&self) -> u64 {
        self.replacements
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Rows `first..first + old_len` of the previous text are now `first..first + new_len`.
    /// Called by `Editor::sync_changes` before it recomputes the folds.
    pub fn lines_replaced(&mut self, rope: &Rope, first: u32, old_len: u32, new_len: u32) {
        self.replacements += 1;
        if self.hidden.is_empty() {
            return;
        }
        let before = self.hidden.clone();
        self.hidden.shift(first, old_len, new_len);
        self.hidden.clamp_to(rope.len_lines() as u32);
        self.rebuild_index(rope);
        if self.hidden != before || old_len != new_len {
            self.generation += 1;
        }
    }

    pub fn row_count(&self, rope: &Rope) -> u32 {
        match self.active(rope) {
            Some(index) => index.total().max(1),
            None => rope.len_lines() as u32,
        }
    }

    /// The buffer row shown on display row `display_row` (clamped to the last).
    pub fn buffer_row_of(&self, rope: &Rope, display_row: u32) -> u32 {
        match self.active(rope) {
            Some(index) => {
                let row = display_row.min(index.total().saturating_sub(1));
                index
                    .find(row)
                    .map_or(Self::last_buffer_row(rope), |(buffer_row, _)| buffer_row)
            }
            None => display_row.min(Self::last_buffer_row(rope)),
        }
    }

    /// The display row where buffer row `buffer_row` starts; a hidden row answers with the
    /// display row of the visible row above it (its fold header).
    pub fn first_row_of(&self, rope: &Rope, buffer_row: u32) -> u32 {
        let buffer_row = buffer_row.min(Self::last_buffer_row(rope));
        match self.active(rope) {
            Some(index) => {
                let before = index.prefix(buffer_row);
                if self.hidden.contains(buffer_row) {
                    before.saturating_sub(1)
                } else {
                    before
                }
            }
            None => buffer_row,
        }
    }

    /// The visible buffer row at or above `buffer_row`.
    fn visible_at_or_above(&self, rope: &Rope, buffer_row: u32) -> u32 {
        match self
            .active(rope)
            .and_then(|_| self.hidden.range_containing(buffer_row))
        {
            Some(range) => range.start - 1,
            None => buffer_row,
        }
    }

    /// The displayed buffer row after `buffer_row`.
    fn next_visible(&self, rope: &Rope, buffer_row: u32) -> u32 {
        let next = buffer_row + 1;
        match self
            .active(rope)
            .and_then(|_| self.hidden.range_containing(next))
        {
            Some(range) => range.end,
            None => next,
        }
    }

    fn advance(&self, column: u32, c: char) -> u32 {
        if c == '\t' {
            column + self.tab_size - column % self.tab_size
        } else {
            column + 1
        }
    }

    /// The display point of a buffer offset. An offset inside a char or a `\r\n` pair is
    /// clipped left first. An offset on a hidden row maps to the end of the visible row above.
    pub fn to_display(&self, rope: &Rope, offset: usize) -> DisplayPoint {
        let p = rope.offset_to_point(rope.clip(offset, Bias::Left));
        let buffer_row = p.row as u32;
        let visible = self.visible_at_or_above(rope, buffer_row);
        let line = rope.line_text(visible as usize);
        let col = if visible == buffer_row {
            p.col.min(line.len())
        } else {
            line.len()
        };
        let column = line[..col].chars().fold(0, |c, ch| self.advance(c, ch));
        DisplayPoint::new(self.first_row_of(rope, visible), column)
    }

    /// The buffer offset at a display point. A column inside a tab resolves to the tab's
    /// start (`Left`) or end (`Right`); a column past the end resolves to the line end; a row
    /// past the end resolves to the last row.
    pub fn to_buffer(&self, rope: &Rope, point: DisplayPoint, bias: Bias) -> usize {
        let row = self.buffer_row_of(rope, point.row) as usize;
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
        let start = rope.line_to_byte(self.buffer_row_of(rope, rows.start) as usize);
        let end_line = rope.line_range(self.buffer_row_of(rope, last - 1) as usize);
        start..end_line.start + render_len(rope, end_line).0
    }

    /// Byte range the first `columns` visual columns of `rows` cover, for fetching their
    /// highlights.
    pub fn column_range(&self, rope: &Rope, rows: Range<u32>, columns: u32) -> Range<usize> {
        let last = rows.end.min(self.row_count(rope));
        if rows.start >= last {
            return 0..0;
        }
        let start = rope.line_to_byte(self.buffer_row_of(rope, rows.start) as usize);
        let end_line = rope.line_range(self.buffer_row_of(rope, last - 1) as usize);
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
        let mut buffer_row = self.buffer_row_of(rope, rows.start);
        (rows.start..end.max(rows.start))
            .map(|_| {
                let row = buffer_row;
                buffer_row = self.next_visible(rope, row);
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
        self.lines_with(rope, rows, highlights, &[])
    }

    /// Like [`DisplayMap::lines`], with text injected into the rows. `injections` are sorted by
    /// offset; their offsets are clamped to the line and to char boundaries.
    pub fn lines_with(
        &self,
        rope: &Rope,
        rows: Range<u32>,
        highlights: &[(Range<usize>, HighlightId)],
        injections: &[Injection],
    ) -> Vec<DisplayLine> {
        let end = rows.end.min(self.row_count(rope));
        let mut span_ix = 0;
        let mut buffer_row = self.buffer_row_of(rope, rows.start);
        (rows.start..end.max(rows.start))
            .map(|row| {
                let line = self.line(rope, row, buffer_row, highlights, &mut span_ix, injections);
                buffer_row = self.next_visible(rope, buffer_row);
                line
            })
            .collect()
    }

    fn line(
        &self,
        rope: &Rope,
        row: u32,
        buffer_row: u32,
        spans: &[(Range<usize>, HighlightId)],
        span_ix: &mut usize,
        injections: &[Injection],
    ) -> DisplayLine {
        let range = rope.line_range(buffer_row as usize);
        let (end, truncated) = render_len(rope, range.clone());
        let line = rope.slice(range.start..range.start + end);
        let mut injections = row_injections(rope, buffer_row, range.start, injections).iter();
        let mut pending = injections.next();
        let mut group: SmallVec<[&Injection; 2]> = SmallVec::new();
        let mut text = String::with_capacity(end);
        let mut chunks: SmallVec<[Chunk; 8]> = SmallVec::new();
        let mut substs: SmallVec<[Subst; 4]> = SmallVec::new();
        let mut injected: SmallVec<[InjectedSpan; 1]> = SmallVec::new();
        let mut column = 0;
        // The chunk after injected text starts afresh, whatever its highlight.
        let mut after_injection = false;
        for (i, ch) in line.char_indices() {
            let abs = range.start + i;
            // Injections attached before this char: those inside the char snap to its start.
            while let Some(inj) = pending.filter(|inj| inj.offset < abs + ch.len_utf8()) {
                group.push(inj);
                pending = injections.next();
            }
            if !group.is_empty() {
                push_injections(&mut text, &mut chunks, &mut injected, &mut group, i);
                after_injection = true;
            }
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
                Some(c)
                    if !after_injection && c.highlight == highlight && c.range.end == text_col =>
                {
                    c.range.end = text.len()
                }
                _ => chunks.push(Chunk {
                    range: text_col..text.len(),
                    highlight,
                }),
            }
            after_injection = false;
        }
        // The rest sit at the end of the rendered text; past a cut line's rendered prefix they
        // are dropped.
        while let Some(inj) = pending {
            if !truncated || inj.offset <= range.start + end {
                group.push(inj);
            }
            pending = injections.next();
        }
        if !group.is_empty() {
            push_injections(&mut text, &mut chunks, &mut injected, &mut group, end);
        }
        DisplayLine {
            row,
            buffer_row: Some(buffer_row),
            buffer_start: range.start,
            buffer_len: end,
            text,
            chunks,
            truncated,
            injected,
            substs,
        }
    }
}

/// The injections attached to buffer row `buffer_row` (offsets from its start up to the next
/// row's; every later offset on the last row).
fn row_injections<'a>(
    rope: &Rope,
    buffer_row: u32,
    start: usize,
    injections: &'a [Injection],
) -> &'a [Injection] {
    if injections.is_empty() {
        return injections;
    }
    let first = injections.partition_point(|i| i.offset < start);
    let row = buffer_row as usize;
    let last = if row + 1 < rope.len_lines() {
        let next = rope.line_to_byte(row + 1);
        injections.partition_point(|i| i.offset < next)
    } else {
        injections.len()
    };
    &injections[first..last.max(first)]
}

/// Append the injections of one position to the row: `After` ones, then `Before` ones, each
/// in the order given, every one as a chunk of its own with no highlight.
fn push_injections(
    text: &mut String,
    chunks: &mut SmallVec<[Chunk; 8]>,
    injected: &mut SmallVec<[InjectedSpan; 1]>,
    group: &mut SmallVec<[&Injection; 2]>,
    buffer_col: usize,
) {
    for side in [InjectSide::After, InjectSide::Before] {
        for inj in group.iter().filter(|i| i.side == side) {
            let start = text.len();
            text.push_str(&inj.text);
            if text.len() == start {
                continue;
            }
            chunks.push(Chunk {
                range: start..text.len(),
                highlight: None,
            });
            injected.push(InjectedSpan {
                text_range: start..text.len(),
                buffer_col,
                side,
                style: inj.style,
                id: inj.id,
            });
        }
    }
    group.clear();
}
