//! Buffer ↔ display coordinates and the rows the editor view paints.
//!
//! Tab expansion, hidden (folded) rows and soft wrap. `DisplayMap` is the only type the editor
//! and the view talk to: block rows slot in as a further layer inside it without changing this
//! API, which is why callers must never assume display row == buffer row.
mod fold;
mod inject;
mod rows;
pub mod wrap;

pub use fold::HiddenRows;
pub use inject::{InjectSide, InjectStyle, InjectedSpan, Injection, InlayKind};
use nv_syntax::HighlightId;
use nv_text::{Affinity, Bias, Rope};
use rows::RowIndex;
use smallvec::SmallVec;
use std::ops::Range;
pub use wrap::{
    BREAK_AFTER, BREAK_BEFORE, FULLWIDTH_COLUMNS, LineBreaks, WordBreak, WrapIndent, WrapSpec,
    can_break, char_class, char_columns, compute_breaks, is_fullwidth, wrap_indent_columns,
};

/// VS Code's `editor.stopRenderingLineAfter` default, in UTF-16 code units like VS Code:
/// longer lines are cut for painting (at the char boundary at or before the limit).
pub const MAX_RENDER_LINE_UTF16: usize = 10_000;

/// VS Code's `editor.tabSize` maximum; tab sizes are clamped to `1..=MAX_TAB_SIZE`.
pub const MAX_TAB_SIZE: u32 = 100;

/// A display position. `column` is a visual column in the drawn row: one per char, tabs to the
/// next stop. A wrapped continuation row starts at its wrap indent, and its tab stops are
/// those of the whole line (they start at the break's visible column, as in the bundle), so
/// a tab there can be narrower than the tab size.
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
/// Control Pictures symbol (U+2400 block) or, for the bidirectional controls, as `[U+XXXX]`
/// (VS Code's `renderControlCharacters`), and U+2028, U+2029, U+0085 and U+FEFF as U+FFFD
/// (VS Code's `viewLineRenderer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Subst {
    buffer_col: usize,
    buffer_len: usize,
    text_col: usize,
    text_len: usize,
    /// Painted with VS Code's `mtkcontrol` class: a picture or a `[U+XXXX]` form.
    control: bool,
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
    /// 0 for the first row of a buffer line, then 1, 2, ... for its wrapped rows.
    pub wrap_index: u32,
    /// Columns of blank prefix: `text[..indent]` are that many spaces, not buffer text.
    pub indent: u32,
    /// Another row of the same buffer line follows (`getViewLineContinuesWithWrappedLine`).
    pub continues: bool,
    substs: SmallVec<[Subst; 4]>,
}

impl DisplayLine {
    /// Text ranges painted with the `mtkcontrol` class: the pictures and the `[U+XXXX]` forms.
    pub fn control_spans(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.substs
            .iter()
            .filter(|s| s.control)
            .map(|s| s.text_col..s.text_col + s.text_len)
    }

    /// Index into `text` for a byte column of the buffer line. Past the rendered part →
    /// `text.len()`. A column inside a char maps to that char's start. Where text is injected
    /// the caret goes after the last `Before` injection at the column, else before the first
    /// `After` one.
    pub fn text_index(&self, buffer_col: usize) -> usize {
        let col = buffer_col.min(self.buffer_len);
        let mut first_after = None;
        let mut last_before = None;
        let mut injected_before = self.indent as usize;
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
        // The wrap indent is blank prefix: the row's first char.
        if text_ix <= self.indent as usize {
            return 0;
        }
        let mut delta = self.indent as isize;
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

/// Columns of `[U+XXXX]`.
const CONTROL_FORM_COLUMNS: u32 = 8;

/// What a non-tab char is painted as when it is not painted as itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Painted {
    /// One char.
    Char(char),
    /// `[U+XXXX]`, eight columns.
    Hex(char),
}

impl Painted {
    fn push(self, text: &mut String) {
        match self {
            Painted::Char(c) => text.push(c),
            Painted::Hex(c) => {
                use std::fmt::Write;
                let _ = write!(text, "[U+{:04X}]", c as u32);
            }
        }
    }
}

/// `yHo`: the characters VS Code draws as a picture or `[U+XXXX]` with `renderControlCharacters`
/// (a tab is not one).
fn is_control_char(c: char) -> bool {
    matches!(c as u32, 0..=8 | 10..=31 | 127 | 0x202a..=0x202e | 0x2066..=0x2069 | 0x200e | 0x200f | 0x61c)
}

/// Format, joiner, separator and selector characters that are invisible in a drawn string.
/// Kept apart from `is_control_char` so the editor's own line rendering does not change.
fn is_invisible_format_char(c: char) -> bool {
    matches!(
        c as u32,
        0x00ad
            | 0x115f
            | 0x1160
            | 0x180e
            | 0x200b..=0x200d
            | 0x2060..=0x2064
            | 0x206a..=0x206f
            | 0x3164
            | 0xfe00..=0xfe0f
            | 0xffa0
            | 0xfff9..=0xfffb
            | 0xe0000..=0xe007f
            | 0xe0100..=0xe01ef
    )
}

/// Control, bidirectional and line-separator characters of untrusted text drawn visibly, for
/// text outside the editor (confirmation prompts, tool arguments). `\r` and, when `multiline`
/// is false, `\n` are drawn as their control pictures so text cannot hide on an overwritten
/// or extra line. Zero-width/format characters become `[U+XXXX]`; runs of more than 8 spaces
/// become `[N spaces]`, and with `multiline` runs of 3+ newlines leave one visible
/// `[N blank lines]` line so the rest cannot be pushed out of sight.
pub fn visible_controls(text: &str, multiline: bool) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' => {
                let mut n = 1usize;
                while chars.next_if_eq(&' ').is_some() {
                    n += 1;
                }
                if n > 8 {
                    let _ = write!(out, "[{n} spaces]");
                } else {
                    out.extend(std::iter::repeat_n(' ', n));
                }
            }
            '\n' if multiline => {
                let mut n = 1usize;
                while chars.next_if_eq(&'\n').is_some() {
                    n += 1;
                }
                if n >= 3 {
                    let _ = write!(out, "\n[{} blank lines]\n", n - 1);
                } else {
                    out.extend(std::iter::repeat_n('\n', n));
                }
            }
            '\n' => out.push('\u{240a}'),
            '\u{feff}' | '\u{2028}' | '\u{2029}' | '\u{85}' => {
                let _ = write!(out, "[U+{:04X}]", c as u32);
            }
            _ if is_control_char(c) || matches!(c as u32, 0x80..=0x9f) => match c as u32 {
                0..=31 => {
                    if let Some(pic) = char::from_u32(0x2400 + c as u32) {
                        out.push(pic);
                    }
                }
                127 => out.push('\u{2421}'),
                _ => {
                    let _ = write!(out, "[U+{:04X}]", c as u32);
                }
            },
            _ if is_invisible_format_char(c) => {
                let _ = write!(out, "[U+{:04X}]", c as u32);
            }
            _ => out.push(c),
        }
    }
    out
}

/// What a non-tab char is painted as when it is not painted as itself, and whether that is
/// a control form (the `mtkcontrol` class). The always-replaced four come first; with the
/// option off only NUL is replaced (`&#00;`, shown as U+FFFD).
fn substitute(c: char, render_control: bool) -> Option<(Painted, bool)> {
    match c {
        '\u{feff}' | '\u{2028}' | '\u{2029}' | '\u{85}' => {
            return Some((Painted::Char('\u{fffd}'), false));
        }
        '\u{0}' if !render_control => return Some((Painted::Char('\u{fffd}'), false)),
        _ => {}
    }
    if !render_control || !is_control_char(c) {
        return None;
    }
    Some(match c as u32 {
        0..=31 => (Painted::Char(char::from_u32(0x2400 + c as u32)?), true),
        127 => (Painted::Char('\u{2421}'), true),
        _ => (Painted::Hex(c), true),
    })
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

/// The wrapped lines: `lines[buffer_row]` is `None` for a line that fits.
#[derive(Clone, Debug)]
struct WrapState {
    spec: WrapSpec,
    lines: Vec<Option<Box<LineBreaks>>>,
    /// How many lines have breaks.
    broken: usize,
}

impl WrapState {
    fn weight(&self, buffer_row: usize) -> u32 {
        1 + self
            .lines
            .get(buffer_row)
            .and_then(|l| l.as_deref())
            .map_or(0, |b| b.offsets.len() as u32)
    }
}

#[derive(Clone, Debug)]
pub struct DisplayMap {
    tab_size: u32,
    hidden: HiddenRows,
    wrap: Option<WrapState>,
    /// Present only while rows are hidden or wrapped; with neither, every method takes the
    /// identity path.
    index: Option<RowIndex>,
    generation: u64,
    /// `editor.renderControlCharacters`.
    render_control: bool,
    replacements: u64,
    lines_wrapped: u64,
    line_texts_read: u64,
    index_builds: u64,
}

impl DisplayMap {
    pub fn new(tab_size: u32) -> Self {
        Self {
            tab_size: tab_size.clamp(1, MAX_TAB_SIZE),
            hidden: HiddenRows::default(),
            wrap: None,
            index: None,
            generation: 0,
            render_control: true,
            replacements: 0,
            lines_wrapped: 0,
            line_texts_read: 0,
            index_builds: 0,
        }
    }

    pub fn tab_size(&self) -> u32 {
        self.tab_size
    }

    /// Changes the tab stops, wrapping again with them when lines are wrapped (the breaks
    /// and the wrap spec never describe another tab size than the map's). Returns whether
    /// anything changed.
    pub fn set_tab_size(&mut self, rope: &Rope, tab_size: u32) -> bool {
        let tab_size = tab_size.clamp(1, MAX_TAB_SIZE);
        if tab_size == self.tab_size {
            return false;
        }
        self.tab_size = tab_size;
        if let Some(spec) = self.wrap() {
            self.wrap = None;
            self.set_wrap(rope, Some(spec));
        }
        self.generation += 1;
        true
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
        self.index_builds += 1;
        let n = rope.len_lines();
        let wrap = self
            .wrap
            .as_ref()
            .filter(|w| w.broken > 0 && w.lines.len() == n);
        self.index = (!self.hidden.is_empty() || wrap.is_some()).then(|| {
            let mut weights = match wrap {
                Some(w) => (0..n).map(|r| w.weight(r)).collect(),
                None => vec![1u32; n],
            };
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

    /// How often [`DisplayMap::lines_replaced`] ran (tests check it runs once per change).
    pub fn replacements(&self) -> u64 {
        self.replacements
    }

    /// `editor.renderControlCharacters`: control characters are drawn as pictures and
    /// `[U+XXXX]`. On by default.
    pub fn render_control_characters(&self) -> bool {
        self.render_control
    }

    /// Change [`DisplayMap::render_control_characters`]; the generation moves only on a change.
    pub fn set_render_control_characters(&mut self, on: bool) {
        if self.render_control != on {
            self.render_control = on;
            self.generation += 1;
        }
    }

    /// Bumped whenever the mapping between display rows and buffer rows changes; caches key on
    /// it.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// How wrapping is set, if it is.
    pub fn wrap(&self) -> Option<WrapSpec> {
        self.wrap.as_ref().map(|w| w.spec)
    }

    /// How many lines the break computer was asked about, ever: a full wrap asks every line,
    /// an edit only the lines it replaced.
    pub fn lines_wrapped(&self) -> u64 {
        self.lines_wrapped
    }

    /// How many line texts the wrap layer built to measure them: a line too short to wrap is
    /// skipped by its byte length alone.
    pub fn line_texts_read(&self) -> u64 {
        self.line_texts_read
    }

    /// How often the whole row index was built again (structural changes), as opposed to
    /// re-weighting single rows.
    pub fn index_builds(&self) -> u64 {
        self.index_builds
    }

    fn compute_line(
        &mut self,
        rope: &Rope,
        row: usize,
        spec: &WrapSpec,
    ) -> Option<Box<LineBreaks>> {
        self.lines_wrapped += 1;
        // A line whose every byte could take the widest char still fits: no text needed.
        let bytes = rope.line_range(row).len() as u64;
        if bytes * u64::from(spec.tab_size.max(wrap::FULLWIDTH_COLUMNS)) <= u64::from(spec.column) {
            return None;
        }
        self.line_texts_read += 1;
        wrap::compute_breaks(&rope.line_text(row), spec).map(Box::new)
    }

    /// Wrap every line at `spec` (`None`: no wrap). The tab size is the map's. Returns whether
    /// anything changed.
    pub fn set_wrap(&mut self, rope: &Rope, spec: Option<WrapSpec>) -> bool {
        let spec = spec.map(|s| WrapSpec {
            tab_size: self.tab_size,
            ..s
        });
        if spec == self.wrap() {
            return false;
        }
        self.wrap = None;
        if let Some(spec) = spec {
            let n = rope.len_lines();
            let mut lines = Vec::with_capacity(n);
            let mut broken = 0;
            for row in 0..n {
                let line = self.compute_line(rope, row, &spec);
                broken += usize::from(line.is_some());
                lines.push(line);
            }
            self.wrap = Some(WrapState {
                spec,
                lines,
                broken,
            });
        }
        self.rebuild_index(rope);
        self.generation += 1;
        true
    }

    /// Rows `first..first + old_len` of the previous text are now `first..first + new_len`.
    /// Called by `Editor::sync_changes` before it recomputes the folds. Only the `new_len` rows
    /// are wrapped again.
    pub fn lines_replaced(&mut self, rope: &Rope, first: u32, old_len: u32, new_len: u32) {
        self.replacements += 1;
        if self.hidden.is_empty() && self.wrap.is_none() {
            return;
        }
        let mut rows_changed = old_len != new_len;
        if let Some(mut wrap) = self.wrap.take() {
            let n = wrap.lines.len();
            let from = (first as usize).min(n);
            let to = from.saturating_add(old_len as usize).min(n);
            let removed: Vec<u32> = (from..to).map(|r| wrap.weight(r)).collect();
            let count = (new_len as usize).min(rope.len_lines().saturating_sub(from));
            let added: Vec<Option<Box<LineBreaks>>> = (from..from + count)
                .map(|row| self.compute_line(rope, row, &wrap.spec))
                .collect();
            wrap.broken -= wrap.lines[from..to].iter().filter(|l| l.is_some()).count();
            wrap.broken += added.iter().filter(|l| l.is_some()).count();
            let added_weights: Vec<u32> = added
                .iter()
                .map(|l| 1 + l.as_deref().map_or(0, |b| b.offsets.len() as u32))
                .collect();
            rows_changed |= removed != added_weights;
            wrap.lines.splice(from..to, added);
            self.wrap = Some(wrap);
            if self
                .wrap
                .as_ref()
                .is_some_and(|w| w.lines.len() != rope.len_lines())
            {
                // The caller's rows do not add up: wrap everything again.
                let spec = self.wrap().expect("wrap is set");
                self.wrap = None;
                self.set_wrap(rope, Some(spec));
                rows_changed = true;
            }
        }
        let before = self.hidden.clone();
        self.hidden.shift(first, old_len, new_len);
        self.hidden.clamp_to(rope.len_lines() as u32);
        let hidden_changed = self.hidden != before;
        if old_len == new_len && !hidden_changed && self.reweigh(rope, first, new_len) {
            // Same rows, same hidden ranges: only the edited rows' weights moved.
        } else {
            self.rebuild_index(rope);
        }
        if hidden_changed || rows_changed {
            self.generation += 1;
        }
    }

    /// Re-weight rows `first..first + count` in the existing index (`RowIndex::set`, O(log n)
    /// each). `false` when there is no index to update or one is needed or no longer needed:
    /// the caller rebuilds.
    fn reweigh(&mut self, rope: &Rope, first: u32, count: u32) -> bool {
        let n = rope.len_lines();
        let broken = self.wrap.as_ref().map_or(0, |w| w.broken);
        let needs_index = !self.hidden.is_empty() || broken > 0;
        let Some(index) = self.index.as_mut().filter(|i| i.len() as usize == n) else {
            return false;
        };
        if !needs_index {
            return false;
        }
        let end = (first as usize).saturating_add(count as usize).min(n);
        for row in first as usize..end {
            let weight = if self.hidden.contains(row as u32) {
                0
            } else {
                self.wrap.as_ref().map_or(1, |w| w.weight(row))
            };
            if index.weight(row as u32) != weight {
                index.set(row as u32, weight);
            }
        }
        true
    }

    pub fn row_count(&self, rope: &Rope) -> u32 {
        match self.active(rope) {
            Some(index) => index.total().max(1),
            None => rope.len_lines() as u32,
        }
    }

    /// The line's breaks, when wrapping describes `rope`.
    fn breaks(&self, rope: &Rope, buffer_row: u32) -> Option<&LineBreaks> {
        self.wrap
            .as_ref()
            .filter(|w| w.lines.len() == rope.len_lines())?
            .lines
            .get(buffer_row as usize)?
            .as_deref()
    }

    /// The buffer row and the wrap index within it of display row `display_row` (clamped to
    /// the last).
    fn locate(&self, rope: &Rope, display_row: u32) -> (u32, u32) {
        match self.active(rope) {
            Some(index) => {
                let row = display_row.min(index.total().saturating_sub(1));
                index.find(row).unwrap_or((Self::last_buffer_row(rope), 0))
            }
            None => (display_row.min(Self::last_buffer_row(rope)), 0),
        }
    }

    /// The bytes of buffer row `buffer_row` that its wrap row `wrap_index` shows (no
    /// newline), the blank columns it starts with, and whether another row of the line
    /// follows.
    fn segment(&self, rope: &Rope, buffer_row: u32, wrap_index: u32) -> (Range<usize>, u32, bool) {
        let range = rope.line_range(buffer_row as usize);
        let Some(b) = self.breaks(rope, buffer_row) else {
            return (range, 0, false);
        };
        let w = wrap_index as usize;
        let start = match w {
            0 => range.start,
            _ => range.start + b.offsets[(w - 1).min(b.offsets.len() - 1)] as usize,
        };
        let end = b
            .offsets
            .get(w)
            .map_or(range.end, |&o| range.start + o as usize);
        (
            start..end,
            if w == 0 { 0 } else { b.indent },
            w < b.offsets.len(),
        )
    }

    /// The row after (`buffer_row`, `wrap_index`), skipping hidden rows.
    fn step(&self, rope: &Rope, buffer_row: u32, wrap_index: u32) -> (u32, u32) {
        match self.breaks(rope, buffer_row) {
            Some(b) if (wrap_index as usize) < b.offsets.len() => (buffer_row, wrap_index + 1),
            _ => (self.next_visible(rope, buffer_row), 0),
        }
    }

    /// The buffer row shown on display row `display_row` (clamped to the last).
    pub fn buffer_row_of(&self, rope: &Rope, display_row: u32) -> u32 {
        self.locate(rope, display_row).0
    }

    /// The buffer bytes shown on display row `row` (clamped to the last), no newline.
    pub fn row_range(&self, rope: &Rope, row: u32) -> Range<usize> {
        let (buffer_row, wrap_index) = self.locate(rope, row);
        self.segment(rope, buffer_row, wrap_index).0
    }

    /// The columns of blank prefix display row `row` starts with (its wrap indent; 0 for a
    /// line's first row), without building the row.
    pub fn row_indent(&self, rope: &Rope, row: u32) -> u32 {
        let (buffer_row, wrap_index) = self.locate(rope, row);
        self.segment(rope, buffer_row, wrap_index).1
    }

    /// The display row where buffer row `buffer_row` starts; a hidden row answers with the
    /// display row of the visible row above it (its fold header), which is the last row of
    /// that line when it wraps.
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

    /// The display rows buffer row `buffer_row` occupies: one plus its wrap breaks, none (an
    /// empty range where it would start) when a fold hides it. Rows past the end give an empty
    /// range at the end.
    pub fn row_span_of(&self, rope: &Rope, buffer_row: u32) -> Range<u32> {
        let last = Self::last_buffer_row(rope);
        if buffer_row > last {
            let end = self.row_count(rope);
            return end..end;
        }
        match self.active(rope) {
            Some(index) => {
                let start = index.prefix(buffer_row);
                let weight = if self.hidden.contains(buffer_row) {
                    0
                } else {
                    1 + self
                        .breaks(rope, buffer_row)
                        .map_or(0, |b| b.offsets.len() as u32)
                };
                start..start + weight
            }
            None => buffer_row..buffer_row + 1,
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

    /// The columns `c` takes when it starts at tab-stop column `at`, as the line renderer
    /// counts them (`ZK`): a tab to the next stop, a fullwidth or astral char two (as the wrap
    /// model counts them, `char_columns`), a control char one (its picture, or the raw char),
    /// a bidirectional control with `renderControlCharacters` eight (`[U+XXXX]`), else one.
    /// The wrap model's own count of a control char below 32 is two (`r0e`, the width of a
    /// full-width char); the bundle keeps the two counts apart, so do we: a row's first tab
    /// stop comes from the break, the chars after it from here.
    fn width_at(&self, at: u32, c: char) -> u32 {
        if c.is_control() && c != '\t' {
            1
        } else if self.render_control && is_control_char(c) {
            CONTROL_FORM_COLUMNS
        } else {
            wrap::char_columns(c, at, self.tab_size)
        }
    }

    /// The tab-stop column a wrap row starts at: its break's visible column in the whole line
    /// (`breakOffsetsVisibleColumn`), 0 for a line's first row. The wrap indent is blank
    /// prefix: it moves x but not the tab stops.
    fn break_col(&self, rope: &Rope, buffer_row: u32, wrap_index: u32) -> u32 {
        match (wrap_index, self.breaks(rope, buffer_row)) {
            (0, _) | (_, None) => 0,
            (w, Some(b)) => b.cols[(w as usize - 1).min(b.cols.len() - 1)],
        }
    }

    /// The x after the chars of `range` when it starts at x `from` and tab-stop column
    /// `tab_from` (see [`DisplayMap::break_col`]). `cells`: fullwidth and astral chars take two
    /// columns (the display's); else one per code point (the status bar's `toStatusbarColumn`).
    fn width_of(
        &self,
        rope: &Rope,
        range: Range<usize>,
        from: u32,
        tab_from: u32,
        cells: bool,
    ) -> u32 {
        let (mut x, mut t) = (from, tab_from);
        for ch in rope.chunks_in(range).flat_map(str::chars) {
            let w = if cells || ch == '\t' {
                self.width_at(t, ch)
            } else {
                1
            };
            x += w;
            t += w;
        }
        x
    }

    /// The display point of a buffer offset. An offset inside a char or a `\r\n` pair is
    /// clipped left first. An offset on a hidden row maps to the end of the visible row above.
    /// On a wrap boundary it is on the row below.
    pub fn to_display(&self, rope: &Rope, offset: usize) -> DisplayPoint {
        self.to_display_with(rope, offset, Affinity::After)
    }

    /// Like [`DisplayMap::to_display`]; an offset exactly on a wrap boundary is at the start
    /// of the next row for `After` and at the end of the previous row for `Before`.
    pub fn to_display_with(&self, rope: &Rope, offset: usize, affinity: Affinity) -> DisplayPoint {
        let p = rope.offset_to_point(rope.clip(offset, Bias::Left));
        let buffer_row = p.row as u32;
        let visible = self.visible_at_or_above(rope, buffer_row);
        let range = rope.line_range(visible as usize);
        let col = if visible == buffer_row {
            p.col.min(range.len())
        } else {
            range.len()
        };
        let (wrap_index, from, indent, tab_from) = match self.breaks(rope, visible) {
            Some(b) => {
                let w = match affinity {
                    Affinity::After => b.offsets.partition_point(|&o| o as usize <= col),
                    Affinity::Before => b.offsets.partition_point(|&o| (o as usize) < col),
                };
                let from = if w == 0 { 0 } else { b.offsets[w - 1] as usize };
                let tab_from = if w == 0 { 0 } else { b.cols[w - 1] };
                (w as u32, from, if w == 0 { 0 } else { b.indent }, tab_from)
            }
            None => (0, 0, 0, 0),
        };
        let column = self.width_of(
            rope,
            range.start + from..range.start + col,
            indent,
            tab_from,
            true,
        );
        DisplayPoint::new(self.first_row_of(rope, visible) + wrap_index, column)
    }

    /// The display row of a buffer offset (`to_display` without the column walk).
    pub fn to_display_row(&self, rope: &Rope, offset: usize) -> u32 {
        let p = rope.offset_to_point(rope.clip(offset, Bias::Left));
        let visible = self.visible_at_or_above(rope, p.row as u32);
        let wrap_index = match self.breaks(rope, visible) {
            Some(b) => {
                let range = rope.line_range(visible as usize);
                let col = if visible == p.row as u32 {
                    p.col.min(range.len())
                } else {
                    range.len()
                };
                b.offsets.partition_point(|&o| o as usize <= col) as u32
            }
            None => 0,
        };
        self.first_row_of(rope, visible) + wrap_index
    }

    /// The visual column of `offset` in its buffer line: tabs to stops, one column per code
    /// point otherwise (VS Code `toStatusbarColumn`), wrapping ignored.
    pub fn buffer_visual_column(&self, rope: &Rope, offset: usize) -> u32 {
        let p = rope.offset_to_point(rope.clip(offset, Bias::Left));
        let range = rope.line_range(p.row);
        self.width_of(
            rope,
            range.start..range.start + p.col.min(range.len()),
            0,
            0,
            false,
        )
    }

    /// The column of `offset` in its buffer line as the display counts it: tabs to stops,
    /// fullwidth and astral chars two (VS Code `visibleColumnFromColumn`, what Go to Line and
    /// the Tab key use), wrapping ignored.
    pub fn buffer_cell_column(&self, rope: &Rope, offset: usize) -> u32 {
        let p = rope.offset_to_point(rope.clip(offset, Bias::Left));
        let range = rope.line_range(p.row);
        self.width_of(
            rope,
            range.start..range.start + p.col.min(range.len()),
            0,
            0,
            true,
        )
    }

    /// The offset on buffer row `buffer_row` (clamped) at visual column `column` of the whole
    /// line. A column inside a tab resolves to the tab's start (`Left`) or end (`Right`); a
    /// column past the end resolves to the line end.
    pub fn offset_at_buffer_column(
        &self,
        rope: &Rope,
        buffer_row: u32,
        column: u32,
        bias: Bias,
    ) -> usize {
        let row = buffer_row.min(Self::last_buffer_row(rope));
        self.offset_in(rope, rope.line_range(row as usize), (0, 0), column, bias)
    }

    /// The offset in `range` (a line or a piece of one) at `column`, with `range` starting at
    /// x and tab-stop column `from` (see [`DisplayMap::break_col`]).
    fn offset_in(
        &self,
        rope: &Rope,
        range: Range<usize>,
        from: (u32, u32),
        column: u32,
        bias: Bias,
    ) -> usize {
        let (mut abs, (mut at, mut tab)) = (range.start, from);
        for ch in rope.chunks_in(range.clone()).flat_map(str::chars) {
            if at >= column {
                return abs;
            }
            let w = self.width_at(tab, ch);
            let next = at + w;
            if next > column {
                return match bias {
                    Bias::Left => abs,
                    Bias::Right => abs + ch.len_utf8(),
                };
            }
            at = next;
            tab += w;
            abs += ch.len_utf8();
        }
        range.end
    }

    /// The buffer offset at a display point. A column inside a tab resolves to the tab's
    /// start (`Left`) or end (`Right`); a column past the end resolves to the row end (for a
    /// wrapped row, the break); a column inside the wrap indent resolves to the row's first
    /// char; a row past the end resolves to the last row.
    pub fn to_buffer(&self, rope: &Rope, point: DisplayPoint, bias: Bias) -> usize {
        let (buffer_row, wrap_index) = self.locate(rope, point.row);
        let (range, indent, _) = self.segment(rope, buffer_row, wrap_index);
        let tab = self.break_col(rope, buffer_row, wrap_index);
        self.offset_in(rope, range, (indent, tab), point.column, bias)
    }

    /// Byte range the rows `rows` render, for fetching highlights once per frame.
    pub fn render_range(&self, rope: &Rope, rows: Range<u32>) -> Range<usize> {
        let last = rows.end.min(self.row_count(rope));
        if rows.start >= last {
            return 0..0;
        }
        let start = self.row_range(rope, rows.start).start;
        let end_row = self.row_range(rope, last - 1);
        start..end_row.start + render_len(rope, end_row).0
    }

    /// Byte range the first `columns` visual columns of `rows` cover, for fetching their
    /// highlights.
    pub fn column_range(&self, rope: &Rope, rows: Range<u32>, columns: u32) -> Range<usize> {
        let last = rows.end.min(self.row_count(rope));
        if rows.start >= last {
            return 0..0;
        }
        let start = self.row_range(rope, rows.start).start;
        let (buffer_row, wrap_index) = self.locate(rope, last - 1);
        let (end_row, indent, _) = self.segment(rope, buffer_row, wrap_index);
        let tab = self.break_col(rope, buffer_row, wrap_index);
        start..self.columns_of(rope, end_row, (indent, tab), columns, |_, _, _| {})
    }

    /// Like [`DisplayMap::render_range`], one range per run of consecutive buffer rows: the
    /// text a fold hides between two visible rows is not part of any range, so highlights and
    /// brackets are read for what is drawn only.
    pub fn render_ranges(&self, rope: &Rope, rows: Range<u32>) -> Vec<Range<usize>> {
        self.run_ranges(rope, rows, |_, range, _| {
            range.start + render_len(rope, range.clone()).0
        })
    }

    /// Like [`DisplayMap::column_range`], one range per run of consecutive buffer rows.
    pub fn column_ranges(&self, rope: &Rope, rows: Range<u32>, columns: u32) -> Vec<Range<usize>> {
        self.run_ranges(rope, rows, |map, range, from| {
            map.columns_of(rope, range, from, columns, |_, _, _| {})
        })
    }

    fn run_ranges(
        &self,
        rope: &Rope,
        rows: Range<u32>,
        end_of: impl Fn(&Self, Range<usize>, (u32, u32)) -> usize,
    ) -> Vec<Range<usize>> {
        let last = rows.end.min(self.row_count(rope));
        let mut runs: Vec<Range<usize>> = Vec::new();
        if rows.start >= last {
            return runs;
        }
        let (mut buffer_row, mut wrap_index) = self.locate(rope, rows.start);
        let mut previous: Option<u32> = None;
        for _ in rows.start..last {
            let (range, indent, _) = self.segment(rope, buffer_row, wrap_index);
            let tab = self.break_col(rope, buffer_row, wrap_index);
            let start = range.start;
            let end = end_of(self, range, (indent, tab)).max(start);
            match runs.last_mut() {
                Some(run) if previous.is_some_and(|p| buffer_row <= p + 1) => run.end = end,
                _ => runs.push(start..end),
            }
            previous = Some(buffer_row);
            (buffer_row, wrap_index) = self.step(rope, buffer_row, wrap_index);
        }
        runs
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
        let (mut buffer_row, mut wrap_index) = self.locate(rope, rows.start);
        (rows.start..end.max(rows.start))
            .map(|_| {
                let (range, indent, _) = self.segment(rope, buffer_row, wrap_index);
                let tab = self.break_col(rope, buffer_row, wrap_index);
                (buffer_row, wrap_index) = self.step(rope, buffer_row, wrap_index);
                let mut runs = ColumnRuns::new();
                self.columns_of(rope, range, (indent, tab), columns, |abs, column, ch| {
                    if ch == '\t'
                        || (substitute(ch, self.render_control).is_none() && ch.is_whitespace())
                    {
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
                });
                runs
            })
            .collect()
    }

    /// For each of `rows` (clamped to the document), a hash of what [`DisplayMap::column_runs`]
    /// reads of it besides the highlights: rows with the same hash paint the same columns.
    pub fn column_texts(&self, rope: &Rope, rows: Range<u32>, columns: u32) -> Vec<u64> {
        use std::hash::{Hash, Hasher};
        let end = rows.end.min(self.row_count(rope));
        let (mut buffer_row, mut wrap_index) = self.locate(rope, rows.start);
        (rows.start..end.max(rows.start))
            .map(|_| {
                let (range, indent, _) = self.segment(rope, buffer_row, wrap_index);
                let tab = self.break_col(rope, buffer_row, wrap_index);
                (buffer_row, wrap_index) = self.step(rope, buffer_row, wrap_index);
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                self.columns_of(rope, range, (indent, tab), columns, |_, column, ch| {
                    (column, ch).hash(&mut hash);
                });
                hash.finish()
            })
            .collect()
    }

    /// Calls `f(byte offset, visual column, char)` for each char of the piece of a line at
    /// `range` (starting at column `from`) that starts before column `columns` (and within the
    /// render limit), and returns the byte offset after the last one.
    fn columns_of(
        &self,
        rope: &Rope,
        range: Range<usize>,
        from: (u32, u32),
        columns: u32,
        mut f: impl FnMut(usize, u32, char),
    ) -> usize {
        let (mut abs, (mut column, mut tab), mut units) = (range.start, from, 0);
        for chunk in rope.chunks_in(range) {
            for ch in chunk.chars() {
                units += ch.len_utf16();
                if column >= columns || units > MAX_RENDER_LINE_UTF16 {
                    return abs;
                }
                f(abs, column, ch);
                let w = self.width_at(tab, ch);
                column += w;
                tab += w;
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
        let (mut buffer_row, mut wrap_index) = self.locate(rope, rows.start);
        (rows.start..end.max(rows.start))
            .map(|row| {
                let line = self.line(
                    rope,
                    row,
                    (buffer_row, wrap_index),
                    highlights,
                    &mut span_ix,
                    injections,
                );
                (buffer_row, wrap_index) = self.step(rope, buffer_row, wrap_index);
                line
            })
            .collect()
    }

    fn line(
        &self,
        rope: &Rope,
        row: u32,
        (buffer_row, wrap_index): (u32, u32),
        spans: &[(Range<usize>, HighlightId)],
        span_ix: &mut usize,
        injections: &[Injection],
    ) -> DisplayLine {
        let (range, indent, continues) = self.segment(rope, buffer_row, wrap_index);
        let (end, truncated) = render_len(rope, range.clone());
        let line = rope.slice(range.start..range.start + end);
        let upto = continues.then_some(range.end);
        let mut injections = row_injections(rope, buffer_row, range.start, upto, injections).iter();
        let mut pending = injections.next();
        let mut group: SmallVec<[&Injection; 2]> = SmallVec::new();
        let mut text = String::with_capacity(end + indent as usize);
        text.extend(std::iter::repeat_n(' ', indent as usize));
        let mut chunks: SmallVec<[Chunk; 8]> = SmallVec::new();
        let mut substs: SmallVec<[Subst; 4]> = SmallVec::new();
        let mut injected: SmallVec<[InjectedSpan; 1]> = SmallVec::new();
        let mut tab = self.break_col(rope, buffer_row, wrap_index);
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
                let width = self.width_at(tab, '\t') as usize;
                text.extend(std::iter::repeat_n(' ', width));
                substs.push(Subst {
                    buffer_col: i,
                    buffer_len: 1,
                    text_col,
                    text_len: width,
                    control: false,
                });
            } else if let Some((painted, control)) = substitute(ch, self.render_control) {
                painted.push(&mut text);
                substs.push(Subst {
                    buffer_col: i,
                    buffer_len: ch.len_utf8(),
                    text_col,
                    text_len: text.len() - text_col,
                    control,
                });
            } else {
                text.push(ch);
            }
            tab += self.width_at(tab, ch);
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
            wrap_index,
            indent,
            continues,
            substs,
        }
    }
}

/// The injections attached to the row of buffer row `buffer_row` that starts at `start`: those
/// from `start` up to `upto` (a wrapped row ends at its break), else up to the next buffer
/// row's start; every later offset on the last row.
fn row_injections<'a>(
    rope: &Rope,
    buffer_row: u32,
    start: usize,
    upto: Option<usize>,
    injections: &'a [Injection],
) -> &'a [Injection] {
    if injections.is_empty() {
        return injections;
    }
    let first = injections.partition_point(|i| i.offset < start);
    let row = buffer_row as usize;
    let last = if let Some(end) = upto {
        injections.partition_point(|i| i.offset < end)
    } else if row + 1 < rope.len_lines() {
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
