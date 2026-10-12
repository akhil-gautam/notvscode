//! `TerminalElement`: prepaint fits the grid to the pane and shapes each row; paint draws
//! backgrounds → the block cursor → glyphs (each at its cell's device-pixel position, the
//! way xterm.js's WebGL renderer places them) → underlines → the other cursor shapes.
use crate::{TerminalStyle, TerminalView, style::hsla, view::Measured};
use gpui::{
    App, Bounds, ContentMask, DispatchPhase, Element, ElementId, ElementInputHandler, Entity, Font,
    FontFeatures, FontStyle, GlobalElementId, Hsla, IntoElement, LayoutId, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, ShapedLine, SharedString, StrikethroughStyle, Style,
    TextRun, UnderlineStyle, Window, fill, font, point, px, relative, size,
};
use nv_terminal::{
    frame::{Frame, FrameCell, FrameCursor, FrameCursorShape, Underline},
    links::TerminalLink,
    metrics::{PADDING_LEFT, PADDING_TOP, SCROLLBAR_WIDTH},
    search::Match,
};
use std::sync::Arc;

pub struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    pub fn new(view: Entity<TerminalView>) -> Self {
        Self { view }
    }
}

/// The grid's top-left inside the pane: after `.xterm`'s padding.
pub(crate) fn content_origin(bounds: Bounds<Pixels>) -> gpui::Point<Pixels> {
    point(
        bounds.origin.x + px(PADDING_LEFT),
        bounds.origin.y + px(PADDING_TOP),
    )
}

/// A cell's font. Without `terminal.integrated.fontLigatures.enabled` ligatures and
/// contextual alternates are off, as in xterm.js, which draws each cell on its own.
pub(crate) fn cell_font(style: &TerminalStyle, bold: bool, italic: bool) -> Font {
    let mut f = font(style.font_family.clone());
    if !style.font_ligatures {
        f.features = FontFeatures(Arc::new(vec![("calt".into(), 0), ("liga".into(), 0)]));
    }
    f.weight = if bold {
        style.font_weight_bold
    } else {
        style.font_weight
    };
    if italic {
        f.style = FontStyle::Italic;
    }
    f
}

/// One shaped row and, for each byte of its text, the column it belongs to.
struct ShapedRow {
    line: ShapedLine,
    byte_cols: Vec<usize>,
}

pub struct Prepaint {
    frame: Frame,
    rows: Vec<Option<ShapedRow>>,
    measured: Measured,
    style: TerminalStyle,
    /// The cursor to draw (`None` while blinked off or hidden).
    cursor: Option<FrameCursor>,
    link: Option<TerminalLink>,
    /// The IME composition, shaped, drawn over the cursor.
    marked: Option<ShapedLine>,
    /// The scrollbar slider (shown while hovered or after a wheel scroll).
    slider: Option<(Bounds<Pixels>, Hsla)>,
    /// The find matches on screen: row, columns, whether it is the current match.
    matches: Vec<(usize, std::ops::RangeInclusive<usize>, bool)>,
    /// The overview ruler's ticks: the y of each, from the top of the view.
    ruler: std::rc::Rc<Vec<f32>>,
}

/// Ticks beside the scrollbar for the find matches (the overview ruler's lane).
const RULER_TICK_WIDTH: f32 = 6.0;
const RULER_TICK_HEIGHT: f32 = 2.0;

/// The matches on the screen, as `(row, columns, current)` per row they cover. `matches` is
/// sorted, so the visible ones are found by bisection.
fn visible_matches(
    matches: &[Match],
    current: Option<usize>,
    frame: &Frame,
) -> Vec<(usize, std::ops::RangeInclusive<usize>, bool)> {
    // Buffer rows: the viewport's top row is the history less the scrolled-back lines.
    let first = frame.history_size as i32 - frame.display_offset as i32;
    let last = first + frame.rows as i32 - 1;
    let from = matches.partition_point(|m| m.end.line < first);
    let mut out = Vec::new();
    for (ix, m) in matches.iter().enumerate().skip(from) {
        if m.start.line > last {
            break;
        }
        for line in m.start.line.max(first)..=m.end.line.min(last) {
            let c0 = if line == m.start.line {
                m.start.column
            } else {
                0
            };
            let c1 = if line == m.end.line {
                m.end.column
            } else {
                frame.cols.saturating_sub(1)
            };
            let row = (line - first) as usize;
            out.push((
                row,
                c0..=c1.min(frame.cols.saturating_sub(1)),
                current == Some(ix),
            ));
        }
    }
    out
}

/// One tick per pixel row of the ruler at most: the matches' lines over the whole buffer.
fn ruler_ticks(matches: &[Match], frame: &Frame, height: f32) -> Vec<f32> {
    let total = (frame.history_size + frame.rows) as f32;
    let mut ticks: Vec<f32> = Vec::new();
    for m in matches {
        let line = m.start.line.max(0) as f32;
        let y = (line / total * height).floor();
        if ticks.last() != Some(&y) {
            ticks.push(y);
        }
    }
    ticks
}

/// The ruler's ticks, kept until the matches, the buffer's size or the view's height change:
/// a frame (every cursor blink and output batch) asks for them, and walking up to 20000
/// matches each time is work for nothing.
#[derive(Default)]
pub(crate) struct RulerCache {
    /// A weak reference: the cache does not keep the list alive, and a freed list's address
    /// is never taken for a new one while this exists.
    key: Option<(std::rc::Weak<Vec<Match>>, usize, usize, u32)>,
    ticks: std::rc::Rc<Vec<f32>>,
    /// How often the ticks were computed.
    pub(crate) builds: u32,
}

impl RulerCache {
    pub(crate) fn get(
        &mut self,
        matches: &std::rc::Rc<Vec<Match>>,
        frame: &Frame,
        height: f32,
    ) -> std::rc::Rc<Vec<f32>> {
        let same = self.key.as_ref().is_some_and(|(m, history, rows, h)| {
            m.ptr_eq(&std::rc::Rc::downgrade(matches))
                && *history == frame.history_size
                && *rows == frame.rows
                && *h == height.to_bits()
        });
        if !same {
            self.ticks = std::rc::Rc::new(ruler_ticks(matches, frame, height));
            self.key = Some((
                std::rc::Rc::downgrade(matches),
                frame.history_size,
                frame.rows,
                height.to_bits(),
            ));
            self.builds += 1;
        }
        self.ticks.clone()
    }
}

/// Minimum slider height, VS Code's `ScrollbarState` `MINIMUM_SLIDER_SIZE`.
const MIN_SLIDER: f32 = 20.0;

/// The vertical slider: the viewport's share of scrollback + screen, placed by the scroll
/// position.
fn slider_bounds(bounds: Bounds<Pixels>, frame: &Frame) -> Option<Bounds<Pixels>> {
    if frame.history_size == 0 {
        return None;
    }
    let total = (frame.history_size + frame.rows) as f32;
    let h = bounds.size.height.as_f32();
    let slider = (h * frame.rows as f32 / total).max(MIN_SLIDER).min(h);
    let top_line = (frame.history_size - frame.display_offset.min(frame.history_size)) as f32;
    let y = (h - slider) * top_line / frame.history_size as f32;
    Some(Bounds::new(
        point(
            bounds.right() - px(SCROLLBAR_WIDTH),
            bounds.origin.y + px(y),
        ),
        size(px(SCROLLBAR_WIDTH), px(slider)),
    ))
}

/// Shape one row: its text up to the last visible character, in runs split where the font
/// (bold, italic) changes.
fn shape_row(
    frame: &Frame,
    row: usize,
    style: &TerminalStyle,
    window: &mut Window,
) -> Option<ShapedRow> {
    let cells: Vec<&FrameCell> = (0..frame.cols).filter_map(|c| frame.cell(row, c)).collect();
    let visible = |c: &FrameCell| !c.spacer && !c.hidden && c.ch != ' ';
    let last = cells.iter().rposition(|c| visible(c))?;
    let mut text = String::new();
    let mut byte_cols = Vec::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut run_font: Option<(bool, bool)> = None;
    for (col, cell) in cells.iter().enumerate().take(last + 1) {
        if cell.spacer {
            continue;
        }
        let start = text.len();
        let ch = if cell.hidden || cell.ch.is_control() {
            ' '
        } else {
            cell.ch
        };
        text.push(ch);
        for &z in &cell.zerowidth {
            if !z.is_control() {
                text.push(z);
            }
        }
        let len = text.len() - start;
        byte_cols.extend(std::iter::repeat_n(col, len));
        let key = (cell.bold, cell.italic);
        match runs.last_mut() {
            Some(run) if run_font == Some(key) => run.len += len,
            _ => {
                runs.push(TextRun {
                    len,
                    font: cell_font(style, cell.bold, cell.italic),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
                run_font = Some(key);
            }
        }
    }
    let line =
        window
            .text_system()
            .shape_line(SharedString::from(text), style.font_size, &runs, None);
    Some(ShapedRow { line, byte_cols })
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        self.view.update(cx, |view, _| {
            let frame = view.layout(bounds, window);
            let measured = view.measure(window);
            let style = view.style.clone();
            let rows = (0..frame.rows)
                .map(|r| shape_row(&frame, r, &style, window))
                .collect();
            let cursor = frame.cursor.filter(|c| !(c.blinking && !view.blink_on));
            view.frames += 1;
            let marked = view.marked.clone().map(|text| {
                let run = TextRun {
                    len: text.len(),
                    font: cell_font(&style, false, false),
                    // xterm.css `.composition-view` (VS Code keeps it): white on black.
                    color: gpui::white(),
                    background_color: Some(gpui::black()),
                    underline: Some(UnderlineStyle {
                        color: None,
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    strikethrough: None,
                };
                window.text_system().shape_line(
                    SharedString::from(text),
                    style.font_size,
                    &[run],
                    None,
                )
            });
            let slider = view
                .slider_shown()
                .then(|| slider_bounds(bounds, &frame))
                .flatten()
                .map(|b| (b, style.slider));
            let matches = visible_matches(&view.find_matches, view.find_current, &frame);
            let ruler = view.ruler_cache.borrow_mut().get(
                &view.find_matches,
                &frame,
                bounds.size.height.as_f32(),
            );
            Prepaint {
                matches,
                ruler,
                marked,
                slider,
                cursor,
                rows,
                measured,
                style,
                link: view.hovered_link.clone(),
                frame,
            }
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        p: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        let g = p.measured.geometry;
        let cw = g.cell_width_pt();
        let ch = g.cell_height_pt();
        let origin = content_origin(bounds);
        let cell_bounds = |row: usize, col: usize, cols: usize| {
            Bounds::new(
                point(
                    origin.x + px(col as f32 * cw),
                    origin.y + px(row as f32 * ch),
                ),
                size(px(cols as f32 * cw), px(ch)),
            )
        };
        let frame = &p.frame;
        window.paint_quad(fill(bounds, hsla(frame.background)));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Backgrounds, in runs of one colour.
            for row in 0..frame.rows {
                let mut col = 0;
                while col < frame.cols {
                    let Some(bg) = frame.cell(row, col).and_then(|c| c.bg) else {
                        col += 1;
                        continue;
                    };
                    let start = col;
                    while col < frame.cols && frame.cell(row, col).and_then(|c| c.bg) == Some(bg) {
                        col += 1;
                    }
                    window.paint_quad(fill(cell_bounds(row, start, col - start), hsla(bg)));
                }
            }
            // The find matches: the current one in its own colour, a border where the theme
            // has one.
            let colors = p.style.find;
            for (row, cols, current) in &p.matches {
                let (bg, border) = if *current {
                    (colors.current, colors.current_border)
                } else {
                    (colors.other, colors.other_border)
                };
                let rect = cell_bounds(*row, *cols.start(), cols.end() - cols.start() + 1);
                window.paint_quad(fill(rect, bg));
                if border.a > 0.0 {
                    let mut q = gpui::outline(rect, border, gpui::BorderStyle::Solid);
                    q.border_widths = gpui::Edges::all(px(1.0));
                    window.paint_quad(q);
                }
            }
            let cursor = p.cursor;
            let block = cursor.filter(|c| c.shape == FrameCursorShape::Block);
            if let Some(c) = block {
                let cols = if c.wide { 2 } else { 1 };
                window.paint_quad(fill(cell_bounds(c.row, c.col, cols), hsla(c.color)));
            }
            // Glyphs: the baseline sits a descent above the bottom of the character box.
            let baseline =
                g.char_top as f32 / g.scale + g.char_height as f32 / g.scale - p.measured.descent;
            let char_left = g.char_left as f32 / g.scale;
            for (row, shaped) in p.rows.iter().enumerate() {
                let Some(shaped) = shaped else { continue };
                // Each cell's first glyph goes at the cell's left edge; later glyphs of the
                // same cell (combining marks, ligature parts) keep their offset from it.
                let mut first_x: Vec<Option<f32>> = vec![None; frame.cols];
                for run in &shaped.line.runs {
                    for glyph in &run.glyphs {
                        let Some(&col) = shaped.byte_cols.get(glyph.index) else {
                            continue;
                        };
                        let Some(cell) = frame.cell(row, col) else {
                            continue;
                        };
                        if cell.hidden {
                            continue;
                        }
                        let gx = glyph.position.x.as_f32();
                        let first = *first_x[col].get_or_insert(gx);
                        let x = origin.x + px(col as f32 * cw + char_left + (gx - first));
                        let y = origin.y + px(row as f32 * ch + baseline);
                        let under_block = block.is_some_and(|c| {
                            c.row == row && (c.col == col || (c.wide && c.col + 1 == col))
                        });
                        let color: Hsla = if under_block {
                            hsla(block.map_or(frame.background, |c| c.text_color))
                        } else {
                            hsla(cell.fg).opacity(cell.fg_alpha)
                        };
                        let result = if glyph.is_emoji {
                            window.paint_emoji(
                                point(x, y),
                                run.font_id,
                                glyph.id,
                                p.style.font_size,
                            )
                        } else {
                            window.paint_glyph(
                                point(x, y),
                                run.font_id,
                                glyph.id,
                                p.style.font_size,
                                color,
                            )
                        };
                        if let Err(err) = result {
                            tracing::warn!(%err, "failed to paint a terminal glyph");
                        }
                    }
                }
            }
            // Underlines and strikethrough, per cell.
            let underline_y = baseline + 1.0;
            for row in 0..frame.rows {
                for col in 0..frame.cols {
                    let Some(cell) = frame.cell(row, col) else {
                        continue;
                    };
                    let width = px(if cell.wide { 2.0 * cw } else { cw });
                    let x = origin.x + px(col as f32 * cw);
                    let top = origin.y + px(row as f32 * ch);
                    let color = hsla(cell.underline_color).opacity(cell.fg_alpha);
                    let line = |window: &mut Window, dy: f32, wavy: bool| {
                        window.paint_underline(
                            point(x, top + px(underline_y + dy)),
                            width,
                            &UnderlineStyle {
                                color: Some(color),
                                thickness: px(1.0),
                                wavy,
                            },
                        );
                    };
                    match cell.underline {
                        Underline::None => {}
                        Underline::Double => {
                            line(window, 0.0, false);
                            line(window, 2.0, false);
                        }
                        Underline::Curly => line(window, 0.0, true),
                        Underline::Single | Underline::Dotted | Underline::Dashed => {
                            line(window, 0.0, false)
                        }
                    }
                    if cell.strikeout {
                        window.paint_strikethrough(
                            // Through the glyph's middle, not the (taller) cell's.
                            point(
                                x,
                                top + px((g.char_top as f32 + g.char_height as f32 / 2.0) / g.scale),
                            ),
                            width,
                            &StrikethroughStyle {
                                color: Some(hsla(cell.fg).opacity(cell.fg_alpha)),
                                thickness: px(1.0),
                            },
                        );
                    }
                }
            }
            // The hovered link is underlined in its text colour.
            if let Some(link) = &p.link {
                for (row, cols) in &link.spans {
                    let color = frame
                        .cell(*row, cols.start)
                        .map_or(frame.background, |c| c.fg);
                    window.paint_underline(
                        point(
                            origin.x + px(cols.start as f32 * cw),
                            origin.y + px(*row as f32 * ch + underline_y),
                        ),
                        px(cols.len() as f32 * cw),
                        &UnderlineStyle {
                            color: Some(hsla(color)),
                            thickness: px(1.0),
                            wavy: false,
                        },
                    );
                }
            }
            if let Some(c) = cursor.filter(|c| c.shape != FrameCursorShape::Block) {
                let cols = if c.wide { 2 } else { 1 };
                let cell = cell_bounds(c.row, c.col, cols);
                let color = hsla(c.color);
                let one = px(1.0);
                match c.shape {
                    FrameCursorShape::Line => {
                        let w = p.style.cursor_width.max(one);
                        window.paint_quad(fill(
                            Bounds::new(cell.origin, size(w, cell.size.height)),
                            color,
                        ));
                    }
                    FrameCursorShape::Underline => {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(cell.origin.x, cell.bottom() - one),
                                size(cell.size.width, one),
                            ),
                            color,
                        ));
                    }
                    FrameCursorShape::Outline => {
                        let mut q = gpui::outline(cell, color, gpui::BorderStyle::Solid);
                        q.border_widths = gpui::Edges::all(one);
                        window.paint_quad(q);
                    }
                    FrameCursorShape::Block => {}
                }
            }
            if let (Some(text), Some(c)) = (&p.marked, p.frame.cursor) {
                let at = point(
                    origin.x + px(c.col as f32 * cw),
                    origin.y + px(c.row as f32 * ch),
                );
                if let Err(err) = text.paint(at, px(ch), gpui::TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint the composition");
                }
            }
            for y in p.ruler.iter() {
                window.paint_quad(fill(
                    Bounds::new(
                        point(
                            bounds.right() - px(RULER_TICK_WIDTH),
                            bounds.origin.y + px(*y),
                        ),
                        size(px(RULER_TICK_WIDTH), px(RULER_TICK_HEIGHT)),
                    ),
                    colors.ruler,
                ));
            }
            if let Some((b, color)) = p.slider {
                window.paint_quad(fill(b, color));
            }
        });
        // A selection drag follows the pointer out of the view and ends wherever the button
        // comes up.
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && ev.pressed_button == Some(MouseButton::Left) {
                view.update(cx, |v, cx| {
                    if v.selecting && v.bounds.is_some_and(|b| !b.contains(&ev.position)) {
                        v.drag_to(ev.position, cx)
                    }
                });
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.on_mouse_up(ev, window, cx));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ligatures_are_off_unless_enabled() {
        // xterm.js draws cell by cell, so `->` or `!=` never join unless
        // `terminal.integrated.fontLigatures.enabled` is on.
        let mut style = TerminalStyle::from_theme(&nv_theme::Theme::dark_2026());
        let off = cell_font(&style, false, false).features;
        assert_eq!(
            off.tag_value_list(),
            [("calt".to_string(), 0), ("liga".to_string(), 0)]
        );
        style.font_ligatures = true;
        assert!(
            cell_font(&style, true, false)
                .features
                .tag_value_list()
                .is_empty()
        );
    }

    fn frame(rows: usize, cols: usize, display_offset: usize, history_size: usize) -> Frame {
        Frame {
            cols,
            rows,
            cells: Vec::new(),
            cursor: None,
            background: nv_terminal::colors::Rgb8(0, 0, 0),
            display_offset,
            history_size,
            mode: Default::default(),
        }
    }

    fn at(line: i32, column: usize) -> nv_terminal::search::GridPoint {
        nv_terminal::search::GridPoint { line, column }
    }

    fn found(a: (i32, usize), b: (i32, usize)) -> Match {
        Match {
            start: at(a.0, a.1),
            end: at(b.0, b.1),
        }
    }

    #[test]
    fn only_the_matches_on_screen_are_drawn_each_per_row() {
        let matches = [
            found((0, 0), (0, 2)),
            found((29, 3), (29, 5)),
            found((30, 0), (30, 1)),
            found((32, 8), (33, 1)), // wraps over rows 2 and 3
            found((39, 0), (39, 1)),
        ];
        // Buffer rows are counted from the oldest history line (30 of them). Four rows,
        // scrolled 2 lines up: rows 28..=31 show.
        let f = frame(4, 10, 2, 30);
        let on_screen = visible_matches(&matches, Some(1), &f);
        assert_eq!(on_screen, vec![(1, 3..=5, true), (2, 0..=1, false)]);
        // At the bottom: lines 0..=3; the wrapped match is two row pieces.
        let f = frame(4, 10, 0, 30);
        let on_screen = visible_matches(&matches, None, &f);
        assert_eq!(
            on_screen,
            vec![(0, 0..=1, false), (2, 8..=9, false), (3, 0..=1, false)]
        );
        assert!(visible_matches(&[], None, &f).is_empty());
    }

    #[test]
    fn the_ruler_ticks_are_computed_when_their_inputs_change_not_per_frame() {
        let many: std::rc::Rc<Vec<Match>> =
            std::rc::Rc::new((0..100).map(|l| found((l, 0), (l, 1))).collect());
        let f = frame(10, 10, 0, 90);
        let mut cache = RulerCache::default();
        let first = cache.get(&many, &f, 50.0);
        for _ in 0..50 {
            // Frames with the same matches, buffer and height (the cursor blinks).
            assert!(std::rc::Rc::ptr_eq(&first, &cache.get(&many, &f, 50.0)));
        }
        assert_eq!(cache.builds, 1);
        // A scroll changes nothing the ticks depend on.
        cache.get(&many, &frame(10, 10, 5, 90), 50.0);
        assert_eq!(cache.builds, 1);
        // New output grows the buffer; a resize changes the height; a new search the list.
        cache.get(&many, &frame(10, 10, 0, 91), 50.0);
        cache.get(&many, &frame(10, 10, 0, 91), 60.0);
        cache.get(&std::rc::Rc::new(Vec::new()), &frame(10, 10, 0, 91), 60.0);
        assert_eq!(cache.builds, 4);
    }

    #[test]
    fn the_ruler_has_at_most_one_tick_per_pixel_row() {
        let f = frame(10, 10, 0, 90);
        // 100 lines over 50 px: two lines per pixel.
        let many: Vec<Match> = (0..100).map(|l| found((l, 0), (l, 1))).collect();
        let ticks = ruler_ticks(&many, &f, 50.0);
        assert_eq!(ticks.len(), 50);
        assert_eq!(ticks[0], 0.0);
        assert!(ticks.windows(2).all(|w| w[0] < w[1]));
        assert!(ruler_ticks(&[], &f, 50.0).is_empty());
    }
}
