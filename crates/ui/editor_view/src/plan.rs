//! One frame of the editor as plain data (no gpui types), so layout is snapshot-tested
//! headlessly. Coordinates are pixels relative to the element's top-left corner.
use nv_display::DisplayLine;
use nv_editor::Editor;
use nv_syntax::HighlightId;
use std::{fmt::Write as _, ops::Range};

/// VS Code's glyph margin, left of the line numbers.
pub const GLYPH_MARGIN: f32 = 18.0;
/// Space between the line numbers and the text (VS Code line decorations + folding).
pub const LINE_DECORATIONS: f32 = 26.0;
/// VS Code `editor.lineNumbersMinChars`.
pub const MIN_NUMBER_CHARS: usize = 5;
/// VS Code `editor.scrollbar.verticalScrollbarSize`.
pub const SCROLLBAR_WIDTH: f32 = 14.0;
/// VS Code's minimum scrollbar slider size.
pub const MIN_THUMB: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub line_height: f32,
    /// Advance of the digit "0" (line numbers and the end-of-line selection sliver).
    pub digit_width: f32,
    pub width: f32,
    pub height: f32,
    pub cursor_width: f32,
}

impl Metrics {
    /// Right edge of the line numbers.
    pub fn number_right(&self, total_rows: u32) -> f32 {
        let digits = total_rows.max(1).to_string().len().max(MIN_NUMBER_CHARS);
        GLYPH_MARGIN + digits as f32 * self.digit_width
    }

    /// Where text starts: the gutter width.
    pub fn text_x(&self, total_rows: u32) -> f32 {
        self.number_right(total_rows) + LINE_DECORATIONS
    }

    /// Rows that fit entirely (page moves, reveal).
    pub fn full_rows(&self) -> u32 {
        ((self.height / self.line_height).floor() as u32).max(1)
    }
}

/// Rows touched by the viewport at `scroll_row` (partially visible ones included).
pub fn visible_rows(scroll_row: f32, m: &Metrics, total_rows: u32) -> Range<u32> {
    let first = (scroll_row.max(0.0).floor() as u32).min(total_rows);
    let count = (m.height / m.line_height).ceil() as u32 + 1;
    first..(first + count).min(total_rows)
}

/// x of a text index in a shaped line, from the line's start.
pub trait LineMeasure {
    fn x_for_index(&self, line: &DisplayLine, text_ix: usize) -> f32;
}

/// A fixed advance per char, like the gpui test platform's text system.
pub struct MonoMeasure(pub f32);

impl LineMeasure for MonoMeasure {
    fn x_for_index(&self, line: &DisplayLine, text_ix: usize) -> f32 {
        let ix = text_ix.min(line.text.len());
        line.text[..ix].chars().count() as f32 * self.0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewState {
    pub focused: bool,
    /// Blink phase; cursors are drawn only when focused and visible.
    pub cursor_visible: bool,
    /// IME marked text, buffer bytes.
    pub marked: Option<Range<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectKind {
    CurrentLine,
    Selection,
    Cursor,
    ScrollbarThumb,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub kind: RectKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A run of a row's text with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub len: usize,
    pub highlight: Option<HighlightId>,
    /// Marked (IME) text is underlined.
    pub underline: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedRow {
    pub row: u32,
    pub y: f32,
    /// 1-based line number; `None` for rows that are not buffer lines.
    pub number: Option<u32>,
    /// A cursor is on this row (active line number colour).
    pub active: bool,
    pub text: String,
    pub runs: Vec<Run>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPlan {
    pub rows: Vec<PlannedRow>,
    /// Paint order: current-line highlights, selections, cursors, scrollbar thumb.
    pub rects: Vec<Rect>,
    pub number_right: f32,
    pub text_x: f32,
}

/// Marked text inside `line`, as text indices.
pub fn marked_in_line(line: &DisplayLine, marked: Option<&Range<usize>>) -> Option<Range<usize>> {
    let m = marked?;
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    if m.end <= start || m.start >= end {
        return None;
    }
    let a = line.text_index(m.start.max(start) - start);
    let b = line.text_index(m.end.min(end) - start);
    (a < b).then_some(a..b)
}

/// Style runs covering all of `line.text`: highlight chunks, gaps unstyled, split around
/// the marked range.
pub fn runs_for(line: &DisplayLine, marked: Option<Range<usize>>) -> Vec<Run> {
    let mut spans: Vec<(Range<usize>, Option<HighlightId>)> = Vec::new();
    let mut at = 0;
    for c in &line.chunks {
        if c.range.start > at {
            spans.push((at..c.range.start, None));
        }
        if c.range.end > c.range.start.max(at) {
            spans.push((c.range.start.max(at)..c.range.end, c.highlight));
        }
        at = at.max(c.range.end);
    }
    if at < line.text.len() {
        spans.push((at..line.text.len(), None));
    }
    let mut runs = Vec::new();
    for (r, highlight) in spans {
        let cuts = match &marked {
            Some(m) => vec![
                r.start,
                m.start.clamp(r.start, r.end),
                m.end.clamp(r.start, r.end),
                r.end,
            ],
            None => vec![r.start, r.end],
        };
        for w in cuts.windows(2) {
            if w[1] > w[0] {
                let underline = marked
                    .as_ref()
                    .is_some_and(|m| w[0] >= m.start && w[1] <= m.end);
                runs.push(Run {
                    len: w[1] - w[0],
                    highlight,
                    underline,
                });
            }
        }
    }
    runs
}

/// Lay out one frame. `lines` are the display rows from `visible_rows` (as
/// `Editor::display_lines` returns them) and `measure` knows their shaped widths.
pub fn build_plan(
    editor: &Editor,
    lines: &[DisplayLine],
    m: &Metrics,
    measure: &dyn LineMeasure,
    state: &ViewState,
) -> RenderPlan {
    let total = editor.display_row_count();
    let number_right = m.number_right(total);
    let text_x = m.text_x(total);
    let scroll = editor.scroll_row();
    let y_of = |row: u32| (row as f32 - scroll) * m.line_height;
    let sels = editor.selections().ranges();

    let line_of = |offset: usize| {
        lines.iter().find(|l| {
            offset >= l.buffer_start && offset <= l.buffer_start + line_full_len(editor, l)
        })
    };
    let head_rows: Vec<u32> = sels
        .iter()
        .map(|s| editor.display_point(s.head).row)
        .collect();

    let rows: Vec<PlannedRow> = lines
        .iter()
        .map(|l| PlannedRow {
            row: l.row,
            y: y_of(l.row),
            number: l.buffer_row.map(|r| r + 1),
            active: head_rows.contains(&l.row),
            text: l.text.clone(),
            runs: runs_for(l, marked_in_line(l, state.marked.as_ref())),
        })
        .collect();

    let mut rects = Vec::new();
    // Current line: rows of empty selections (VS Code hides it on rows with a selection).
    let mut highlighted: Vec<u32> = Vec::new();
    for s in sels.iter().filter(|s| s.is_empty()) {
        let row = editor.display_point(s.head).row;
        if highlighted.contains(&row) || !lines.iter().any(|l| l.row == row) {
            continue;
        }
        highlighted.push(row);
        rects.push(Rect {
            kind: RectKind::CurrentLine,
            x: text_x,
            y: y_of(row),
            w: (m.width - text_x).max(0.0),
            h: m.line_height,
        });
    }
    // Selections, clipped to each visible row; a selected line break adds a sliver.
    for s in sels.iter().filter(|s| !s.is_empty()) {
        for l in lines {
            let start = l.buffer_start;
            let end = start + line_full_len(editor, l);
            if s.end() < start || s.start() > end || (s.end() == start && s.start() < start) {
                continue;
            }
            let a = s.start().max(start) - start;
            let b = s.end().min(end) - start;
            let x0 = measure.x_for_index(l, l.text_index(a));
            let mut x1 = measure.x_for_index(l, l.text_index(b));
            if s.end() > end {
                x1 += m.digit_width;
            }
            if x1 > x0 {
                rects.push(Rect {
                    kind: RectKind::Selection,
                    x: text_x + x0,
                    y: y_of(l.row),
                    w: x1 - x0,
                    h: m.line_height,
                });
            }
        }
    }
    if state.focused && state.cursor_visible {
        for s in sels {
            let Some(l) = line_of(s.head) else { continue };
            let x = measure.x_for_index(l, l.text_index(s.head - l.buffer_start));
            rects.push(Rect {
                kind: RectKind::Cursor,
                x: text_x + x,
                y: y_of(l.row),
                w: m.cursor_width,
                h: m.line_height,
            });
        }
    }
    // Scrollbar: content is every row plus a viewport below the last (scrollBeyondLastLine).
    let content = total.saturating_sub(1) as f32 * m.line_height + m.height;
    if content > m.height && m.height > 0.0 {
        let thumb = (m.height * m.height / content).max(MIN_THUMB).min(m.height);
        let max_scroll = content - m.height;
        let y = (scroll * m.line_height / max_scroll).clamp(0.0, 1.0) * (m.height - thumb);
        rects.push(Rect {
            kind: RectKind::ScrollbarThumb,
            x: m.width - SCROLLBAR_WIDTH,
            y,
            w: SCROLLBAR_WIDTH,
            h: thumb,
        });
    }
    RenderPlan {
        rows,
        rects,
        number_right,
        text_x,
    }
}

/// Byte length of the whole buffer line behind `l` (not just its rendered part).
fn line_full_len(editor: &Editor, l: &DisplayLine) -> usize {
    match l.buffer_row {
        Some(r) => editor.rope().line_range(r as usize).len(),
        None => l.buffer_len,
    }
}

impl RenderPlan {
    /// Stable text form for snapshot tests.
    pub fn snapshot(&self) -> String {
        let mut out = format!(
            "text_x={:.1} numbers_right={:.1}\n",
            self.text_x, self.number_right
        );
        for r in &self.rows {
            let runs: Vec<String> = r
                .runs
                .iter()
                .map(|run| {
                    format!(
                        "{}:{}{}",
                        run.len,
                        run.highlight.map(|h| h.name()).unwrap_or("-"),
                        if run.underline { "_" } else { "" }
                    )
                })
                .collect();
            let _ = writeln!(
                out,
                "row {} y={:.1} n={}{} {:?} [{}]",
                r.row,
                r.y,
                r.number
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "-".into()),
                if r.active { "*" } else { "" },
                r.text,
                runs.join(" ")
            );
        }
        for q in &self.rects {
            let _ = writeln!(
                out,
                "{:?} x={:.1} y={:.1} w={:.1} h={:.1}",
                q.kind, q.x, q.y, q.w, q.h
            );
        }
        out
    }
}
