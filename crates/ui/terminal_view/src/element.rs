//! `TerminalElement`: prepaint fits the grid to the pane and shapes each row; paint draws
//! backgrounds → the block cursor → glyphs (each at its cell's device-pixel position, the
//! way xterm.js's WebGL renderer places them) → underlines → the other cursor shapes.
use crate::{TerminalStyle, TerminalView, style::hsla, view::Measured};
use gpui::{
    App, Bounds, ContentMask, Element, ElementId, Entity, Font, FontStyle, GlobalElementId, Hsla,
    IntoElement, LayoutId, Pixels, ShapedLine, SharedString, StrikethroughStyle, Style, TextRun,
    UnderlineStyle, Window, fill, font, point, px, relative, size,
};
use nv_terminal::{
    frame::{Frame, FrameCell, FrameCursor, FrameCursorShape, Underline},
    links::TerminalLink,
    metrics::{PADDING_LEFT, PADDING_TOP},
};

pub struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    pub fn new(view: Entity<TerminalView>) -> Self {
        Self { view }
    }
}

pub(crate) fn cell_font(style: &TerminalStyle, bold: bool, italic: bool) -> Font {
    let mut f = font(style.font_family.clone());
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
            Prepaint {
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
        _: &mut App,
    ) {
        let g = p.measured.geometry;
        let cw = g.cell_width_pt();
        let ch = g.cell_height_pt();
        let origin = point(
            bounds.origin.x + px(PADDING_LEFT),
            bounds.origin.y + px(PADDING_TOP),
        );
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
                            point(x, top + px(g.char_top as f32 / g.scale + ch / 2.0)),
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
        });
    }
}
