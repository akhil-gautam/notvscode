//! One frame of the editor as plain data (no gpui types), so layout is snapshot-tested
//! headlessly. Coordinates are pixels relative to the element's top-left corner.
use crate::minimap::{
    GeometryInput, MinimapDeco, MinimapDecoKind, MinimapGeometry, MinimapOptions, StableFit,
    compute_geometry,
};
use nv_display::{ColumnRun, DisplayLine, InjectStyle, InlayKind};
use nv_editor::folding::FoldSource;
use nv_editor::{
    BracketClass, BracketHighlight, BracketMark, DiagnosticDecoration, Editor, InlineStyle,
    Painted, SelectionHighlightOptions, SemanticToken, Squiggle, ZoneId,
};
use nv_settings::{
    CursorStyle, DisplaySettings, LineNumbers, RenderFinalNewline, RenderLineHighlight,
    ShowFoldingControls, WordWrap,
};
use nv_syntax::HighlightId;
use nv_text::Affinity;
use std::{borrow::Borrow, fmt::Write as _, ops::Range, rc::Rc};

/// VS Code `glyphMarginDecorationLaneCount` with no glyph decorations (`Loe`:
/// `this._glyphMarginDecorationLaneCount=1`); the glyph margin is one line height per lane.
pub const GLYPH_MARGIN_LANES: f32 = 1.0;
/// VS Code `editor.lineDecorationsWidth` (default 10).
pub const LINE_DECORATIONS_WIDTH: f32 = 10.0;
/// VS Code `editor.lineDecorationsWidth` (default 10) plus 16 for the folding controls
/// (`editor.folding` true, `editor.showFoldingControls` "mouseover"):
/// `ce=o.get(74);$&&re&&(ce+=16)`.
pub const LINE_DECORATIONS: f32 = LINE_DECORATIONS_WIDTH + FOLDING_WIDTH;
/// The folding controls' part of [`LINE_DECORATIONS`] (none with `editor.folding` off, as in
/// a diff editor's panes: `_adjustOptionsForSubEditor` sets `folding=!1`).
pub const FOLDING_WIDTH: f32 = 16.0;
/// `.insert-sign, .delete-sign{font-size:11px!important;opacity:.7!important}`.
pub const SIGN_SIZE: f32 = 11.0;
pub const SIGN_OPACITY: f32 = 0.7;
/// `editor.lineNumbersMinChars` in a workbench text editor: the option defaults to 5, but
/// `AbstractTextEditor.getConfigurationOverrides` returns
/// `{overviewRulerLanes:3,lineNumbersMinChars:3,fixedOverflowWidgets:!0,…}`.
pub const MIN_NUMBER_CHARS: usize = 3;
/// VS Code `editor.scrollbar.verticalScrollbarSize`.
pub const SCROLLBAR_WIDTH: f32 = 14.0;
/// VS Code `editor.scrollbar.horizontalScrollbarSize` (the slider is as tall).
pub const HORIZONTAL_SCROLLBAR_HEIGHT: f32 = 12.0;
/// VS Code `editor.scrollBeyondLastColumn`: typical half-width chars of room after the
/// longest line.
pub const SCROLL_BEYOND_LAST_COLUMN: f32 = 4.0;
/// VS Code's minimum scrollbar slider size.
pub const MIN_THUMB: f32 = 20.0;
/// `.monaco-editor .top-left-radius{border-top-left-radius:3px}` (and the other corners):
/// VS Code's `editor.roundedSelection` (default true).
pub const SELECTION_RADIUS: f32 = 3.0;
/// `.modern-ui .monaco-scrollable-element>.scrollbar>.slider{border-radius:
/// var(--vscode-cornerRadius-small)}`, and `cornerRadius.small` is 4px.
pub const SLIDER_RADIUS: f32 = 4.0;
/// `SelectionsOverlay.ROUNDED_PIECE_WIDTH`: the pieces that join a selection's inner corners.
pub const ROUNDED_PIECE_WIDTH: f32 = 10.0;
/// The squiggle images are 3px tall, drawn at the bottom of the decoration's line box.
pub const SQUIGGLE_HEIGHT: f32 = 3.0;

/// The character `editor.wordWrapIndicator` draws at the wrapping column of rows that
/// continue (`_Kt`, U+21A9).
pub const WRAP_INDICATOR: char = '\u{21a9}';

/// Whether `mode` wraps at the viewport's edge (VS Code `isViewportWrapping`): no horizontal
/// scrolling.
pub fn is_viewport_wrapping(mode: WordWrap) -> bool {
    matches!(mode, WordWrap::On | WordWrap::Bounded)
}

/// A quick diff mark's place in the line decorations lane (`.dirty-diff-glyph{margin-left:5px}`)
/// and width (`scm.diffDecorationsGutterWidth`, 3).
pub const QUICK_DIFF_LEFT: f32 = 5.0;
pub const QUICK_DIFF_WIDTH: f32 = 3.0;
/// The deleted mark (`.dirty-diff-deleted:after`): a 4px border-left between 4px transparent
/// top and bottom borders, `bottom:-4px`, so a triangle 4 wide and 8 tall on the line's
/// bottom edge.
pub const QUICK_DIFF_DELETED_WIDTH: f32 = 4.0;
pub const QUICK_DIFF_DELETED_HEIGHT: f32 = 8.0;

/// Minimap rows and chars in CSS pixels at `editor.minimap.scale` 1 on a pixel ratio of 1
/// (`renderCharacters`: 2px lines, 1px chars); the geometry scales them
/// ([`crate::minimap::MinimapGeometry`]).
pub const MINIMAP_LINE_HEIGHT: f32 = 2.0;
pub const MINIMAP_CHAR_WIDTH: f32 = 1.0;
/// `MINIMAP_GUTTER_WIDTH`, at scale 1 and ratio 1.
pub const MINIMAP_GUTTER: f32 = crate::minimap::MINIMAP_GUTTER_PX;

/// Where the minimap sits and what it shows (VS Code `MinimapLayout`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapLayout {
    /// Left edge; with the minimap on the right it ends at the vertical scrollbar.
    pub x: f32,
    pub width: f32,
    /// First display row drawn at the minimap's top.
    pub start_row: u32,
    pub slider_top: f32,
    pub slider_height: f32,
    /// Whether every row (and the scroll-beyond-last-line space) fits: the slider then
    /// moves one row pitch per row instead of across the whole height.
    pub fits: bool,
    pub max_scroll: f32,
    pub geometry: MinimapGeometry,
    /// Slider pixels per scroll pixel when the minimap is as tall as the editor (`fill`,
    /// `fit` and a sampled minimap); 0 otherwise.
    pub slider_ratio: f32,
    /// Minimap lines when the minimap samples the document (0: it does not).
    pub sample_lines: u32,
    /// The display rows of the document the layout was computed for.
    pub total_rows: u32,
    /// The slider shows (`MinimapLayout.create`'s `sliderNeeded`): the document can scroll.
    pub slider_needed: bool,
}

impl MinimapLayout {
    /// VS Code `EditorLayoutInfoComputer` and `MinimapLayout.create`: the minimap takes a
    /// share of the width left of the gutter (`base_text_x` is where the text would start
    /// without a minimap on the left), at most `max_column` chars.
    pub fn new(
        m: &Metrics,
        base_text_x: f32,
        total_rows: u32,
        scroll_row: f32,
        opts: &MinimapOptions,
    ) -> Self {
        Self::with_stable(
            m,
            base_text_x,
            total_rows,
            scroll_row,
            opts,
            StableFit::default(),
        )
    }

    /// [`MinimapLayout::new`] continuing a `fit` layout the previous frame left in
    /// `geometry.stable` (only wrapping viewports use it: see [`StableFit`]).
    pub fn with_stable(
        m: &Metrics,
        base_text_x: f32,
        total_rows: u32,
        scroll_row: f32,
        opts: &MinimapOptions,
        stable: StableFit,
    ) -> Self {
        Self::compute(m, base_text_x, total_rows, scroll_row, opts, stable, false)
    }

    /// [`MinimapLayout::with_stable`] for a viewport that `wrapping` says wraps.
    pub fn compute(
        m: &Metrics,
        base_text_x: f32,
        total_rows: u32,
        scroll_row: f32,
        opts: &MinimapOptions,
        stable: StableFit,
        wrapping: bool,
    ) -> Self {
        let remaining = (m.width - base_text_x).max(0.0);
        let geometry = compute_geometry(
            opts,
            &GeometryInput {
                outer_width: m.width,
                outer_height: m.height,
                line_height: m.line_height,
                typical_char_width: m.digit_width,
                vertical_scrollbar_width: SCROLLBAR_WIDTH,
                view_line_count: total_rows,
                remaining_width: remaining,
                is_viewport_wrapping: wrapping,
            },
            stable,
        );
        let x = geometry.left.max(0.0);
        let pitch = geometry.row_pitch;
        let viewport = m.height / m.line_height;
        let max_scroll = total_rows.saturating_sub(1) as f32;
        if geometry.height_is_editor_height {
            // `MinimapLayout.create`'s first branch: the slider's height is the viewport's
            // share of the scroll height, and it moves over what the slider leaves free.
            let sample_lines = if geometry.sampling {
                crate::minimap::contained_line_count(
                    total_rows,
                    m.height,
                    m.line_height,
                    opts.pixel_ratio,
                )
                .minimap_line_count
            } else {
                0
            };
            let scroll_height = total_rows as f32 * m.line_height + (m.height - m.line_height);
            let slider_height = (m.height * m.height / scroll_height).floor().max(1.0);
            let free = (m.height - slider_height).max(0.0);
            let travel = scroll_height - m.height;
            let slider_ratio = if travel > 0.0 { free / travel } else { 0.0 };
            return Self {
                x,
                width: geometry.width,
                start_row: 0,
                slider_top: scroll_row * m.line_height * slider_ratio,
                slider_height,
                fits: false,
                max_scroll,
                geometry,
                slider_ratio,
                sample_lines,
                total_rows,
                slider_needed: m.height - slider_height > 0.0,
            };
        }
        let slider_height = (viewport * pitch).floor();
        let fits = (total_rows as f32 + viewport - 1.0) * pitch <= m.height;
        let (start_row, slider_top) = if fits {
            (0, scroll_row * pitch)
        } else {
            let max_top = (m.height - slider_height).max(0.0);
            let top = if max_scroll > 0.0 {
                scroll_row / max_scroll * max_top
            } else {
                0.0
            };
            let start = (scroll_row - top / pitch).floor().max(0.0) as u32;
            (start, top)
        };
        Self {
            x,
            width: geometry.width,
            start_row,
            slider_top,
            slider_height,
            fits,
            max_scroll,
            geometry,
            slider_ratio: 0.0,
            sample_lines: 0,
            total_rows,
            slider_needed: !fits || (total_rows >= 3 && m.height > slider_height),
        }
    }

    /// Display rows the minimap draws (minimap rows while it samples).
    pub fn rows(&self, m: &Metrics, total_rows: u32) -> Range<u32> {
        if self.geometry.sampling {
            return 0..self.sample_lines;
        }
        if self.geometry.height_is_editor_height {
            let fit = self.geometry.canvas_height / self.geometry.device_line_height.max(1);
            return 0..total_rows.min(fit);
        }
        let count = (m.height / self.geometry.row_pitch).ceil() as u32 + 1;
        self.start_row.min(total_rows)..(self.start_row + count).min(total_rows)
    }

    /// The scroll row that puts the slider's top at `top` (dragging the slider).
    pub fn scroll_for_slider_top(&self, m: &Metrics, top: f32) -> f32 {
        let row = if self.geometry.height_is_editor_height {
            if self.slider_ratio > 0.0 {
                top / self.slider_ratio / m.line_height
            } else {
                0.0
            }
        } else if self.fits {
            top / self.geometry.row_pitch
        } else {
            let max_top = (m.height - self.slider_height).max(0.0);
            if max_top > 0.0 {
                top / max_top * self.max_scroll
            } else {
                0.0
            }
        };
        row.clamp(0.0, self.max_scroll)
    }

    /// The display row drawn at minimap-relative `y`.
    pub fn row_at(&self, y: f32) -> f32 {
        self.start_row as f32 + (y / self.geometry.row_pitch).max(0.0)
    }

    /// The display row (0-based) a minimap row shows: the row itself unless the minimap
    /// samples the document.
    pub fn display_row(&self, minimap_row: u32, total_rows: u32) -> u32 {
        if !self.geometry.sampling || self.sample_lines == 0 {
            return minimap_row;
        }
        let k = minimap_row.min(self.sample_lines - 1);
        crate::minimap::sampled_line(k, total_rows, self.sample_lines).saturating_sub(1)
    }
}

impl MinimapLayout {
    /// The minimap row that shows display row `row` (0-based): the row itself unless the
    /// minimap samples, then the first sampled line at or after it (VS Code
    /// `modelLineToMinimapLine`).
    pub fn minimap_row(&self, row: u32) -> u32 {
        if !self.geometry.sampling || self.sample_lines == 0 {
            return row;
        }
        let (total, count) = (self.total_rows, self.sample_lines);
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if crate::minimap::sampled_line(mid, total, count) < row + 1 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.min(count - 1)
    }
}

/// One run of non-blank chars in the minimap, coloured like its token, in element
/// coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MinimapRun {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    /// The chars' height (`2 * scale` device pixels, in CSS pixels).
    pub h: f32,
    pub highlight: Option<HighlightId>,
}

impl MinimapLayout {
    /// Char columns after the gutter (where VS Code draws decorations); text past them is
    /// cut.
    pub fn columns(&self) -> u32 {
        let g = &self.geometry;
        ((self.width - g.gutter).max(0.0) / g.char_width) as u32
    }

    /// Where row `row`'s column run is drawn: each char `char_width` wide, rows from
    /// `start_row` down. Runs are kept in columns, so they follow the minimap when a resize
    /// moves it.
    pub fn place(&self, row: u32, run: &ColumnRun) -> MinimapRun {
        let g = &self.geometry;
        MinimapRun {
            x: self.x + g.gutter + run.start as f32 * g.char_width,
            y: row.saturating_sub(self.start_row) as f32 * g.row_pitch + g.text_offset,
            w: run.len as f32 * g.char_width,
            h: g.text_height,
            highlight: run.highlight,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub line_height: f32,
    /// Advance of the digit "0" (line numbers and the end-of-line selection sliver).
    pub digit_width: f32,
    pub width: f32,
    pub height: f32,
    pub cursor_width: f32,
    /// The minimap's width (0 without one): the text area ends where it starts.
    pub minimap_width: f32,
    /// The minimap is on the left: the gutter and the text move right by `minimap_width`.
    pub minimap_left: bool,
    /// `editor.folding`: the line decorations lane has room for the folding controls.
    pub folding: bool,
    /// `editor.glyphMargin` (off only in a diff's original pane while it is hidden).
    pub glyph_margin: bool,
    /// `editor.lineNumbers` is not `off`: with it off the number column is 0 wide.
    pub line_numbers: bool,
    /// `editor.lineDecorationsWidth`: [`LINE_DECORATIONS_WIDTH`], or a simple widget's own
    /// (the folding controls' 16 come on top).
    pub line_decorations: f32,
}

/// The left of VS Code's editor layout (`EditorLayoutInfoComputer.computeLayout`), pixels
/// from the editor's left edge:
///
/// ```text
/// let J=0;if(y){let vn=Math.max(r,w);J=Math.round(vn*c)}let oe=0;
/// S&&(oe=n*e.glyphMarginDecorationLaneCount);
/// let he=0,ge=he+oe,Ae=ge+J,Le=Ae+ce
/// ```
///
/// with `n` the line height (`|0`), `r` the digit count, `w` `lineNumbersMinChars`, `c`
/// `maxDigitWidth` and `ce` the decorations width. No minimap, so nothing shifts right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GutterLayout {
    pub glyph_margin_left: f32,
    pub glyph_margin_width: f32,
    pub line_numbers_left: f32,
    pub line_numbers_width: f32,
    pub decorations_left: f32,
    pub decorations_width: f32,
    pub content_left: f32,
}

impl Metrics {
    /// The gutter for a document of `total_rows` lines (`editor.lineNumbers` on).
    pub fn gutter(&self, total_rows: u32) -> GutterLayout {
        let digits = (total_rows.max(1).ilog10() as usize + 1).max(MIN_NUMBER_CHARS);
        // `lineNumbers: off` is `lineNumbersWidth = 0`, whatever the digits.
        let line_numbers_width = if self.line_numbers {
            (digits as f32 * self.digit_width).round()
        } else {
            0.0
        };
        let glyph_margin_width = if self.glyph_margin {
            self.line_height.trunc() * GLYPH_MARGIN_LANES
        } else {
            0.0
        };
        let decorations_width = if self.folding {
            self.line_decorations + FOLDING_WIDTH
        } else {
            self.line_decorations
        };
        // A minimap on the left comes first: every column of the layout moves right by its
        // width (`Rt.minimapLeft === 0 && (he += width, ...)` in `computeLayout`).
        let shift = self.minimap_shift();
        let line_numbers_left = shift + glyph_margin_width;
        let decorations_left = line_numbers_left + line_numbers_width;
        GutterLayout {
            glyph_margin_left: shift,
            glyph_margin_width,
            line_numbers_left,
            line_numbers_width,
            decorations_left,
            decorations_width,
            content_left: decorations_left + decorations_width,
        }
    }

    /// `minimap_width` when the minimap is on the left, else 0.
    pub fn minimap_shift(&self) -> f32 {
        if self.minimap_left {
            self.minimap_width
        } else {
            0.0
        }
    }

    /// [`Metrics::text_x`] as if the minimap were not on the left: what the minimap's own
    /// width is computed from.
    pub fn base_text_x(&self, total_rows: u32) -> f32 {
        self.text_x(total_rows) - self.minimap_shift()
    }

    /// Right edge of the line numbers (they are right-aligned in their column).
    pub fn number_right(&self, total_rows: u32) -> f32 {
        self.gutter(total_rows).decorations_left
    }

    /// Where text starts: VS Code `contentLeft`.
    pub fn text_x(&self, total_rows: u32) -> f32 {
        self.gutter(total_rows).content_left
    }

    /// VS Code `computeLayout`'s wrapping column; `None` when the mode does not wrap. `lines`
    /// is the number of buffer lines. The room is the text area less the vertical scrollbar
    /// and 2px, in typical half-width chars.
    pub fn wrapping_column(
        &self,
        lines: u32,
        mode: WordWrap,
        word_wrap_column: u32,
        indicator: bool,
    ) -> Option<u32> {
        let viewport = ((self.content_width(lines) - SCROLLBAR_WIDTH - 2.0) / self.digit_width)
            .floor() as i64
            - i64::from(indicator);
        let viewport = viewport.clamp(1, i64::from(u32::MAX)) as u32;
        match mode {
            WordWrap::Off => None,
            WordWrap::On => Some(viewport),
            WordWrap::Bounded => Some(viewport.min(word_wrap_column)),
            WordWrap::WordWrapColumn => Some(word_wrap_column),
        }
    }

    /// Rows that fit entirely (page moves, reveal).
    pub fn full_rows(&self) -> u32 {
        ((self.height / self.line_height).floor() as u32).max(1)
    }

    /// Width of the text area (VS Code `contentWidth`, `remainingWidth - minimapWidth`: the
    /// vertical scrollbar lies over its right end).
    pub fn content_width(&self, total_rows: u32) -> f32 {
        (self.width - self.base_text_x(total_rows) - self.minimap_width).max(0.0)
    }

    /// VS Code `_computeContentWidth`: the longest line seen, room for
    /// [`SCROLL_BEYOND_LAST_COLUMN`] chars and the vertical scrollbar; at least the viewport.
    pub fn scroll_width(&self, total_rows: u32, max_line_width: f32) -> f32 {
        let content =
            max_line_width + SCROLL_BEYOND_LAST_COLUMN * self.digit_width + SCROLLBAR_WIDTH;
        content.max(self.content_width(total_rows))
    }

    /// The largest horizontal scroll offset. VS Code's scroll state holds whole pixels.
    pub fn max_scroll_x(&self, total_rows: u32, max_line_width: f32) -> f32 {
        (self.scroll_width(total_rows, max_line_width).trunc()
            - self.content_width(total_rows).trunc())
        .max(0.0)
    }
}

/// Rows touched by the viewport at `scroll_row` (partially visible ones included).
pub fn visible_rows(scroll_row: f32, m: &Metrics, total_rows: u32) -> Range<u32> {
    let first = (scroll_row.max(0.0).floor() as u32).min(total_rows);
    // `as u32` saturates (a zero line height gives infinity), so add without overflow.
    let count = ((m.height / m.line_height).ceil() as u32).saturating_add(1);
    first..first.saturating_add(count).min(total_rows)
}

/// [`visible_rows`] plus the row on each side: a selection's corners depend on its
/// neighbour rows, so the rows just outside the viewport are shaped too (not painted).
pub fn rows_to_shape(scroll_row: f32, m: &Metrics, total_rows: u32) -> Range<u32> {
    let rows = visible_rows(scroll_row, m, total_rows);
    rows.start.saturating_sub(1)..rows.end.saturating_add(1).min(total_rows)
}

/// [`visible_rows`] of `editor` at its scroll position, with its view zones (which push
/// the rows below them down).
pub fn editor_visible_rows(editor: &Editor, m: &Metrics) -> Range<u32> {
    let total = editor.display_row_count();
    let scroll = editor.scroll_row();
    if !editor.has_zones() {
        return visible_rows(scroll, m, total);
    }
    let first = editor.row_at_layout(scroll.max(0.0)).min(total);
    let bottom = scroll.max(0.0) + m.height / m.line_height;
    let last = if bottom.is_finite() {
        editor.row_at_layout(bottom)
    } else {
        total.saturating_sub(1)
    };
    first..last.saturating_add(1).min(total)
}

/// [`rows_to_shape`] with `editor`'s view zones.
pub fn editor_rows_to_shape(editor: &Editor, m: &Metrics) -> Range<u32> {
    let total = editor.display_row_count();
    let rows = editor_visible_rows(editor, m);
    rows.start.saturating_sub(1)..rows.end.saturating_add(1).min(total)
}

/// The scrollable height (`_getContentHeight`, at least the viewport): every row and zone, plus
/// a viewport less a line below the last row with `editor.scrollBeyondLastLine` (the last line
/// scrolls to the top), else the horizontal scrollbar's height when it is shown.
pub fn scroll_height(editor: &Editor, m: &Metrics, max_line_width: f32) -> f32 {
    let last = editor.display_row_count().saturating_sub(1);
    let rows = editor.layout_row(last) * m.line_height;
    if editor.options.scroll_beyond_last_line {
        return rows + m.height;
    }
    let total = editor.display_row_count().max(1);
    let bar = if m.scroll_width(total, max_line_width) > m.content_width(total) {
        HORIZONTAL_SCROLLBAR_HEIGHT
    } else {
        0.0
    };
    ((rows + m.line_height) + bar).max(m.height)
}

/// x of a text index in a shaped line, from the line's start.
pub trait LineMeasure {
    fn x_for_index(&self, line: &DisplayLine, text_ix: usize) -> f32;
}

/// A fixed advance per char, like the gpui test platform's text system.
pub struct MonoMeasure(pub f32);

impl LineMeasure for MonoMeasure {
    fn x_for_index(&self, line: &DisplayLine, text_ix: usize) -> f32 {
        let mut ix = text_ix.min(line.text.len());
        while !line.text.is_char_boundary(ix) {
            ix -= 1;
        }
        line.text[..ix].chars().count() as f32 * self.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewState {
    pub focused: bool,
    /// Blink phase; cursors are drawn only when focused and visible.
    pub cursor_visible: bool,
    /// IME marked text, buffer bytes.
    pub marked: Option<Range<usize>>,
    /// Horizontal scroll offset of the text, pixels.
    pub scroll_x: f32,
    /// Widest line painted so far (VS Code `_maxLineWidth`): sizes the horizontal scrollbar.
    pub max_line_width: f32,
    /// With the find widget open: the highlighted matches (sorted), the current one, and
    /// the Find in Selection scope.
    pub find_matches: std::sync::Arc<[Range<usize>]>,
    pub current_match: Option<Range<usize>>,
    pub find_scope: Vec<Range<usize>>,
    /// A `rangeHighlight` over whole lines (the breadcrumb picker's symbol preview).
    pub range_highlight: Option<Range<usize>>,
    /// `editor.minimap.*` with the minimap on.
    pub minimap: Option<MinimapOptions>,
    /// What the last frame's `fit` layout left for the next (see [`StableFit`]).
    pub minimap_stable: StableFit,
    /// The minimap is not painted (`autohide`): its tints are not built.
    pub minimap_hidden: bool,
    /// The last frame's minimap tints and decorations; `None` builds them every time.
    pub minimap_cache: Option<Rc<MinimapCache>>,
    pub decorations: Rc<Decorations>,
    /// How the editor's painted ranges look ([`nv_editor::Painted`]).
    pub paints: Rc<[crate::style::Paint]>,
    /// The cmd+hover link, buffer bytes.
    pub link: Option<Range<usize>>,
    /// Ranges drawn like find matches in [`RectKind::MatchHighlight`], buffer bytes.
    pub highlights: Rc<[Range<usize>]>,
    /// The occurrences of the word at the cursor, buffer bytes.
    pub word_highlights: Rc<[(Range<usize>, WordHighlight)]>,
    /// Bumped whenever `word_highlights` changes (the overview ruler's cache key).
    pub words_epoch: u64,
    /// Generation of `selection_highlights` and of `find_matches` for the minimap key.
    pub selection_highlights_epoch: u64,
    pub find_matches_epoch: u64,
    /// The brackets to colour (`Editor::bracket_marks` over the rows), sorted, buffer bytes.
    pub brackets: Rc<[BracketMark]>,
    /// Indent guides. Off by default: the view turns them on from the settings.
    pub guides: GuideOptions,
    /// The font size of inlay hints (`EditorStyle::inlay_paint`); 0 is the editor's.
    pub inlay_font_size: f32,
    pub fold: FoldViewState,
    /// `editor.showFoldingControls`.
    pub fold_controls: ShowFoldingControls,
    /// `editor.foldingHighlight`: collapsed headers get `editor.foldBackground`.
    pub fold_highlight: bool,
    /// The editor's font size; 0 derives it from the line height (1.5 times the size).
    pub font_size: f32,
    /// `editor.wordWrapIndicator`: continued rows get a `↩` at the wrapping column.
    pub wrap_indicator: bool,
    /// The pointer-dependent and focus state of the sticky scroll widget.
    pub sticky: crate::sticky::StickyViewState,
    /// `editor.renderWhitespace` and the advance of a space; the default draws nothing.
    pub whitespace: crate::whitespace::WhitespaceOptions,
    /// The last frame's whitespace marks; `None` builds them every time.
    pub whitespace_cache: Option<std::rc::Rc<crate::whitespace::WhitespaceCache>>,
    /// The planned rows' text and runs of the last frame, and the number of the row build they
    /// belong to; `None` derives them every time.
    pub row_text_cache: Option<std::rc::Rc<RowTextCache>>,
    pub rows_epoch: u64,
    /// The bracket pairs to box (`Editor::bracket_highlights`).
    pub bracket_match: Rc<[BracketHighlight]>,
    /// The other occurrences of the selected text (`Editor::selection_highlights`), sorted.
    pub selection_highlights: Rc<[Range<usize>]>,
    /// A document highlight provider is registered: the selection highlight is then the plain
    /// `selection-highlight` decoration, without an overview ruler or minimap mark.
    pub document_highlights_active: bool,
    /// The theme sets `editorBracketMatch.foreground`: the matched brackets' runs carry
    /// [`Run::match_foreground`].
    pub bracket_match_foreground: bool,
    /// `editor.rulers` and the advance of a typical half-width character.
    pub rulers: RulerOptions,
    /// `editor.lineNumbers` (`Off` also takes the column away: [`Metrics::line_numbers`]).
    pub line_numbers: LineNumbers,
    /// `editor.renderFinalNewline`.
    pub render_final_newline: RenderFinalNewline,
    /// `editor.cursorStyle` and the advance of a typical half-width character (a block over
    /// a tab or a line end is that wide).
    pub cursor_style: CursorStyle,
    /// Buffer byte offset of the drag-and-drop indicator (`dnd-target` decoration), if any.
    pub dnd_target: Option<usize>,
    pub char_width: f32,
    /// `editor.renderLineHighlight` and `renderLineHighlightOnlyWhenFocus`.
    pub line_highlight: RenderLineHighlight,
    pub line_highlight_only_when_focus: bool,
    /// The theme has a current-line border ([`crate::EditorStyle::line_highlight_border`]).
    pub line_highlight_border: bool,
    /// The wrapping follows the viewport (`isViewportWrapping`): every row of a cursor's
    /// line is highlighted, not only the cursor's row.
    pub viewport_wrapping: bool,
}

/// `min(cursorWidth, typicalHalfwidthCharacterWidth)` when `cursorWidth > 0`, else 2: the
/// bar of the `line` cursor style.
pub fn line_cursor_width(setting: u32, char_width: f32) -> f32 {
    if setting == 0 {
        2.0
    } else {
        (setting as f32).min(char_width)
    }
}

/// The grapheme under a block or wide line cursor, drawn in the cursor's text colour.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorGlyph {
    pub row: u32,
    pub x: f32,
    pub y: f32,
    pub text: String,
}

/// What a line number shows (`_getLineRenderLineNumber`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberLabel {
    Plain(u32),
    /// The cursor's line in `relative` mode: its real number, left-aligned
    /// (`.relative-current-line-number`).
    CurrentRelative(u32),
}

/// `_getLineRenderLineNumber` for model line `line` (1-based); `None` renders nothing.
/// `line_count` is the view model's line count (`viewModel.getLineCount()`: the display
/// rows, which is the document's lines without folds or wrapping).
pub fn number_label(
    mode: LineNumbers,
    line: u32,
    cursor_line: u32,
    line_count: u32,
) -> Option<NumberLabel> {
    match mode {
        LineNumbers::Off => None,
        LineNumbers::On => Some(NumberLabel::Plain(line)),
        LineNumbers::Relative => {
            let distance = cursor_line.abs_diff(line);
            Some(if distance == 0 {
                NumberLabel::CurrentRelative(line)
            } else {
                NumberLabel::Plain(distance)
            })
        }
        LineNumbers::Interval => {
            (cursor_line == line || line.is_multiple_of(10) || line == line_count)
                .then_some(NumberLabel::Plain(line))
        }
    }
}

/// One entry of `editor.rulers`: a column and its own colour as 0xRRGGBBAA (`None`:
/// `editorRuler.foreground`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RulerMark {
    pub column: u32,
    pub color: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RulerOptions {
    pub marks: Vec<RulerMark>,
    /// `typicalHalfwidthCharacterWidth`: a ruler's `left` is `column * char_width`.
    pub char_width: f32,
}

/// The ruler marks of the setting: a colour that does not parse is dropped (VS Code's inline
/// declaration is void then, and the stylesheet's colour applies).
pub fn ruler_marks(rulers: &[nv_settings::Ruler]) -> Vec<RulerMark> {
    rulers
        .iter()
        .map(|r| RulerMark {
            column: r.column,
            color: r
                .color
                .as_deref()
                .and_then(nv_theme::Rgba::parse)
                .map(crate::style::rgba_u32),
        })
        .collect()
}

/// The lists [`refresh_highlights`] hands to the plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HighlightState {
    pub brackets: Rc<[BracketHighlight]>,
    pub selection: Rc<[Range<usize>]>,
    /// Bumped whenever `selection` is recomputed (minimap cache key).
    pub selection_epoch: u64,
}

/// The brackets to box, from the editor's cache: `widget_focused` is
/// `focused || find_focused || replace_focused`.
pub fn refresh_brackets(
    editor: &mut Editor,
    display: &DisplaySettings,
    widget_focused: bool,
) -> Rc<[BracketHighlight]> {
    editor.bracket_highlights_shared(display.match_brackets, widget_focused)
}

/// The occurrences of the selected text, from the editor's cache.
pub fn refresh_selection_highlights(
    editor: &mut Editor,
    display: &DisplaySettings,
    text_focused: bool,
    cached_selection: &Rc<[Range<usize>]>,
) -> Rc<[Range<usize>]> {
    let opts = SelectionHighlightOptions {
        enabled: display.selection_highlight,
        max_length: display.selection_highlight_max_length,
        multiline: display.selection_highlight_multiline,
        match_mode: display.selected_text_match_mode,
    };
    let fresh = editor.selection_highlights_shared(&opts, text_focused);
    // The same list keeps the same allocation, which is what the overview ruler's cache
    // compares.
    if **cached_selection == *fresh {
        cached_selection.clone()
    } else {
        fresh
    }
}

/// What the view hands to the plan each frame. `widget_focused` is `focused || find_focused
/// || replace_focused`; `cached_selection` is last frame's list.
pub fn refresh_highlights(
    editor: &mut Editor,
    display: &DisplaySettings,
    text_focused: bool,
    widget_focused: bool,
    cached_selection: &Rc<[Range<usize>]>,
) -> HighlightState {
    HighlightState {
        brackets: refresh_brackets(editor, display, widget_focused),
        selection: refresh_selection_highlights(editor, display, text_focused, cached_selection),
        selection_epoch: 0,
    }
}

/// What the plan needs to draw the indent guides (`editor.guides.indentation` and
/// `editor.guides.highlightActiveIndentation`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuideOptions {
    /// `editor.guides.indentation`.
    pub indentation: bool,
    /// `editor.guides.highlightActiveIndentation`.
    pub highlight_active: bool,
    /// The advance of a space as shaped: a guide is one indent size of them apart.
    pub space_width: f32,
    /// Device pixels per logical pixel (0: 1): a guide is placed on a whole device pixel, as
    /// the browser snaps VS Code's `left: Npx`.
    pub scale: f32,
}

/// Guides drawn on one row at most (a line with thousands of tabs): they are cut at the
/// right edge anyway, this is for a space width near zero.
const MAX_GUIDES_PER_ROW: u32 = 512;

/// An occurrence highlight's kind (LSP `DocumentHighlightKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordHighlight {
    /// `wordHighlight`.
    Read,
    /// `wordHighlightStrong`.
    Write,
    /// `wordHighlightText`.
    Text,
}

/// A quick diff mark's shape (`dirty-diff-added`, `-modified`, `-deleted`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickDiffKind {
    Added,
    Modified,
    Deleted,
}

/// A quick diff mark on buffer rows `rows` (a deletion marks one row, at its bottom edge).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickDiffMark {
    pub kind: QuickDiffKind,
    pub rows: Range<u32>,
    /// `editorGutter.*SecondaryBackground` (staged changes).
    pub secondary: bool,
}

/// A diff pane's whole-line background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// `line-insert` and `gutter-insert`.
    Inserted,
    /// `line-delete` and `gutter-delete`.
    Removed,
    /// A row that keeps the two sides aligned (`diagonal-fill`, text area only).
    Padding,
}

/// A diff pane's changed characters (`char-insert`, `char-delete`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Inserted,
    Removed,
}

/// What other parts paint on an editor: quick diff marks in the gutter, and a diff pane's
/// line and character backgrounds and line numbers. Every list is sorted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decorations {
    pub marks: Vec<QuickDiffMark>,
    /// Buffer rows.
    pub lines: Vec<(Range<u32>, LineKind)>,
    /// Buffer bytes.
    pub text: Vec<(Range<usize>, TextKind)>,
    /// The number each buffer row shows (`None`: no number), instead of `row + 1`.
    pub numbers: Option<Vec<Option<u32>>>,
    /// `diffEditor.renderIndicators`: a + or - in the line decorations lane of inserted and
    /// removed lines.
    pub signs: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectKind {
    CurrentLine,
    Selection,
    /// Editor background over a selection piece, rounded the other way: the inner corner
    /// where two rows of a selection meet (VS Code's `monaco-editor-background` piece).
    SelectionCutout,
    /// `rangeHighlight`: whole lines of a previewed range.
    RangeHighlight,
    /// `findScope`: whole lines of the Find in Selection scope.
    FindScope,
    /// `findMatch`.
    FindMatch,
    /// `currentFindMatch`.
    CurrentFindMatch,
    /// A range the view highlights ([`ViewState::highlights`]: a peek's references).
    MatchHighlight,
    /// Occurrences of the word at the cursor ([`ViewState::word_highlights`]).
    WordHighlight,
    WordHighlightStrong,
    WordHighlightText,
    /// The background of an inlay hint (`editorInlayHint.*Background`, by kind).
    InlayBackground(InlayKind),
    /// A collapsed header's row (`.folded-background`).
    FoldedBackground,
    /// A snippet placeholder (`snippet-placeholder`), at least 2px wide.
    SnippetTabstop,
    /// The final tabstop (`finish-snippet-placeholder`).
    SnippetFinalTabstop,
    /// An indent guide: 1px wide. `level` is the guide's index on its row (VS Code's
    /// `lvl-N`, the colour pair cycles on it) and `active` is the one `getActiveIndentGuide`
    /// picked.
    IndentGuide {
        level: u8,
        active: bool,
    },
    Cursor,
    /// `.dnd-target`: a 2px dotted vertical bar at the drag-and-drop target.
    DndTarget,
    /// The sticky scroll widget's shadow (`editorStickyScroll.shadow`), over its whole box.
    StickyShadow,
    /// The widget's bottom border (`editorStickyScroll.border`).
    StickyBorder,
    ScrollbarThumb,
    HorizontalScrollbarThumb,
    /// A diff pane's line: gutter and text for inserted and removed lines, the text area for
    /// padding.
    Line(LineKind),
    /// A diff pane's changed characters.
    Text(TextKind),
    /// The box of a painted range or text, by its paint's number.
    Painted(u32),
    /// The current line's margin overlay (`current-line-margin`), as wide as the gutter.
    CurrentLineMargin,
    /// The 2px (1px in high contrast) frame of `current-line-exact`, in the content
    /// (`margin: false`) or the margin; `no_right` drops the margin's right edge when the
    /// content is highlighted too (`current-line-margin-both`).
    CurrentLineBorder {
        margin: bool,
        no_right: bool,
    },
    /// The unfilled box of the `block-outline` cursor.
    CursorOutline,
    /// A ruler (`.view-ruler`): a 1px line, in its own colour or `editorRuler.foreground`.
    Ruler {
        color: Option<u32>,
    },
    /// A matched bracket (`.bracket-match`): a box with `editorBracketMatch.border`.
    BracketMatch,
    /// Another occurrence of the selected text (`.selectionHighlight`).
    SelectionHighlight,
    /// An inserted or removed line's sign (`codicon-diff-insert` / `-remove`), the lane it
    /// sits in.
    Sign(LineKind),
    /// A quick diff mark: a bar in the line decorations lane, or a deletion's triangle (its
    /// bounding box).
    QuickDiff {
        kind: QuickDiffKind,
        secondary: bool,
    },
}

/// Corner radii, clockwise from the top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl Corners {
    pub fn is_zero(&self) -> bool {
        *self == Corners::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub kind: RectKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radii: Corners,
}

impl Rect {
    fn slider(kind: RectKind, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let r = SLIDER_RADIUS;
        Rect {
            radii: Corners {
                top_left: r,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            },
            ..Rect::new(kind, x, y, w, h)
        }
    }

    pub fn new(kind: RectKind, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            kind,
            x,
            y,
            w,
            h,
            radii: Corners::default(),
        }
    }
}

/// Which find match's text is in a run: VS Code 1.151.1's `findMatchInline` (other matches)
/// or `currentFindMatchInline` (the current match) inline class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FindMatchText {
    Highlight,
    Current,
}

/// A run of a row's text with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub len: usize,
    pub highlight: Option<HighlightId>,
    /// Marked (IME) text is underlined.
    pub underline: bool,
    /// Unnecessary code (`squiggly-inline-unnecessary`) is drawn at the
    /// `editorUnnecessaryCode.opacity`.
    pub faded: bool,
    /// Deprecated code (`squiggly-inline-deprecated`) is struck through.
    pub struck: bool,
    /// The cmd+hover link: underlined in `editorLink.activeForeground`.
    pub link: bool,
    /// A semantic token's style number, over the syntax highlight.
    pub semantic: Option<u32>,
    /// The last painted range here that styles its text.
    pub painted: Option<u32>,
    /// A bracket's pair colour, over everything but the link.
    pub bracket: Option<BracketClass>,
    /// The run is injected text (not in the buffer) of this style.
    pub inject: Option<InjectStyle>,
    /// A control character's picture or `[U+XXXX]` form: white on red (`mtkcontrol`).
    pub control: bool,
    /// A matched bracket's character takes `editorBracketMatch.foreground`
    /// (`.bracket-match-inline`).
    pub match_foreground: bool,
    /// A find match's text takes `editor.findMatchHighlightForeground` (`Highlight`) or
    /// `editor.findMatchForeground` (`Current`) where the theme sets them (VS Code 1.151.1).
    pub find_text: Option<FindMatchText>,
}

/// The blanks of each planned row that render whitespace marks (`prepareRender` of the
/// overlay): `selected` pieces are the editor's selections clipped to the row. The marks of a
/// frame whose key matches the last one come from `state.whitespace_cache`.
fn whitespace_rows(
    editor: &Editor,
    lines: &[&DisplayLine],
    rows: &[PlannedRow],
    state: &ViewState,
    m: &Metrics,
    origin_x: f32,
    measure: &dyn LineMeasure,
) -> std::rc::Rc<[crate::whitespace::WhitespaceRow]> {
    use crate::whitespace::{WhitespaceCache, WhitespaceGlyph, WhitespaceKey, WhitespaceRow};
    use nv_settings::RenderWhitespace;
    use std::hash::{Hash, Hasher};
    let mode = state.whitespace.mode;
    if mode == RenderWhitespace::None {
        return std::rc::Rc::from([]);
    }
    let selecting = mode == RenderWhitespace::Selection;
    let hash = |f: &mut dyn FnMut(&mut std::collections::hash_map::DefaultHasher)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        f(&mut h);
        h.finish()
    };
    let rows_hash = hash(&mut |h| {
        for r in rows {
            (r.row, r.y.to_bits()).hash(h);
        }
    });
    let selections_hash = if selecting {
        hash(&mut |h| {
            for r in editor
                .selections()
                .ranges()
                .iter()
                .filter(|r| !r.is_empty())
            {
                (r.start(), r.end()).hash(h);
            }
        })
    } else {
        0
    };
    let key = WhitespaceKey::new(
        editor.version(),
        editor.display_generation(),
        mode,
        [
            origin_x,
            m.digit_width,
            m.line_height,
            state.whitespace.space_width,
        ],
        rows_hash,
        selections_hash,
        editor.injection_generation(),
    );
    let local;
    let cache = match &state.whitespace_cache {
        Some(cache) => cache,
        None => {
            local = WhitespaceCache::default();
            &local
        }
    };
    cache.rows(key, || {
        let rope = editor.rope();
        let selections = editor.selections();
        let mut out = Vec::new();
        // The planned rows and the lines go in the same order: walk them together.
        let mut next = 0;
        for planned in rows {
            let Some(at) = lines[next..].iter().position(|l| l.row == planned.row) else {
                continue;
            };
            let line = lines[next + at];
            next += at;
            if line.buffer_row.is_none() {
                continue;
            }
            let range = line.buffer_start..line.buffer_start + line.buffer_len;
            let content = rope.slice(range.clone());
            let selected: Vec<Range<usize>> = if selecting {
                // Sorted and apart: the ones that end after the row starts, until one starts
                // after it ends.
                let ranges = selections.ranges();
                let first = ranges.partition_point(|r| r.end() <= range.start);
                ranges[first..]
                    .iter()
                    .take_while(|r| r.start() < range.end)
                    .filter(|r| !r.is_empty())
                    .map(|r| {
                        let (a, b) = (r.start().max(range.start), r.end().min(range.end));
                        a - range.start..b - range.start
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let glyphs: Vec<WhitespaceGlyph> =
                crate::whitespace::whitespace_marks(&content, mode, &selected, line.continues)
                    .into_iter()
                    .map(|mark| WhitespaceGlyph {
                        x: origin_x + measure.x_for_index(line, line.text_index(mark.index)),
                        tab: mark.tab,
                    })
                    .collect();
            if !glyphs.is_empty() {
                out.push(WhitespaceRow {
                    row: planned.row,
                    y: planned.y,
                    glyphs,
                });
            }
        }
        out
    })
}

/// A planned row's display row, text and runs.
type CachedRow = (u32, std::rc::Rc<str>, std::rc::Rc<[Run]>);

/// The text and style runs of the planned rows, kept from the last frame while the rows are
/// the same (`ViewState::rows_epoch`): a blink or a hover frame derives none of them.
#[derive(Debug, Default)]
pub struct RowTextCache {
    epoch: std::cell::Cell<Option<u64>>,
    /// By display row, ascending.
    rows: std::cell::RefCell<Vec<CachedRow>>,
    builds: std::cell::Cell<usize>,
}

impl RowTextCache {
    /// How many rows had their text and runs derived.
    pub fn builds(&self) -> usize {
        self.builds.get()
    }

    /// Forget every row.
    pub fn clear(&self) {
        self.epoch.set(None);
        self.rows.borrow_mut().clear();
    }
}

/// A cache is equal to itself only (a `ViewState` holds a shared one).
impl PartialEq for RowTextCache {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// `line`'s text and runs: from `state.row_text_cache` when its epoch is `state.rows_epoch`,
/// else made with `runs` (and kept).
fn row_text(
    state: &ViewState,
    line: &DisplayLine,
    runs: impl FnOnce() -> Vec<Run>,
) -> (std::rc::Rc<str>, std::rc::Rc<[Run]>) {
    let Some(cache) = state.row_text_cache.as_ref() else {
        return (line.text.as_str().into(), runs().into());
    };
    if cache.epoch.get() != Some(state.rows_epoch) {
        cache.rows.borrow_mut().clear();
        cache.epoch.set(Some(state.rows_epoch));
    }
    let mut rows = cache.rows.borrow_mut();
    match rows.binary_search_by_key(&line.row, |r| r.0) {
        Ok(at) => (rows[at].1.clone(), rows[at].2.clone()),
        Err(at) => {
            cache.builds.set(cache.builds.get() + 1);
            let made: (std::rc::Rc<str>, std::rc::Rc<[Run]>) =
                (line.text.as_str().into(), runs().into());
            rows.insert(at, (line.row, made.0.clone(), made.1.clone()));
            made
        }
    }
}

/// The minimap's tints (a collapsed header's `foldBackground`, the other occurrences of the
/// selected text, the find matches and the word at the cursor) and what it paints over its
/// characters.
fn minimap_overlays(
    editor: &Editor,
    mm: &MinimapLayout,
    m: &Metrics,
    total: u32,
    sels: &[nv_text::SelRange],
    regions: &[nv_editor::folding::FoldRegion],
    state: &ViewState,
) -> (Vec<MinimapMark>, Vec<MinimapDeco>) {
    let mut minimap_marks = Vec::new();
    let drawn = mm.rows(m, total);
    // The minimap tints every collapsed header it draws, not only those in view.
    if state.fold_highlight && editor.folding_enabled() {
        let map = editor.display_map();
        let rope = editor.rope();
        for r in regions.iter().filter(|r| r.collapsed) {
            if map.is_hidden(r.start) {
                continue;
            }
            let row = map.first_row_of(&rope, r.start);
            if drawn.contains(&row) {
                let text = rope.line_text(r.start as usize);
                minimap_marks.push(MinimapMark {
                    row,
                    kind: MinimapMarkKind::Fold,
                    start_col: 0,
                    end_col: visual_width(&text, editor.options.tab_size),
                });
            }
        }
    }
    // The other occurrences of the selected text tint the minimap rows they are on, unless a
    // document highlight provider owns that mark; the find matches and the occurrences of the
    // word at the cursor tint them too.
    let bytes = if mm.geometry.sampling {
        0..editor.rope().len_bytes()
    } else {
        editor
            .display_map()
            .render_range(&editor.rope(), drawn.clone())
    };
    let mut range_marks = |ranges: &[Range<usize>], kind| {
        minimap_range_marks(editor, mm, &drawn, &bytes, ranges, kind, &mut minimap_marks)
    };
    if !state.document_highlights_active {
        range_marks(
            &state.selection_highlights,
            MinimapMarkKind::SelectionHighlight,
        );
    }
    range_marks(&state.find_matches, MinimapMarkKind::FindMatch);
    let words: Vec<Range<usize>> = state
        .word_highlights
        .iter()
        .map(|(r, _)| r.clone())
        .collect();
    range_marks(&words, MinimapMarkKind::WordHighlight);
    let decos = minimap_decorations(editor, mm, m, total, sels, &minimap_marks);
    (minimap_marks, decos)
}

/// What [`minimap_overlays`] reads: a frame with the same key reuses the last frame's.
#[derive(Clone, Debug, PartialEq)]
pub struct MinimapKey {
    editor: [u64; 2],
    layout: MinimapLayout,
    /// The metrics' height and row height as bits, the row count and the tab size.
    sizes: [u32; 4],
    flags: [bool; 3],
    /// Generation counters of the selection highlights, find matches, word highlights
    /// and selections: O(1) to compare, and never aliased by a reused allocation.
    epochs: [u64; 4],
}

impl MinimapKey {
    fn new(
        editor: &Editor,
        mm: &MinimapLayout,
        m: &Metrics,
        total: u32,
        state: &ViewState,
    ) -> Self {
        Self {
            editor: [editor.version(), editor.display_generation()],
            layout: *mm,
            sizes: [
                m.height.to_bits(),
                m.line_height.to_bits(),
                total,
                editor.options.tab_size,
            ],
            flags: [
                state.fold_highlight,
                editor.folding_enabled(),
                state.document_highlights_active,
            ],
            epochs: [
                state.selection_highlights_epoch,
                state.find_matches_epoch,
                state.words_epoch,
                editor.selections().rev(),
            ],
        }
    }
}

/// The last minimap overlays and how many times they were built.
#[derive(Debug, Default)]
pub struct MinimapCache {
    #[allow(clippy::type_complexity)]
    last: std::cell::RefCell<Option<(MinimapKey, Rc<[MinimapMark]>, Rc<[MinimapDeco]>)>>,
    builds: std::cell::Cell<usize>,
}

/// A cache is equal to itself only (a `ViewState` holds a shared one).
impl PartialEq for MinimapCache {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl MinimapCache {
    fn get(
        &self,
        key: MinimapKey,
        build: impl FnOnce() -> (Vec<MinimapMark>, Vec<MinimapDeco>),
    ) -> (Rc<[MinimapMark]>, Rc<[MinimapDeco]>) {
        if let Some((k, marks, decos)) = &*self.last.borrow()
            && *k == key
        {
            return (marks.clone(), decos.clone());
        }
        self.builds.set(self.builds.get() + 1);
        let (marks, decos) = build();
        let (marks, decos): (Rc<[MinimapMark]>, Rc<[MinimapDeco]>) = (marks.into(), decos.into());
        *self.last.borrow_mut() = Some((key, marks.clone(), decos.clone()));
        (marks, decos)
    }

    /// How many times the overlays were built.
    pub fn builds(&self) -> usize {
        self.builds.get()
    }

    /// Forget them (a new style or editor).
    pub fn clear(&self) {
        *self.last.borrow_mut() = None;
    }
}

/// How an inlay hint paints (`_fillInColors`, `_getLayoutInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlayPaint {
    pub background: Option<gpui::Hsla>,
    pub foreground: gpui::Hsla,
    pub font_size: f32,
}

/// The squiggle under one row's part of a diagnostic, `x`..`x + w` wide and
/// [`SQUIGGLE_HEIGHT`] tall from `y`. VS Code repeats its image from the decoration's left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SquiggleMark {
    pub kind: Squiggle,
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedRow {
    pub row: u32,
    pub y: f32,
    /// 1-based line number; `None` for rows that are not buffer lines.
    pub number: Option<u32>,
    /// The primary cursor is on this row (active line number colour).
    pub active: bool,
    pub text: std::rc::Rc<str>,
    pub runs: std::rc::Rc<[Run]>,
    /// Another row of the same buffer line follows.
    pub continues: bool,
    /// Where the wrap indicator is drawn (the element's x), on rows that continue.
    pub indicator_x: Option<f32>,
    /// The number is the cursor's line in `relative` mode: left-aligned in its column.
    pub number_left: bool,
    /// The number is the empty last line's (`dimmed-line-number`).
    pub dimmed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPlan {
    /// [`ViewState::paints`].
    pub paints: Rc<[crate::style::Paint]>,
    pub minimap: Option<MinimapLayout>,
    /// The folding controls of the rows in view, top to bottom.
    pub fold_marks: Vec<FoldMark>,
    /// Tints the minimap takes from the rows it draws (a folded header's `foldBackground`).
    pub minimap_marks: Rc<[MinimapMark]>,
    /// What the minimap paints over its chars, in paint order: the selections' row bands and
    /// characters, then the marks (empty without a minimap).
    pub minimap_decos: Rc<[MinimapDeco]>,
    pub rows: Vec<PlannedRow>,
    /// Paint order: diff line backgrounds, current-line highlights, selection joins
    /// (selection and cutout pieces, in order), selections, find scope, changed characters,
    /// find matches, quick diff marks, cursors, scrollbar thumbs.
    pub rects: Vec<Rect>,
    /// Diagnostic squiggles under the text, hints first and errors last.
    pub squiggles: Vec<SquiggleMark>,
    /// View zones in the viewport, top to bottom.
    pub zones: Vec<ZoneRect>,
    pub number_right: f32,
    /// The left edge of the line number column (left-aligned numbers start here).
    pub number_left: f32,
    pub text_x: f32,
    /// Text starts at `text_x - scroll_x`; everything in the text area is clipped at `text_x`.
    pub scroll_x: f32,
    /// The sticky scroll widget over the top of the rows; `None` when it is off or nothing
    /// sticks. Set by the caller from [`crate::sticky::build_sticky`] (it needs the style).
    pub sticky: Option<std::rc::Rc<crate::sticky::StickyPlan>>,
    /// The overview ruler in the vertical scrollbar's column. Set by the caller from
    /// [`crate::overview::attach_overview`] (it needs the style).
    pub overview: Option<crate::overview::OverviewPlan>,
    /// The blanks to mark, per row in view (`editor.renderWhitespace`).
    pub whitespace: std::rc::Rc<[crate::whitespace::WhitespaceRow]>,
    /// The graphemes under the block and wide line cursors.
    pub cursor_glyphs: Vec<CursorGlyph>,
    /// The space advance the marks were sized for.
    pub space_width: f32,
}

/// A folding control in the line decorations lane (VS Code `.codicon-folding-*`): the chevron
/// of the region that starts on `row`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldMark {
    /// Display row.
    pub row: u32,
    /// The row's top.
    pub y: f32,
    /// The glyph's centre: `margin-left: 2px` and `justify-content: center` in a box as wide
    /// as the lane.
    pub x_center: f32,
    /// `font-size: 140%` of the editor's.
    pub size: f32,
    pub collapsed: bool,
    /// A region made by Create Folding Range from Selection.
    pub manual: bool,
    /// Expanded controls show on hover only (`editor.showFoldingControls: mouseover`).
    pub visible: bool,
}

/// What a minimap row is tinted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapMarkKind {
    /// A collapsed header, with `editor.foldingHighlight` on.
    Fold,
    /// Another occurrence of the selected text (`minimap.selectionOccurrenceHighlight`).
    SelectionHighlight,
    /// A find match (`minimap.findMatchHighlight`).
    FindMatch,
    /// An occurrence of the word at the cursor (`minimap.selectionOccurrenceHighlight`).
    WordHighlight,
}

/// A tint on a minimap row, in text columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapMark {
    /// Display row.
    pub row: u32,
    pub kind: MinimapMarkKind,
    pub start_col: u32,
    pub end_col: u32,
}

/// The pointer-dependent part of the folding controls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FoldViewState {
    /// The pointer is over the gutter (`.margin-view-overlays:hover`).
    pub controls_hover: bool,
}

/// Where a view zone's widget goes: the full height of the zone, from the editor's left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneRect {
    pub id: ZoneId,
    pub y: f32,
    pub h: f32,
    /// The x of the arrow's tip at the zone's top, when the zone has one and its line is
    /// laid out.
    pub arrow: Option<f32>,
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

/// The inline styles of diagnostics on `line`, as text indices.
pub fn inline_in_line(
    line: &DisplayLine,
    decorations: &[DiagnosticDecoration],
) -> Vec<(Range<usize>, InlineStyle)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    let upto = decorations.partition_point(|d| d.range.start < end);
    decorations[..upto]
        .iter()
        .filter_map(|d| {
            let style = d.inline?;
            if d.range.end <= start {
                return None;
            }
            let a = line.text_index(d.range.start.max(start) - start);
            let b = line.text_index(d.range.end.min(end) - start);
            (a < b).then_some((a..b, style))
        })
        .collect()
}

/// The semantic tokens on `line`, as text indices.
pub fn semantic_in_line(
    line: &DisplayLine,
    tokens: &[SemanticToken],
) -> Vec<(Range<usize>, InlineStyle)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    let from = tokens.partition_point(|t| t.range.end <= start);
    tokens[from..]
        .iter()
        .take_while(|t| t.range.start < end)
        .filter_map(|t| {
            let a = line.text_index(t.range.start.max(start) - start);
            let b = line.text_index(t.range.end.min(end) - start);
            (a < b).then_some((a..b, InlineStyle::Semantic(t.style)))
        })
        .collect()
}

/// The painted ranges on `line`, as text indices.
pub fn painted_in_line(
    line: &DisplayLine,
    painted: &[Painted],
) -> Vec<(Range<usize>, InlineStyle)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    painted
        .iter()
        .take_while(|p| p.range.start < end)
        .filter(|p| p.range.end > start)
        .filter_map(|p| {
            let a = line.text_index(p.range.start.max(start) - start);
            let b = line.text_index(p.range.end.min(end) - start);
            (a < b).then_some((a..b, InlineStyle::Painted(p.paint)))
        })
        .collect()
}

/// The bracket colours on `line`, as text indices.
pub fn brackets_in_line(
    line: &DisplayLine,
    brackets: &[BracketMark],
) -> Vec<(Range<usize>, InlineStyle)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    let from = brackets.partition_point(|b| b.range.end <= start);
    brackets[from..]
        .iter()
        .take_while(|b| b.range.start < end)
        .filter_map(|b| {
            let a = line.text_index(b.range.start.max(start) - start);
            let e = line.text_index(b.range.end.min(end) - start);
            (a < e).then_some((a..e, InlineStyle::Bracket(b.class)))
        })
        .collect()
}

/// The matched brackets on `line`, as text indices.
pub fn bracket_match_in_line(
    line: &DisplayLine,
    pairs: &[BracketHighlight],
) -> Vec<(Range<usize>, InlineStyle)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    let mut out = Vec::new();
    for p in pairs {
        for r in [&p.open, &p.close] {
            if r.end <= start || r.start >= end {
                continue;
            }
            let a = line.text_index(r.start.max(start) - start);
            let b = line.text_index(r.end.min(end) - start);
            if a < b {
                out.push((a..b, InlineStyle::BracketMatch));
            }
        }
    }
    out
}

/// [`inline_in_line`], the semantic tokens, the bracket colours, the matched brackets (when
/// `matched` is given: only a theme with `editorBracketMatch.foreground` colours them) and
/// the part of `link` on `line`.
pub fn line_inline(
    line: &DisplayLine,
    editor: &Editor,
    brackets: &[BracketMark],
    link: Option<&Range<usize>>,
    matched: &[BracketHighlight],
) -> Vec<(Range<usize>, InlineStyle)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    let checks = editor.diagnostic_checks_counter();
    let mut inline = Vec::new();
    editor.for_each_diagnostic_near(start, end, |d| {
        checks.set(checks.get() + 1);
        let Some(style) = d.inline else { return };
        if d.range.end <= start || d.range.start >= end {
            return;
        }
        let a = line.text_index(d.range.start.max(start) - start);
        let b = line.text_index(d.range.end.min(end) - start);
        if a < b {
            inline.push((a..b, style));
        }
    });
    inline.extend(bracket_match_in_line(line, matched));
    inline.extend(semantic_in_line(line, &editor.semantic_tokens()));
    inline.extend(painted_in_line(line, &editor.painted()));
    inline.extend(brackets_in_line(line, brackets));
    inline.extend(line.control_spans().map(|r| (r, InlineStyle::Control)));
    if let Some(r) = marked_in_line(line, link) {
        inline.push((r, InlineStyle::Link));
    }
    inline
}

/// The find match spans on `line` as `(line text range, kind)`, clipped to the line's buffer
/// range. `current` names the current match among `matches` (`find_matches` includes it).
pub fn find_text_in_line(
    line: &DisplayLine,
    matches: &[Range<usize>],
    current: Option<&Range<usize>>,
) -> Vec<(Range<usize>, FindMatchText)> {
    let start = line.buffer_start;
    let end = start + line.buffer_len;
    let mut out = Vec::new();
    let begin = matches.partition_point(|r| r.end <= start);
    for orig in matches[begin..].iter().take_while(|r| r.start < end) {
        let Some(mapped) = marked_in_line(line, Some(orig)) else {
            continue;
        };
        let kind = if current == Some(orig) {
            FindMatchText::Current
        } else {
            FindMatchText::Highlight
        };
        out.push((mapped, kind));
    }
    out
}

/// Style runs covering all of `line.text`: highlight chunks, gaps unstyled, split around
/// the marked range.
pub fn runs_for(line: &DisplayLine, marked: Option<Range<usize>>) -> Vec<Run> {
    runs_with(line, marked, &[], &[])
}

/// [`runs_for`], also split around diagnostics' inline styles and find match spans.
pub fn runs_with(
    line: &DisplayLine,
    marked: Option<Range<usize>>,
    inline: &[(Range<usize>, InlineStyle)],
    find: &[(Range<usize>, FindMatchText)],
) -> Vec<Run> {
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
    // Sweep the spans left to right with the marks' edges in order, so the work is the
    // marks sorted plus the runs, not the marks for every run: a minified line has tens of
    // thousands of semantic tokens.
    #[derive(Clone, Copy)]
    enum Kind {
        Marked,
        Style(usize),
        Find(usize),
        /// An empty mark styles nothing but still splits the run.
        Cut,
    }
    let mut edges: Vec<(usize, bool, Kind)> = Vec::new();
    let mut add = |range: &Range<usize>, kind: Kind| {
        if range.start < range.end {
            edges.push((range.start, true, kind));
            edges.push((range.end, false, kind));
        } else {
            edges.push((range.start, true, Kind::Cut));
            edges.push((range.end, false, Kind::Cut));
        }
    };
    if let Some(m) = &marked {
        add(m, Kind::Marked);
    }
    for (i, (range, _)) in inline.iter().enumerate() {
        add(range, Kind::Style(i));
    }
    for (i, (range, _)) in find.iter().enumerate() {
        add(range, Kind::Find(i));
    }
    edges.sort_by_key(|e| e.0);
    let mut next_edge = 0;
    let (mut underline, mut faded, mut struck, mut link, mut control, mut matched) =
        (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut find_hl, mut find_cur) = (0u32, 0u32);
    // The semantic marks covering the window, by their place in `inline` (the first wins).
    let mut semantic: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut painted: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut bracket: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut runs = Vec::new();
    for (r, highlight) in spans {
        // Cut points inside the span: every edge strictly within it.
        let first = edges.partition_point(|e| e.0 <= r.start);
        let mut at = r.start;
        let mut ix = first;
        loop {
            let to = loop {
                match edges.get(ix) {
                    Some(e) if e.0 < r.end => {
                        if e.0 > at {
                            break e.0;
                        }
                        ix += 1;
                    }
                    _ => break r.end,
                }
            };
            if to <= at {
                break;
            }
            // Edges up to `at` are in effect for the window `at..to`.
            while let Some(&(pos, start, kind)) = edges.get(next_edge) {
                if pos > at {
                    break;
                }
                let delta = |n: &mut u32| {
                    *n = if start { *n + 1 } else { n.saturating_sub(1) };
                };
                match kind {
                    Kind::Cut => {}
                    Kind::Marked => delta(&mut underline),
                    Kind::Style(i) => match inline[i].1 {
                        InlineStyle::Unnecessary => delta(&mut faded),
                        InlineStyle::Deprecated => delta(&mut struck),
                        InlineStyle::Link => delta(&mut link),
                        InlineStyle::Underline => delta(&mut underline),
                        InlineStyle::Control => delta(&mut control),
                        InlineStyle::BracketMatch => delta(&mut matched),
                        InlineStyle::Painted(_) => {
                            if start {
                                painted.insert(i);
                            } else {
                                painted.remove(&i);
                            }
                        }
                        InlineStyle::Semantic(_) => {
                            if start {
                                semantic.insert(i);
                            } else {
                                semantic.remove(&i);
                            }
                        }
                        InlineStyle::Bracket(_) => {
                            if start {
                                bracket.insert(i);
                            } else {
                                bracket.remove(&i);
                            }
                        }
                    },
                    Kind::Find(i) => match find[i].1 {
                        FindMatchText::Highlight => delta(&mut find_hl),
                        FindMatchText::Current => delta(&mut find_cur),
                    },
                }
                next_edge += 1;
            }
            runs.push(Run {
                len: to - at,
                highlight,
                underline: underline > 0,
                faded: faded > 0,
                struck: struck > 0,
                link: link > 0,
                semantic: semantic.first().and_then(|&i| match inline[i].1 {
                    InlineStyle::Semantic(n) => Some(n),
                    _ => None,
                }),
                painted: painted.last().and_then(|&i| match inline[i].1 {
                    InlineStyle::Painted(n) => Some(n),
                    _ => None,
                }),
                bracket: bracket.first().and_then(|&i| match inline[i].1 {
                    InlineStyle::Bracket(c) => Some(c),
                    _ => None,
                }),
                inject: None,
                control: control > 0,
                match_foreground: matched > 0,
                find_text: if find_cur > 0 {
                    Some(FindMatchText::Current)
                } else if find_hl > 0 {
                    Some(FindMatchText::Highlight)
                } else {
                    None
                },
            });
            at = to;
            if at >= r.end {
                break;
            }
        }
    }
    // Chunks split at every injected span, so a run is inside one or outside all of them.
    let mut at = 0;
    let mut span = 0;
    for run in &mut runs {
        let start = at;
        at += run.len;
        while span < line.injected.len() && line.injected[span].text_range.end <= start {
            span += 1;
        }
        if let Some(s) = line
            .injected
            .get(span)
            .filter(|s| s.text_range.start <= start)
        {
            run.inject = Some(s.style);
        }
    }
    runs
}

/// How one edge of a selection row meets the row above or below (VS Code
/// `_enrichVisibleRangesWithStyle`): `Outer` sticks out and is rounded, `Inner` is overhung
/// by the neighbour and gets a joining piece, `Flush` lines up with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Outer,
    Inner,
    Flush,
}

/// One row of one selection, in pixels from the text start (rounded like VS Code's
/// `HorizontalRange`).
struct SelRow {
    line: usize,
    left: f32,
    right: f32,
}

/// Lay out one frame. `lines` are consecutive display rows (as `Editor::display_lines`
/// returns them): the viewport's, optionally with a row on each side ([`rows_to_shape`]) so
/// selection corners know their neighbours. Only rows in the viewport are planned.
/// The indent guides of the rows in `lines` that are in view: `getLinesIndentGuides` for the
/// count on each row and `getActiveIndentGuide` for the one to highlight, at one indent size
/// (the tab size) of space advances apart from the first at the text's left.
#[allow(clippy::too_many_arguments)]
fn indent_guide_rects(
    editor: &Editor,
    lines: &[&DisplayLine],
    state: &ViewState,
    m: &Metrics,
    origin_x: f32,
    content_right: f32,
    y_of: &dyn Fn(u32) -> f32,
    rects: &mut Vec<Rect>,
) {
    let shown: Vec<(&DisplayLine, usize)> = lines
        .iter()
        .filter(|l| {
            let y = y_of(l.row);
            y < m.height && y + m.line_height > 0.0
        })
        .filter_map(|l| l.buffer_row.map(|r| (*l, r as usize)))
        .collect();
    let (Some(&(_, first)), Some(&(_, last))) = (shown.first(), shown.last()) else {
        return;
    };
    // The rows of a wrapped line repeat its buffer row: the guides are worked out once.
    let mut rows: Vec<usize> = shown.iter().map(|&(_, r)| r).collect();
    rows.dedup();
    let counts_once = editor.indent_guides(&rows);
    let mut counts = Vec::with_capacity(shown.len());
    let mut unique = 0;
    for (i, &(_, r)) in shown.iter().enumerate() {
        if i > 0 && shown[i - 1].1 != r {
            unique += 1;
        }
        counts.push(counts_once[unique]);
    }
    // The guide of the primary cursor's line, looked for over the rows shown and one more.
    let active = state.guides.highlight_active.then(|| {
        let line = editor
            .rope()
            .byte_to_line(editor.selections().primary().head);
        let past = (last + 1).min(editor.rope().len_lines().saturating_sub(1));
        editor.active_indent_guide(line, first, past)
    });
    let step = editor.indent_size() as f32 * state.guides.space_width;
    let scale = if state.guides.scale > 0.0 {
        state.guides.scale
    } else {
        1.0
    };
    for (&(l, row), &count) in shown.iter().zip(&counts) {
        for b in 1..=count.min(MAX_GUIDES_PER_ROW) {
            let x = origin_x + (b - 1) as f32 * step;
            if x >= content_right {
                break;
            }
            let x = (x * scale).round() / scale;
            let is_active =
                active.is_some_and(|a| a.start_line <= row && row <= a.end_line && a.indent == b);
            rects.push(Rect::new(
                RectKind::IndentGuide {
                    level: ((b - 1) % 30) as u8,
                    active: is_active,
                },
                x,
                y_of(l.row),
                1.0,
                m.line_height,
            ));
        }
    }
}

/// The document's lines: what the number column's width follows (not the rows left by folds).
pub fn line_count(editor: &Editor) -> u32 {
    editor.rope().len_lines() as u32
}

/// Columns a line takes with tabs going to the next tab stop.
fn visual_width(text: &str, tab_size: u32) -> u32 {
    let tab = tab_size.max(1);
    text.chars().fold(0, |col, c| {
        if c == '\t' {
            col - col % tab + tab
        } else {
            col + 1
        }
    })
}

/// The marks of `kind` for the sorted byte `ranges` that touch the minimap's rows `drawn`
/// (`bytes` is where those rows are in the buffer), one per buffer line a range covers.
fn minimap_range_marks(
    editor: &Editor,
    mm: &MinimapLayout,
    drawn: &Range<u32>,
    bytes: &Range<usize>,
    ranges: &[Range<usize>],
    kind: MinimapMarkKind,
    out: &mut Vec<MinimapMark>,
) {
    let map = editor.display_map();
    let rope = editor.rope();
    let from = ranges.partition_point(|r| r.end < bytes.start);
    for r in ranges[from..].iter().take_while(|r| r.start <= bytes.end) {
        let (row_a, row_b) = (rope.byte_to_line(r.start), rope.byte_to_line(r.end));
        for buffer_row in row_a..=row_b {
            let buffer_row = buffer_row as u32;
            if map.is_hidden(buffer_row) {
                continue;
            }
            let row = map.first_row_of(&rope, buffer_row);
            if !drawn.contains(&mm.minimap_row(row)) {
                continue;
            }
            let line = rope.line_range(buffer_row as usize);
            let (start, end) = (r.start.max(line.start), r.end.min(line.end));
            let start_col = editor.buffer_visual_column(start);
            let end_col = editor.buffer_visual_column(end);
            if end_col > start_col {
                out.push(MinimapMark {
                    row,
                    kind,
                    start_col,
                    end_col,
                });
            }
        }
    }
}

/// VS Code `renderDecorations`: the selections' row bands (`_renderSelectionLineHighlights`),
/// their characters, then the marks, as rectangles in element coordinates.
fn minimap_decorations(
    editor: &Editor,
    mm: &MinimapLayout,
    m: &Metrics,
    total: u32,
    sels: &[nv_text::SelRange],
    marks: &[MinimapMark],
) -> Vec<MinimapDeco> {
    let g = &mm.geometry;
    let drawn = mm.rows(m, total);
    let columns = mm.columns();
    let map = editor.display_map();
    let rope = editor.rope();
    let tab = editor.options.tab_size;
    let rect = |kind, from: u32, to: u32, row: u32, h_rows: f32| MinimapDeco {
        kind,
        x: mm.x + g.gutter + from as f32 * g.char_width,
        y: (row - mm.start_row) as f32 * g.row_pitch,
        w: (to - from) as f32 * g.char_width,
        h: h_rows * g.row_pitch,
    };
    let mut decos = Vec::new();
    let non_empty: Vec<&nv_text::SelRange> = sels.iter().filter(|s| s.start() < s.end()).collect();
    // The minimap row of a buffer offset.
    let row_of = |offset: usize| {
        let buffer_row = rope.byte_to_line(offset) as u32;
        mm.minimap_row(map.first_row_of(&rope, buffer_row))
    };
    // Row bands: a selection fills from its first row's top to its last row's top; those that
    // share a row merge.
    let flush = |band: Option<(u32, u32)>, decos: &mut Vec<MinimapDeco>| {
        if let Some((a, e)) = band
            && e > a
        {
            decos.push(MinimapDeco {
                kind: MinimapDecoKind::SelectionLine,
                x: mm.x + g.gutter,
                y: (a - mm.start_row) as f32 * g.row_pitch,
                w: mm.width - g.gutter,
                h: (e - a) as f32 * g.row_pitch,
            });
        }
    };
    let mut band: Option<(u32, u32)> = None;
    for s in &non_empty {
        let (a, e) = (row_of(s.start()), row_of(s.end()));
        if e < drawn.start || a >= drawn.end {
            continue;
        }
        let a = a.max(drawn.start);
        let e = if e >= drawn.end { drawn.end } else { e };
        band = match band {
            Some((from, to)) if a <= to => Some((from, to.max(e))),
            other => {
                flush(other, &mut decos);
                Some((a, e))
            }
        };
    }
    flush(band, &mut decos);
    // Characters: each drawn row takes the selected part of its line.
    for row in drawn.clone() {
        let display_row = mm.display_row(row, total);
        let buffer_row = map.buffer_row_of(&rope, display_row);
        let line = rope.line_range(buffer_row as usize);
        let from = non_empty.partition_point(|s| s.end() < line.start);
        let mut text = None;
        for s in non_empty[from..]
            .iter()
            .take_while(|s| s.start() <= line.end)
        {
            let text = text.get_or_insert_with(|| rope.line_text(buffer_row as usize));
            let start_col = if s.start() > line.start {
                crate::minimap::visual_column(text, s.start() - line.start, tab)
            } else {
                0
            };
            let end_col = if s.end() < line.end {
                crate::minimap::visual_column(text, s.end() - line.start, tab)
            } else {
                crate::minimap::visual_column(text, usize::MAX, tab)
            };
            let (from_col, to_col) = (start_col.min(columns), end_col.min(columns));
            if to_col > from_col {
                decos.push(rect(MinimapDecoKind::Selection, from_col, to_col, row, 1.0));
            }
        }
    }
    for mark in marks {
        let (from_col, to_col) = (mark.start_col.min(columns), mark.end_col.min(columns));
        let row = mm.minimap_row(mark.row);
        if to_col > from_col && drawn.contains(&row) {
            decos.push(rect(
                MinimapDecoKind::Mark(mark.kind),
                from_col,
                to_col,
                row,
                1.0,
            ));
        }
    }
    decos
}

pub fn build_plan<L: Borrow<DisplayLine>>(
    editor: &Editor,
    lines: &[L],
    m: &Metrics,
    measure: &dyn LineMeasure,
    state: &ViewState,
) -> RenderPlan {
    let lines: Vec<&DisplayLine> = lines.iter().map(Borrow::borrow).collect();
    let lines = lines.as_slice();
    let total = editor.display_row_count();
    // The number column's width follows the document's lines, not the rows left by folds.
    let line_count = self::line_count(editor);
    let number_right = m.number_right(line_count);
    let text_x = m.text_x(line_count);
    let scroll = editor.scroll_row();
    let scroll_x = state.scroll_x;
    // Where x 0 of the text is.
    let origin_x = text_x - scroll_x;
    let y_of = |row: u32| (editor.layout_row(row) - scroll) * m.line_height;
    let in_view = |row: u32| {
        let y = y_of(row);
        y < m.height && y + m.line_height > 0.0
    };
    let sels = editor.selections().ranges();
    let minimap = state.minimap.as_ref().map(|opts| {
        MinimapLayout::compute(
            m,
            m.base_text_x(line_count),
            total,
            editor.display_scroll(scroll),
            opts,
            state.minimap_stable,
            state.viewport_wrapping,
        )
    });
    // Whole-line highlights stop at the minimap (a minimap on the left leaves the right to
    // the scrollbar).
    let content_right = match minimap {
        Some(mm) if !m.minimap_left => mm.x,
        _ => m.width,
    };
    // Each line's buffer range (to its end, not just its rendered part), looked up once.
    let ends: Vec<usize> = lines
        .iter()
        .map(|l| l.buffer_start + line_full_len(editor, l))
        .collect();
    let line_of = |offset: usize| {
        let ix = lines.partition_point(|l| l.buffer_start <= offset);
        (ix > 0 && offset <= ends[ix - 1]).then(|| ix - 1)
    };
    // The row a cursor is drawn on: on a wrap boundary, `Before` is the end of the row above.
    let line_at = |offset: usize, affinity: Affinity| {
        let ix = line_of(offset)?;
        let above = ix.checked_sub(1).map(|a| lines[a]);
        Some(match above {
            Some(a)
                if affinity == Affinity::Before
                    && a.continues
                    && lines[ix].buffer_start == offset
                    && a.buffer_row == lines[ix].buffer_row =>
            {
                ix - 1
            }
            _ => ix,
        })
    };
    // Selections are sorted: only those touching `lines` matter.
    let (first_byte, last_byte) = match (lines.first(), ends.last()) {
        (Some(l), Some(&e)) => (l.buffer_start, e),
        _ => (0, 0),
    };
    let from = sels.partition_point(|s| s.end() < first_byte);
    let touching = || {
        sels[from..]
            .iter()
            .take_while(move |s| !lines.is_empty() && s.start() <= last_byte)
    };
    // The active number is the first row of the primary cursor's buffer line.
    let primary_line = editor
        .rope()
        .byte_to_line(editor.selections().primary().head) as u32;

    let wrap_column = editor.wrap_spec().map(|w| w.column);
    let cursor_line = primary_line + 1;
    let rows: Vec<PlannedRow> = lines
        .iter()
        .filter(|l| in_view(l.row))
        .map(|l| {
            // Only a line's first row has a number; the mode, then the final-newline rule.
            let mut label = match (&state.decorations.numbers, l.wrap_index) {
                _ if !m.line_numbers || state.line_numbers == LineNumbers::Off => None,
                (_, 1..) => None,
                (Some(numbers), _) => l
                    .buffer_row
                    .and_then(|r| numbers.get(r as usize).copied().flatten())
                    .map(NumberLabel::Plain),
                (None, _) => l
                    .buffer_row
                    .and_then(|r| number_label(state.line_numbers, r + 1, cursor_line, total)),
            };
            // `l===lineCount && getLineLength(l)===0`: the view's last row, when it is empty.
            let final_empty = m.line_numbers && l.row + 1 == total && l.text.is_empty();
            let mut dimmed = false;
            if final_empty {
                match state.render_final_newline {
                    RenderFinalNewline::Off => label = None,
                    RenderFinalNewline::Dimmed => dimmed = true,
                    RenderFinalNewline::On => {}
                }
            }
            // The row's text and style runs: the last frame's when the rows are the same.
            let (text, runs) = row_text(state, l, || {
                runs_with(
                    l,
                    marked_in_line(l, state.marked.as_ref()),
                    &line_inline(
                        l,
                        editor,
                        &state.brackets,
                        state.link.as_ref(),
                        if state.bracket_match_foreground {
                            &state.bracket_match
                        } else {
                            &[]
                        },
                    ),
                    &[],
                )
            });
            PlannedRow {
                row: l.row,
                y: y_of(l.row),
                number: label.map(|n| match n {
                    NumberLabel::Plain(n) | NumberLabel::CurrentRelative(n) => n,
                }),
                active: l.wrap_index == 0 && l.buffer_row == Some(primary_line),
                text,
                runs,
                continues: l.continues,
                indicator_x: wrap_column
                    .filter(|_| state.wrap_indicator && l.continues)
                    .map(|c| origin_x + c as f32 * m.digit_width),
                number_left: matches!(label, Some(NumberLabel::CurrentRelative(_))),
                dimmed,
            }
        })
        .collect();

    let whitespace = whitespace_rows(editor, lines, &rows, state, m, origin_x, measure);
    let mut rects = Vec::new();
    let decorations = &state.decorations;
    let gutter = m.gutter(line_count);
    // The buffer rows of what shows on screen: line and quick-diff decorations outside it
    // draw nothing, so their ranges are skipped by binary search.
    let mut visible_buf: (Option<u32>, Option<u32>) = (None, None);
    for l in lines.iter().filter(|l| in_view(l.row)) {
        if let Some(r) = l.buffer_row {
            visible_buf.0 = Some(visible_buf.0.map_or(r, |b: u32| b.min(r)));
            visible_buf.1 = Some(visible_buf.1.map_or(r, |b: u32| b.max(r)));
        }
    }
    // A diff pane's line backgrounds, under everything (the margin's `gutter-insert` and the
    // content's `line-insert` make one band).
    if let (Some(first_buf), Some(last_buf)) = visible_buf {
        let begin = decorations
            .lines
            .partition_point(|(range, _)| range.end <= first_buf);
        for (range, kind) in decorations.lines[begin..]
            .iter()
            .take_while(|(range, _)| range.start <= last_buf)
        {
            editor
                .decoration_checks_counter()
                .set(editor.decoration_checks() + 1);
            for l in lines.iter().filter(|l| in_view(l.row)) {
                if l.buffer_row.is_some_and(|r| range.contains(&r)) {
                    let x = if *kind == LineKind::Padding {
                        text_x
                    } else {
                        0.0
                    };
                    // Cut at the view's edges: a row scrolled partly out must not paint over
                    // what is above or below the editor.
                    let (top, bottom) = (
                        y_of(l.row).max(0.0),
                        (y_of(l.row) + m.line_height).min(m.height),
                    );
                    rects.push(Rect::new(
                        RectKind::Line(*kind),
                        x,
                        top,
                        (content_right - x).max(0.0),
                        (bottom - top).max(0.0),
                    ));
                    if decorations.signs && *kind != LineKind::Padding {
                        rects.push(Rect::new(
                            RectKind::Sign(*kind),
                            gutter.decorations_left,
                            y_of(l.row),
                            gutter.decorations_width,
                            m.line_height,
                        ));
                    }
                }
            }
        }
    }
    // Collapsed headers: `.folded-background` over the text area.
    let regions = editor.folding().regions();
    let header = |buffer_row: u32| {
        regions
            .binary_search_by_key(&buffer_row, |r| r.start)
            .ok()
            .map(|i| &regions[i])
    };
    if state.fold_highlight {
        for l in lines.iter().filter(|l| in_view(l.row)) {
            if l.buffer_row.and_then(header).is_some_and(|r| r.collapsed) {
                rects.push(Rect::new(
                    RectKind::FoldedBackground,
                    text_x,
                    y_of(l.row),
                    (content_right - text_x).max(0.0),
                    m.line_height,
                ));
            }
        }
    }
    // Current line (VS Code `$zt`): the content overlay needs every selection empty, the
    // margin one ignores the selections; "only when focus" asks for the editor's focus.
    let line_focus = !state.line_highlight_only_when_focus || state.focused;
    let content_on = matches!(
        state.line_highlight,
        RenderLineHighlight::Line | RenderLineHighlight::All
    ) && sels.iter().all(|s| s.is_empty())
        && line_focus;
    let margin_on = matches!(
        state.line_highlight,
        RenderLineHighlight::Gutter | RenderLineHighlight::All
    ) && line_focus;
    if content_on || margin_on {
        // The cursors' own rows (`current-line-exact`).
        let mut exact: Vec<u32> = Vec::new();
        for s in touching() {
            if let Some(ix) = line_at(s.head, s.affinity) {
                let row = lines[ix].row;
                if in_view(row) && !exact.contains(&row) {
                    exact.push(row);
                }
            }
        }
        // With viewport wrapping every row of a cursor's line is highlighted.
        let rope = editor.rope();
        let on_cursor_line = |l: &DisplayLine| {
            let Some(r) = l.buffer_row else { return false };
            let range = rope.line_range(r as usize);
            let first = sels.partition_point(|s| s.end() < range.start);
            sels[first..]
                .iter()
                .take_while(|s| s.start() <= range.end)
                .any(|s| s.head >= range.start && s.head <= range.end)
        };
        let content_width = m.scroll_width(line_count, state.max_line_width);
        for l in lines.iter().filter(|l| in_view(l.row)) {
            let is_exact = exact.contains(&l.row);
            if !is_exact && !(state.viewport_wrapping && on_cursor_line(l)) {
                continue;
            }
            let y = y_of(l.row);
            if content_on {
                rects.push(Rect::new(
                    RectKind::CurrentLine,
                    text_x,
                    y,
                    (content_right - text_x).max(0.0),
                    m.line_height,
                ));
            }
            if margin_on {
                rects.push(Rect::new(
                    RectKind::CurrentLineMargin,
                    0.0,
                    y,
                    text_x,
                    m.line_height,
                ));
            }
            if is_exact && state.line_highlight_border {
                if content_on {
                    rects.push(Rect::new(
                        RectKind::CurrentLineBorder {
                            margin: false,
                            no_right: false,
                        },
                        origin_x,
                        y,
                        content_width.max(m.content_width(line_count)),
                        m.line_height,
                    ));
                }
                if margin_on {
                    rects.push(Rect::new(
                        RectKind::CurrentLineBorder {
                            margin: true,
                            no_right: content_on,
                        },
                        0.0,
                        y,
                        text_x,
                        m.line_height,
                    ));
                }
            }
        }
    }
    // Selections, VS Code `SelectionsOverlay` with `roundedSelection`.
    let mut mains = Vec::new();
    let several = sels.len() > 1;
    for s in touching().filter(|s| !s.is_empty()) {
        let mut sel_rows: Vec<SelRow> = Vec::new();
        for (ix, l) in lines.iter().enumerate() {
            let (start, end) = (l.buffer_start, ends[ix]);
            if s.end() < start || s.start() > end {
                continue;
            }
            // A selection that only touches a wrap boundary has nothing on the row it does
            // not cover.
            if (l.wrap_index > 0 && s.end() <= start) || (l.continues && s.start() >= end) {
                continue;
            }
            let a = s.start().max(start) - start;
            let b = s.end().min(end) - start;
            let x0 = measure.x_for_index(l, l.text_index(a));
            let mut x1 = measure.x_for_index(l, l.text_index(b));
            // A selected line break shows as one typical half-width char.
            if s.end() > end && !l.continues {
                x1 += m.digit_width;
            }
            let left = x0.round();
            sel_rows.push(SelRow {
                line: ix,
                left,
                right: left + (x1 - x0).round(),
            });
        }
        let edges = selection_edges(&sel_rows, m.digit_width / 4.0);
        let visible: Vec<usize> = (0..sel_rows.len())
            .filter(|&i| in_view(lines[sel_rows[i].line].row))
            .collect();
        let (Some(&first), Some(&last)) = (visible.first(), visible.last()) else {
            continue;
        };
        for &i in &visible {
            let r = &sel_rows[i];
            let [start_top, start_bottom, end_top, end_bottom] = edges[i];
            // Several selections: each is inset 1px at its first and last row.
            let top = if several && i == first { 1.0 } else { 0.0 };
            let bottom = if several && i != first && i == last {
                1.0
            } else {
                0.0
            };
            let y = y_of(lines[r.line].row) + top;
            let h = m.line_height - top - bottom;
            let piece = |kind, x: f32| Rect::new(kind, origin_x + x, y, ROUNDED_PIECE_WIDTH, h);
            let radius = |on: bool| if on { SELECTION_RADIUS } else { 0.0 };
            if start_top == Edge::Inner || start_bottom == Edge::Inner {
                let x = r.left - ROUNDED_PIECE_WIDTH;
                rects.push(piece(RectKind::Selection, x));
                rects.push(Rect {
                    radii: Corners {
                        top_right: radius(start_top == Edge::Inner),
                        bottom_right: radius(start_bottom == Edge::Inner),
                        ..Corners::default()
                    },
                    ..piece(RectKind::SelectionCutout, x)
                });
            }
            if end_top == Edge::Inner || end_bottom == Edge::Inner {
                rects.push(piece(RectKind::Selection, r.right));
                rects.push(Rect {
                    radii: Corners {
                        top_left: radius(end_top == Edge::Inner),
                        bottom_left: radius(end_bottom == Edge::Inner),
                        ..Corners::default()
                    },
                    ..piece(RectKind::SelectionCutout, r.right)
                });
            }
            if r.right > r.left {
                mains.push(Rect {
                    radii: Corners {
                        top_left: radius(start_top == Edge::Outer),
                        top_right: radius(end_top == Edge::Outer),
                        bottom_right: radius(end_bottom == Edge::Outer),
                        bottom_left: radius(start_bottom == Edge::Outer),
                    },
                    ..Rect::new(
                        RectKind::Selection,
                        origin_x + r.left,
                        y,
                        r.right - r.left,
                        h,
                    )
                });
            }
        }
    }
    rects.append(&mut mains);
    // A buffer range's piece on each row (a covered line break adds a half-width sliver).
    let range_rects = |r: &Range<usize>, kind: RectKind, rects: &mut Vec<Rect>| {
        for (ix, l) in lines.iter().enumerate() {
            let (start, end) = (l.buffer_start, ends[ix]);
            if !in_view(l.row)
                || r.end < start
                || r.start > end
                || (r.end == start && r.start < start)
            {
                continue;
            }
            let x0 = measure.x_for_index(l, l.text_index(r.start.max(start) - start));
            let mut x1 = measure.x_for_index(l, l.text_index(r.end.min(end) - start));
            if r.end > end && !l.continues {
                x1 += m.digit_width;
            }
            if x1 > x0 {
                rects.push(Rect::new(
                    kind,
                    origin_x + x0,
                    y_of(l.row),
                    x1 - x0,
                    m.line_height,
                ));
            }
        }
    };
    // The other occurrences of the selected text (`.selectionHighlight`), over the selections.
    let begin = state
        .selection_highlights
        .partition_point(|r| r.end < first_byte);
    for r in state.selection_highlights[begin..]
        .iter()
        .take_while(|r| !lines.is_empty() && r.start <= last_byte)
    {
        range_rects(r, RectKind::SelectionHighlight, &mut rects);
    }
    // Indent guides (VS Code `IndentGuidesOverlay`), after the selections.
    if state.guides.indentation && state.guides.space_width > 0.0 {
        indent_guide_rects(
            editor,
            lines,
            state,
            m,
            origin_x,
            content_right,
            &y_of,
            &mut rects,
        );
    }
    // Find decorations paint over the selections (VS Code's `DecorationsOverlay` comes after
    // `SelectionsOverlay`): a range highlight's and the Find in Selection scope's whole
    // lines, then each match clipped to its rows (a matched line break adds a half-width
    // sliver).
    let whole_lines = (state.range_highlight.iter())
        .map(|r| (RectKind::RangeHighlight, r))
        .chain(state.find_scope.iter().map(|r| (RectKind::FindScope, r)));
    for (kind, scope) in whole_lines {
        for (ix, l) in lines.iter().enumerate() {
            if in_view(l.row) && scope.start <= ends[ix] && scope.end >= l.buffer_start {
                rects.push(Rect::new(
                    kind,
                    text_x,
                    y_of(l.row),
                    (content_right - text_x).max(0.0),
                    m.line_height,
                ));
            }
        }
    }
    if !state.paints.is_empty() && !lines.is_empty() {
        for p in editor.painted().iter() {
            if p.range.start > last_byte {
                break;
            }
            let Some(paint) = state.paints.get(p.paint as usize) else {
                continue;
            };
            if p.range.end < first_byte || !paint.draws_a_box() {
                continue;
            }
            let kind = RectKind::Painted(p.paint);
            if !paint.whole_line {
                range_rects(&p.range, kind, &mut rects);
                continue;
            }
            for (ix, l) in lines.iter().enumerate() {
                if in_view(l.row) && p.range.start <= ends[ix] && p.range.end >= l.buffer_start {
                    let width = (content_right - text_x).max(0.0);
                    rects.push(Rect::new(kind, text_x, y_of(l.row), width, m.line_height));
                }
            }
        }
    }
    let begin = decorations
        .text
        .partition_point(|(r, _)| r.end < first_byte);
    for (r, kind) in decorations.text[begin..]
        .iter()
        .take_while(|(r, _)| !lines.is_empty() && r.start <= last_byte)
    {
        range_rects(r, RectKind::Text(*kind), &mut rects);
    }
    // Occurrence highlights go under the find matches.
    let begin = state
        .word_highlights
        .partition_point(|(r, _)| r.end < first_byte);
    for (r, k) in state.word_highlights[begin..]
        .iter()
        .take_while(|(r, _)| !lines.is_empty() && r.start <= last_byte)
    {
        let kind = match k {
            WordHighlight::Read => RectKind::WordHighlight,
            WordHighlight::Write => RectKind::WordHighlightStrong,
            WordHighlight::Text => RectKind::WordHighlightText,
        };
        range_rects(r, kind, &mut rects);
    }
    let begin = state.find_matches.partition_point(|r| r.end < first_byte);
    for r in state.find_matches[begin..]
        .iter()
        .take_while(|r| !lines.is_empty() && r.start <= last_byte)
    {
        let kind = if state.current_match.as_ref() == Some(r) {
            RectKind::CurrentFindMatch
        } else {
            RectKind::FindMatch
        };
        range_rects(r, kind, &mut rects);
    }
    // The matched brackets (`.bracket-match`), after the find matches.
    for p in state.bracket_match.iter() {
        for r in [&p.open, &p.close] {
            if !lines.is_empty() && r.end >= first_byte && r.start <= last_byte {
                range_rects(r, RectKind::BracketMatch, &mut rects);
            }
        }
    }
    // Ranges the peek widget and the like mark, drawn like find matches.
    let begin = state.highlights.partition_point(|r| r.end < first_byte);
    for r in state.highlights[begin..]
        .iter()
        .take_while(|r| !lines.is_empty() && r.start <= last_byte)
    {
        range_rects(r, RectKind::MatchHighlight, &mut rects);
    }
    // Quick diff marks, a row at a time like VS Code's line decorations.
    let mark_x = gutter.decorations_left + QUICK_DIFF_LEFT;
    if let (Some(first_buf), Some(last_buf)) = visible_buf {
        let begin = decorations
            .marks
            .partition_point(|mark| mark.rows.end <= first_buf);
        for mark in decorations.marks[begin..]
            .iter()
            .take_while(|mark| mark.rows.start <= last_buf)
        {
            editor
                .decoration_checks_counter()
                .set(editor.decoration_checks() + 1);
            let kind = RectKind::QuickDiff {
                kind: mark.kind,
                secondary: mark.secondary,
            };
            for l in lines.iter().filter(|l| in_view(l.row)) {
                if !l.buffer_row.is_some_and(|r| mark.rows.contains(&r)) {
                    continue;
                }
                let y = y_of(l.row);
                rects.push(if mark.kind == QuickDiffKind::Deleted {
                    Rect::new(
                        kind,
                        mark_x,
                        y + m.line_height - QUICK_DIFF_DELETED_HEIGHT / 2.0,
                        QUICK_DIFF_DELETED_WIDTH,
                        QUICK_DIFF_DELETED_HEIGHT,
                    )
                } else {
                    Rect::new(kind, mark_x, y, QUICK_DIFF_WIDTH, m.line_height)
                });
            }
        }
    }
    // Snippet placeholders: `.snippet-placeholder { min-width: 2px }`.
    for p in editor.snippet_placeholders() {
        let kind = if p.is_final {
            RectKind::SnippetFinalTabstop
        } else {
            RectKind::SnippetTabstop
        };
        let r = &p.range;
        for (ix, l) in lines.iter().enumerate() {
            let (start, end) = (l.buffer_start, ends[ix]);
            if !in_view(l.row) || r.end < start || r.start > end {
                continue;
            }
            let x0 = measure.x_for_index(l, l.text_index(r.start.max(start) - start));
            let x1 = measure.x_for_index(l, l.text_index(r.end.min(end) - start));
            rects.push(Rect::new(
                kind,
                origin_x + x0,
                y_of(l.row),
                (x1 - x0).max(2.0),
                m.line_height,
            ));
        }
    }
    // Inlay hints' backgrounds. With `editor.inlayHints.padding` the label gets
    // `padding: 1px max(1, fontSize/4)px` and `border-radius: fontSize/4` (whole pixels);
    // without it neither. The following text is not pushed aside by the padding: the box
    // grows over it.
    let hint_size = if state.inlay_font_size > 0.0 {
        state.inlay_font_size
    } else {
        m.line_height / 1.5
    };
    for l in lines.iter().filter(|l| in_view(l.row)) {
        for span in &l.injected {
            if let InjectStyle::Painted(n) = span.style
                && state
                    .paints
                    .get(n as usize)
                    .is_some_and(|p| p.draws_a_box())
            {
                let x0 = measure.x_for_index(l, span.text_range.start);
                let x1 = measure.x_for_index(l, span.text_range.end);
                rects.push(Rect::new(
                    RectKind::Painted(n),
                    origin_x + x0,
                    y_of(l.row),
                    (x1 - x0).max(0.0),
                    m.line_height,
                ));
            }
            let InjectStyle::Inlay {
                kind,
                padding,
                first,
                last,
            } = span.style
            else {
                continue;
            };
            let x0 = measure.x_for_index(l, span.text_range.start);
            let x1 = measure.x_for_index(l, span.text_range.end);
            if x1 <= x0 {
                continue;
            }
            let side = if padding {
                (hint_size / 4.0).trunc().max(1.0)
            } else {
                0.0
            };
            // The first part carries the left padding and rounding, the last the right.
            let (left, right) = (
                if first { side } else { 0.0 },
                if last { side } else { 0.0 },
            );
            let radius = if padding {
                (hint_size / 4.0).trunc()
            } else {
                0.0
            };
            let (r_left, r_right) = (
                if first { radius } else { 0.0 },
                if last { radius } else { 0.0 },
            );
            let height =
                ((hint_size * 1.2).round() + if padding { 2.0 } else { 0.0 }).min(m.line_height);
            let top = y_of(l.row) + ((m.line_height - height) / 2.0).floor();
            rects.push(Rect {
                radii: Corners {
                    top_left: r_left,
                    top_right: r_right,
                    bottom_right: r_right,
                    bottom_left: r_left,
                },
                ..Rect::new(
                    RectKind::InlayBackground(kind),
                    origin_x + x0 - left,
                    top,
                    x1 - x0 + left + right,
                    height,
                )
            });
        }
    }
    // The text area in text coordinates, so a mark costs by what shows of it.
    let visible_x = (scroll_x, scroll_x + (m.width - text_x).max(0.0));
    let squiggles = squiggles(editor, lines, &ends, m, measure, visible_x, |row| {
        in_view(row).then(|| y_of(row))
    })
    .into_iter()
    .map(|s| SquiggleMark {
        x: origin_x + s.x,
        ..s
    })
    .collect();
    // Rulers (`.view-ruler`): over the line and selection overlays, under the text.
    if state.rulers.char_width > 0.0 {
        for mark in &state.rulers.marks {
            let x = origin_x + mark.column as f32 * state.rulers.char_width;
            if x >= text_x && x < content_right {
                rects.push(Rect::new(
                    RectKind::Ruler { color: mark.color },
                    x,
                    0.0,
                    1.0,
                    m.height,
                ));
            }
        }
    }
    // Cursors (`Flt._prepareRender`): the style decides the box; a blinking-off phase draws
    // none of them.
    let mut cursor_glyphs = Vec::new();
    if state.focused && state.cursor_visible {
        let rope = editor.rope();
        for s in touching() {
            let Some(ix) = line_at(s.head, s.affinity) else {
                continue;
            };
            let l = &lines[ix];
            if !in_view(l.row) {
                continue;
            }
            let y = y_of(l.row);
            // VS Code places the cursor at the rounded left of its position.
            let x0 = measure.x_for_index(l, l.text_index(s.head - l.buffer_start));
            let left = x0.round();
            let grapheme = editor.grapheme_at(s.head);
            let glyph = |cursor_glyphs: &mut Vec<CursorGlyph>| {
                if !grapheme.is_empty() {
                    cursor_glyphs.push(CursorGlyph {
                        row: l.row,
                        x: origin_x + left,
                        y,
                        text: rope.slice(grapheme.clone()).into_owned(),
                    });
                }
            };
            match state.cursor_style {
                CursorStyle::Line | CursorStyle::LineThin => {
                    let line = state.cursor_style == CursorStyle::Line;
                    let width = if line { m.cursor_width } else { 1.0 };
                    // A bar of 2px or more starts a pixel left of the character.
                    let shift = if width >= 2.0 && left >= 1.0 {
                        1.0
                    } else {
                        0.0
                    };
                    rects.push(Rect::new(
                        RectKind::Cursor,
                        origin_x + left - shift,
                        y,
                        width,
                        m.line_height,
                    ));
                    if line && width > 2.0 {
                        glyph(&mut cursor_glyphs);
                    }
                }
                style => {
                    // The grapheme's width, a typical character for a tab, a line end or
                    // anything under a pixel.
                    let measured = if grapheme.is_empty() {
                        0.0
                    } else {
                        measure.x_for_index(l, l.text_index(grapheme.end - l.buffer_start)) - x0
                    };
                    let tab = !grapheme.is_empty() && rope.slice(grapheme.clone()) == "\t";
                    let w = if tab || measured < 1.0 {
                        state.char_width
                    } else {
                        measured
                    };
                    let (kind, top, h) = match style {
                        CursorStyle::BlockOutline => (RectKind::CursorOutline, 0.0, m.line_height),
                        CursorStyle::Underline => (RectKind::Cursor, m.line_height - 2.0, 2.0),
                        CursorStyle::UnderlineThin => (RectKind::Cursor, m.line_height - 1.0, 1.0),
                        _ => (RectKind::Cursor, 0.0, m.line_height),
                    };
                    rects.push(Rect::new(kind, origin_x + left, y + top, w, h));
                    if style == CursorStyle::Block {
                        glyph(&mut cursor_glyphs);
                    }
                }
            }
        }
    }
    if let Some(pos) = state.dnd_target
        && let Some(li) = line_of(pos)
    {
        let l = lines[li];
        if in_view(l.row) {
            let left = measure
                .x_for_index(l, l.text_index(pos - l.buffer_start))
                .round();
            rects.push(Rect::new(
                RectKind::DndTarget,
                origin_x + left,
                y_of(l.row),
                2.0,
                m.line_height,
            ));
        }
    }
    // Scrollbar: content is every row plus a viewport below the last (scrollBeyondLastLine).
    let content = scroll_height(editor, m, state.max_line_width);
    if let Some((h, y)) = slider(m.height, 0.0, content, scroll * m.line_height) {
        rects.push(Rect::slider(
            RectKind::ScrollbarThumb,
            m.width - SCROLLBAR_WIDTH,
            y,
            SCROLLBAR_WIDTH,
            h,
        ));
    }
    // Horizontal: the text area's width, less the vertical scrollbar's (VS Code
    // `oppositeScrollbarSize`), over the scroll width.
    let visible = m.content_width(line_count);
    let scroll_width = m.scroll_width(line_count, state.max_line_width);
    if let Some((w, x)) = slider(visible, SCROLLBAR_WIDTH, scroll_width, scroll_x) {
        rects.push(Rect::slider(
            RectKind::HorizontalScrollbarThumb,
            text_x + x,
            m.height - HORIZONTAL_SCROLLBAR_HEIGHT,
            w,
            HORIZONTAL_SCROLLBAR_HEIGHT,
        ));
    }
    // The folding controls: one per visible row that starts a region.
    let controls =
        m.folding && editor.folding_enabled() && state.fold_controls != ShowFoldingControls::Never;
    let font_size = if state.font_size > 0.0 {
        state.font_size
    } else {
        m.line_height / 1.5
    };
    let fold_marks: Vec<FoldMark> = lines
        .iter()
        .filter(|l| controls && l.wrap_index == 0 && in_view(l.row))
        .filter_map(|l| {
            let region = header(l.buffer_row?)?;
            Some(FoldMark {
                row: l.row,
                y: y_of(l.row),
                x_center: gutter.decorations_left + 2.0 + gutter.decorations_width / 2.0,
                size: 1.4 * font_size,
                collapsed: region.collapsed,
                manual: region.source == FoldSource::Manual,
                visible: region.collapsed
                    || state.fold_controls == ShowFoldingControls::Always
                    || state.fold.controls_hover,
            })
        })
        .collect();
    // What the minimap tints and paints over its characters: not built while it is hidden
    // (`autohide`), and kept while its inputs are the same.
    let (minimap_marks, minimap_decos): (Rc<[MinimapMark]>, Rc<[MinimapDeco]>) =
        match (&minimap, state.minimap_hidden) {
            (Some(mm), false) => {
                let build = || minimap_overlays(editor, mm, m, total, sels, regions, state);
                match &state.minimap_cache {
                    Some(cache) => {
                        let key = MinimapKey::new(editor, mm, m, total, state);
                        cache.get(key, build)
                    }
                    None => {
                        let (marks, decos) = build();
                        (marks.into(), decos.into())
                    }
                }
            }
            _ => (Rc::from([]), Rc::from([])),
        };
    let zones = editor
        .zones_between(scroll, scroll + m.height / m.line_height)
        .into_iter()
        .map(|z| ZoneRect {
            id: z.id,
            y: (z.top - scroll) * m.line_height,
            h: z.rows * m.line_height,
            arrow: z.arrow.and_then(|offset| {
                let l = lines[line_of(offset)?];
                let mut col = offset - l.buffer_start;
                // VS Code moves an arrow at column 1 to column 2.
                if col == 0 {
                    col = l.text.chars().next().map_or(0, char::len_utf8);
                }
                let x = measure.x_for_index(l, l.text_index(col)).round();
                Some(origin_x + x)
            }),
        })
        .filter(|z| z.y < m.height && z.y + z.h > 0.0)
        .collect();
    RenderPlan {
        paints: state.paints.clone(),
        minimap,
        fold_marks,
        minimap_marks,
        minimap_decos,
        rows,
        rects,
        squiggles,
        zones,
        number_right,
        number_left: m.gutter(line_count).line_numbers_left,
        text_x,
        scroll_x,
        sticky: None,
        overview: None,
        whitespace,
        cursor_glyphs,
        space_width: state.whitespace.space_width,
    }
}

/// VS Code's error, warning and info squiggle: a 6 × 3 image of three polygons, repeated
/// along the bottom from the decoration's left.
const SQUIGGLE_TILE: [&[(f32, f32)]; 3] = [
    &[(5.5, 0.0), (2.5, 3.0), (1.1, 3.0), (4.1, 0.0)],
    &[(4.0, 0.0), (6.0, 2.0), (6.0, 0.6), (5.4, 0.0)],
    &[(0.0, 2.0), (1.0, 3.0), (2.4, 3.0), (0.0, 0.6)],
];
const SQUIGGLE_TILE_WIDTH: f32 = 6.0;
/// The hint's 12 × 3 image (not repeated): dots of radius 1 at these x, y 1.
const HINT_DOTS: [f32; 3] = [1.0, 5.0, 9.0];

impl SquiggleMark {
    /// The zigzag's polygons in absolute pixels; the last tile runs past `x + w`, so the
    /// painter clips to the mark.
    pub fn polygons(&self) -> Vec<Vec<(f32, f32)>> {
        let tiles = (self.w / SQUIGGLE_TILE_WIDTH).ceil().max(0.0) as usize;
        (0..tiles)
            .flat_map(|i| {
                let dx = self.x + i as f32 * SQUIGGLE_TILE_WIDTH;
                SQUIGGLE_TILE.iter().map(move |poly| {
                    poly.iter()
                        .map(|&(px, py)| (dx + px, self.y + py))
                        .collect()
                })
            })
            .collect()
    }

    /// The hint's dot centres (radius 1) that show within the mark.
    pub fn dots(&self) -> Vec<(f32, f32)> {
        HINT_DOTS
            .iter()
            .filter(|&&cx| cx - 1.0 < self.w)
            .map(|&cx| (self.x + cx, self.y + 1.0))
            .collect()
    }
}

/// Each visible row's part of each squiggled diagnostic (VS Code
/// `DecorationsOverlay._renderNormalDecoration` with `showIfCollapsed`: a part narrower than
/// a typical half-width char grows to one, centred), x from the text start, sorted by
/// z-index. `row_y` is a row's top, `None` when it is out of view.
fn squiggles(
    editor: &Editor,
    lines: &[&DisplayLine],
    ends: &[usize],
    m: &Metrics,
    measure: &dyn LineMeasure,
    visible_x: (f32, f32),
    row_y: impl Fn(u32) -> Option<f32>,
) -> Vec<SquiggleMark> {
    let (Some(first), Some(&last)) = (lines.first(), ends.last()) else {
        return Vec::new();
    };
    let first = first.buffer_start;
    let checks = editor.diagnostic_checks_counter();
    let mut marks: Vec<(u8, SquiggleMark)> = Vec::new();
    editor.for_each_diagnostic_near(first, last, |d| {
        checks.set(checks.get() + 1);
        if d.range.end < first || d.range.start > last {
            return;
        }
        let Some(kind) = d.squiggle else { return };
        for (ix, l) in lines.iter().enumerate() {
            let (start, end) = (l.buffer_start, ends[ix]);
            let Some(y) = row_y(l.row) else { continue };
            if d.range.end < start || d.range.start > end {
                continue;
            }
            // A range ending at the start of a later line stops at the previous line's end
            // (VS Code, for `showIfCollapsed` decorations with `endColumn === 1`).
            if d.range.end == start && d.range.start < start {
                continue;
            }
            // And one starting at a break lies wholly on the next row.
            if l.continues && d.range.start >= end && d.range.end > d.range.start {
                continue;
            }
            let x0 = measure.x_for_index(l, l.text_index(d.range.start.max(start) - start));
            let x1 = measure.x_for_index(l, l.text_index(d.range.end.min(end) - start));
            let (mut x, mut w) = (x0.round(), (x1 - x0).round());
            if w < m.digit_width {
                let center = (x + w / 2.0).round();
                x = (center - m.digit_width / 2.0).round().max(0.0);
                w = m.digit_width;
            }
            let Some((x, w)) = cull(kind, x, w, visible_x) else {
                continue;
            };
            marks.push((
                d.z,
                SquiggleMark {
                    kind,
                    x,
                    y: y + m.line_height - SQUIGGLE_HEIGHT,
                    w,
                },
            ));
        }
    });
    marks.sort_by_key(|(z, _)| *z);
    marks.into_iter().map(|(_, s)| s).collect()
}

/// The part of a mark worth painting: what falls inside `visible` (text coordinates), or
/// `None` when none of it does. The left edge moves by whole periods of the zigzag (6px) and
/// the unnecessary dashes (4px), so the pattern keeps its phase; the hint's three dots are
/// only dropped when out of view, since they are not repeated.
fn cull(kind: Squiggle, x: f32, w: f32, visible: (f32, f32)) -> Option<(f32, f32)> {
    const PERIOD: f32 = 12.0;
    let end = x + w;
    if end <= visible.0 || x >= visible.1 {
        return None;
    }
    if kind == Squiggle::Hint {
        return Some((x, w));
    }
    let left = if x < visible.0 {
        x + ((visible.0 - x) / PERIOD).floor() * PERIOD
    } else {
        x
    };
    Some((left, end.min(visible.1 + PERIOD) - left))
}

/// `[start top, start bottom, end top, end bottom]` for each row of one selection, from its
/// neighbour rows (VS Code `_enrichVisibleRangesWithStyle`; `tolerance` is a quarter of the
/// typical half-width char). A row with no neighbour on a side is `Outer` there.
fn selection_edges(rows: &[SelRow], tolerance: f32) -> Vec<[Edge; 4]> {
    let near = |a: f32, b: f32| (a - b).abs() < tolerance;
    (0..rows.len())
        .map(|i| {
            let (p, m) = (rows[i].left, rows[i].right);
            let mut e = [Edge::Outer; 4];
            if let Some(prev) = i.checked_sub(1).map(|j| &rows[j]) {
                let (v, b) = (prev.left, prev.right);
                e[0] = if near(p, v) {
                    Edge::Flush
                } else if p > v {
                    Edge::Inner
                } else {
                    Edge::Outer
                };
                e[2] = if near(m, b) {
                    Edge::Flush
                } else if v < m && m < b {
                    Edge::Inner
                } else {
                    Edge::Outer
                };
            }
            if let Some(next) = rows.get(i + 1) {
                let (v, b) = (next.left, next.right);
                e[1] = if near(p, v) {
                    Edge::Flush
                } else if v < p && p < b {
                    Edge::Inner
                } else {
                    Edge::Outer
                };
                e[3] = if near(m, b) {
                    Edge::Flush
                } else if m < b {
                    Edge::Inner
                } else {
                    Edge::Outer
                };
            }
            e
        })
        .collect()
}

/// VS Code `ScrollbarState._computeValues` (no arrows): the slider's `(size, position)` for a
/// scrollbar `visible` long, `opposite` of it taken by the other scrollbar, over content
/// `scroll_size` long scrolled by `position`; `None` when the content fits.
pub fn slider(visible: f32, opposite: f32, scroll_size: f32, position: f32) -> Option<(f32, f32)> {
    let (available, size, ratio) = slider_size_and_ratio(visible, opposite, scroll_size)?;
    let at = (position * ratio)
        .round()
        .clamp(0.0, (available - size).max(0.0));
    Some((size, at))
}

/// VS Code `getDesiredScrollPositionFromDelta` (and `FromOffset`, given the pointer less half
/// the slider): the scroll position that puts the slider of [`slider`] at `slider_position`.
/// Not clamped; 0 when the content fits.
pub fn scroll_for_slider(
    visible: f32,
    opposite: f32,
    scroll_size: f32,
    slider_position: f32,
) -> f32 {
    match slider_size_and_ratio(visible, opposite, scroll_size) {
        Some((_, _, ratio)) if ratio > 0.0 => (slider_position / ratio).round(),
        _ => 0.0,
    }
}

/// `(available, slider size, slider ratio)`, or `None` when the content fits.
fn slider_size_and_ratio(visible: f32, opposite: f32, scroll_size: f32) -> Option<(f32, f32, f32)> {
    let available = (visible - opposite).max(0.0);
    if !(scroll_size > 0.0 && scroll_size > visible) {
        return None;
    }
    let size = MIN_THUMB
        .max((visible * available / scroll_size).floor())
        .round();
    let ratio = (available - size) / (scroll_size - visible);
    Some((available, size, ratio))
}

/// Byte length of the buffer text behind `l`, from its start (not just its rendered part): to
/// the end of the line, or to the break of a row that continues.
fn line_full_len(editor: &Editor, l: &DisplayLine) -> usize {
    match l.buffer_row {
        Some(_) if l.continues => editor
            .display_map()
            .row_range(&editor.rope(), l.row)
            .end
            .saturating_sub(l.buffer_start),
        Some(r) => editor
            .rope()
            .line_range(r as usize)
            .end
            .saturating_sub(l.buffer_start),
        None => l.buffer_len,
    }
}

impl RenderPlan {
    /// Stable text form for snapshot tests.
    pub fn snapshot(&self) -> String {
        let mut out = format!(
            "text_x={:.1} numbers_right={:.1}",
            self.text_x, self.number_right
        );
        if self.scroll_x != 0.0 {
            let _ = write!(out, " scroll_x={:.1}", self.scroll_x);
        }
        out.push('\n');
        for r in &self.rows {
            let runs: Vec<String> = r
                .runs
                .iter()
                .map(|run| {
                    format!(
                        "{}:{}{}{}{}{}{}{}{}",
                        run.len,
                        run.highlight.map(|h| h.name()).unwrap_or("-"),
                        if run.underline { "_" } else { "" },
                        if run.faded { "~" } else { "" },
                        if run.struck { "/" } else { "" },
                        if run.link { "@" } else { "" },
                        run.semantic.map(|n| format!("${n}")).unwrap_or_default(),
                        if run.inject.is_some() { "+" } else { "" },
                        match run.bracket {
                            Some(BracketClass::Level(n)) => format!("#{n}"),
                            Some(BracketClass::Unexpected) => "#!".to_string(),
                            None => String::new(),
                        }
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
            let _ = write!(
                out,
                "{:?} x={:.1} y={:.1} w={:.1} h={:.1}",
                q.kind, q.x, q.y, q.w, q.h
            );
            let c = q.radii;
            if !c.is_zero() {
                let _ = write!(
                    out,
                    " r={}/{}/{}/{}",
                    c.top_left, c.top_right, c.bottom_right, c.bottom_left
                );
            }
            out.push('\n');
        }
        for s in &self.squiggles {
            let _ = writeln!(
                out,
                "Squiggle {:?} x={:.1} y={:.1} w={:.1}",
                s.kind, s.x, s.y, s.w
            );
        }
        for z in &self.zones {
            let _ = write!(out, "Zone {} y={:.1} h={:.1}", z.id.0, z.y, z.h);
            if let Some(x) = z.arrow {
                let _ = write!(out, " arrow={x:.1}");
            }
            out.push('\n');
        }
        out
    }
}
