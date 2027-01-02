//! `EditorElement`: prepaint shapes the visible rows (through the two-generation cache) and
//! builds the `RenderPlan`; paint draws background → current line → selections → text →
//! cursors (clipped to the text area) → line numbers → scrollbar.
use crate::{
    EditorStyle, EditorView, Paint, SemanticPaint,
    cache::LayoutKey,
    cache::MinimapRowsKey,
    minimap::MinimapOptions,
    plan::{self, LineKind, LineMeasure, Metrics, QuickDiffKind, RectKind, RenderPlan, ViewState},
    scrollbars::SliderState,
    view::{self, LayoutSnapshot, MinimapFrame, MinimapKey, RowsKey, ScrollState},
};
use gpui::{
    App, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId, ElementInputHandler,
    Entity, Font, FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    IntoElement, LayoutId, MouseButton, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels,
    ShapedLine, SharedString, StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle,
    Window, fill, font, pattern_slash, point, px, relative, size,
};
use nv_display::DisplayLine;
use nv_editor::BracketMark;
use std::rc::Rc;

/// `.dirty-diff-modified.pattern`: a -45deg gradient, half colour, on a 3px tile: `/` stripes
/// whose period along a side is 3px, half of it coloured.
const MODIFIED_PATTERN: (f32, f32) = (1.5, 1.5);
/// `.diagonal-fill`: -45deg, colour for 12.5% of each half of an 8px tile: a 2px stripe in
/// every 8px along a side.
const DIAGONAL_FILL: (f32, f32) = (2.0, 6.0);

/// How much of a minimap char cell VS Code's 1 × 2px glyphs cover, on average.
const MINIMAP_CHAR_OPACITY: f32 = 0.5;

pub struct EditorElement {
    view: Entity<EditorView>,
}

impl EditorElement {
    pub fn new(view: Entity<EditorView>) -> Self {
        Self { view }
    }
}

pub struct Prepaint {
    plan: Rc<RenderPlan>,
    sticky: Option<StickyPaint>,
    /// The minimap's rows, from its first row down.
    minimap: MinimapFrame,
    /// The slider's colour when it shows (hovered, dragged or `showSlider: always`).
    slider: Option<Hsla>,
    /// The minimap is painted (`autohide`), and its shadow.
    minimap_visible: bool,
    minimap_shadow: bool,
    lines: Vec<ShapedLine>,
    /// Hints at a font size of their own, with their x (from the text start) and row y.
    hints: Vec<(ShapedLine, f32, f32)>,
    /// The folding controls' chevrons with their x and y.
    fold_icons: Vec<(ShapedLine, f32, f32)>,
    /// The wrap indicator of each row that has one, with its x and y in the element.
    wrap_indicators: Vec<(ShapedLine, f32, f32)>,
    numbers: Vec<(ShapedLine, f32, bool)>,
    /// The graphemes under block and wide line cursors, shaped, with their x and y.
    cursor_glyphs: Vec<(ShapedLine, f32, f32)>,
    style: std::rc::Rc<EditorStyle>,
    focused: bool,
    /// The vertical and horizontal sliders' opacity and state.
    sliders: [(f32, SliderState); 2],
    /// A slider is fading in or out: paint again next frame.
    animating: bool,
    /// The shown scrollbars and the minimap, where the pointer is the arrow.
    arrow_hitboxes: Vec<Hitbox>,
    /// The sticky widget, where the pointer is a hand (the minimap's arrow is inserted after
    /// it, so the minimap wins where they overlap).
    sticky_hitbox: Option<Hitbox>,
    /// Each zone arrow's colour.
    zone_arrows: Vec<(nv_editor::ZoneId, Hsla)>,
}

/// Render whitespace in `editorWhitespace.foreground`: a rounded quad for each space (no path,
/// no points) and, per row that has tabs, one filled path of their arrow polygons (VS Code's
/// `<svg><path>`), each polygon in a stack array.
fn paint_whitespace(
    window: &mut Window,
    style: &EditorStyle,
    origin: gpui::Point<Pixels>,
    lh: Pixels,
    plan: &RenderPlan,
) {
    use crate::whitespace::{arrow, circle};
    let (lh, space) = (lh.as_f32(), plan.space_width);
    for row in plan.whitespace.iter() {
        let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(row.y + y));
        let mut arrows = None;
        for glyph in &row.glyphs {
            if glyph.tab {
                let points = arrow(lh, space, glyph.x).map(|(x, y)| at(x, y));
                arrows
                    .get_or_insert_with(PathBuilder::fill)
                    .add_polygon(&points, true);
            } else {
                let c = circle(lh, space, glyph.x);
                let dot = Bounds::new(
                    at(c.cx - c.r, c.cy - c.r),
                    size(px(2.0 * c.r), px(2.0 * c.r)),
                );
                window.paint_quad(fill(dot, style.whitespace).corner_radii(px(c.r)));
            }
        }
        if let Some(path) = arrows {
            match path.build() {
                Ok(path) => window.paint_path(path, style.whitespace),
                Err(err) => tracing::warn!(%err, "failed to build whitespace marks"),
            }
        }
    }
}

/// A transparent box with `editor.lineHighlightBorder` all round (or on three sides).
fn paint_frame(window: &mut Window, style: &EditorStyle, quad: &gpui::PaintQuad, no_right: bool) {
    let Some(border) = style.line_highlight_border else {
        return;
    };
    let w = px(style.line_highlight_border_width);
    let mut q = quad.clone();
    q.background = gpui::transparent_black().into();
    q.border_widths = gpui::Edges {
        top: w,
        right: if no_right { px(0.) } else { w },
        bottom: w,
        left: w,
    };
    q.border_color = border;
    window.paint_quad(q);
}

/// The overview ruler: background, the marks in their lanes, the cursors in the full lane,
/// then the border (VS Code's canvas, in this order).
fn paint_overview(
    window: &mut Window,
    origin: gpui::Point<Pixels>,
    ruler: &crate::overview::OverviewPlan,
) {
    use crate::overview::Lane;
    let colour = |rgba: u32| -> Hsla { gpui::rgba(rgba).into() };
    let at = |x: f32, y: f32, w: f32, h: f32| {
        Bounds::new(
            point(origin.x + px(x), origin.y + px(y)),
            size(px(w), px(h)),
        )
    };
    let area = at(ruler.x, 0.0, ruler.width, ruler.height);
    if let Some(background) = ruler.background {
        window.paint_quad(fill(area, colour(background)));
    }
    window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
        for mark in ruler.marks.iter() {
            let (x, w) = ruler.lane_span(mark.lane);
            window.paint_quad(fill(at(x, mark.y, w, mark.h), colour(mark.rgba)));
        }
        let (x, w) = ruler.lane_span(Lane::Full);
        for cursor in &ruler.cursors {
            window.paint_quad(fill(at(x, cursor.y, w, cursor.h), colour(cursor.rgba)));
        }
        if let Some(border) = ruler.border {
            let line = 1.0 / ruler.ratio;
            window.paint_quad(fill(at(ruler.x, 0.0, line, ruler.height), colour(border)));
            window.paint_quad(fill(
                at(ruler.x + line, 0.0, ruler.width - line, line),
                colour(border),
            ));
        }
    });
}

/// The sticky scroll widget: shadow, then each line (the last one first, as it is under the
/// others) with its numbers panel, tint, fold icon and text, clipped to the widget's box.
fn paint_sticky(
    window: &mut Window,
    cx: &mut App,
    style: &EditorStyle,
    origin: gpui::Point<Pixels>,
    lh: Pixels,
    s: &crate::sticky::StickyPlan,
    paints: &StickyPaint,
) {
    let sticky = &style.sticky;
    let area = Bounds::new(origin, size(px(s.width), px(s.height)));
    // `box-shadow: shadow 0 4px 2px -2px`.
    window.paint_drop_shadows(
        area,
        gpui::Corners::default(),
        &[gpui::BoxShadow {
            color: sticky.shadow,
            offset: point(px(0.), px(4.)),
            blur_radius: px(2.),
            spread_radius: px(-2.),
            inset: false,
        }],
    );
    window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
        let order = s
            .lines
            .iter()
            .filter(|l| l.under)
            .chain(s.lines.iter().filter(|l| !l.under));
        for line in order {
            let top = origin.y + px(line.top);
            let row = |x: f32, w: f32| Bounds::new(point(origin.x + px(x), top), size(px(w), lh));
            window.paint_quad(fill(row(0.0, s.numbers_width), sticky.gutter_background));
            let text_bg = if paints.tinted.contains(&line.index) {
                sticky.hover_background
            } else {
                sticky.background
            };
            window.paint_quad(fill(
                row(s.numbers_width, s.width - s.numbers_width),
                text_bg,
            ));
            if let Some(number) = &paints.shaped.numbers[line.index] {
                let at = point(origin.x + px(s.number_right) - number.width(), top);
                if let Err(err) = number.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint a sticky line number");
                }
            }
            if let Some((icon, x)) = &paints.shaped.icons[line.index] {
                let at = point(origin.x + px(*x), top);
                if let Err(err) = icon.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint a sticky fold icon");
                }
            }
            // The horizontal scroll never moves the text over the numbers.
            let text_area = Bounds::new(
                point(origin.x + px(s.numbers_width), origin.y),
                size(px((s.width - s.numbers_width).max(0.0)), px(s.height)),
            );
            window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
                let at = point(origin.x + px(s.text_left), top);
                if let Err(err) =
                    paints.shaped.lines[line.index].paint(at, lh, TextAlign::Left, None, window, cx)
                {
                    tracing::warn!(%err, "failed to paint a sticky line");
                }
            });
        }
    });
}

/// The sticky widget's shaped lines, numbers and fold icons (one per plan line), kept with
/// the widget, and the lines the pointer or the focus tint.
struct StickyPaint {
    shaped: Rc<crate::sticky::StickyShaped>,
    /// The line the pointer is over, and the focused one: they get the hover tint.
    tinted: Vec<usize>,
}

fn sticky_paint(
    window: &mut Window,
    style: &EditorStyle,
    palette: &[SemanticPaint],
    paints: &[Paint],
    s: &crate::sticky::StickyPlan,
    cache: &mut crate::sticky::StickyCache,
    tinted: Vec<usize>,
) -> StickyPaint {
    let shaped = match &cache.shaped {
        Some(shaped) => shaped.clone(),
        None => {
            let mut lines = Vec::with_capacity(s.lines.len());
            let mut numbers = Vec::with_capacity(s.lines.len());
            let mut icons = Vec::with_capacity(s.lines.len());
            for line in &s.lines {
                let runs = text_runs(style, palette, paints, &line.runs);
                lines.push(shape(window, style, line.text.clone(), &runs));
                numbers.push(line.number.as_ref().map(|n| {
                    let run = plain_run(style, n.len(), style.line_number);
                    shape(window, style, n.clone(), &[run])
                }));
                icons.push(line.fold.filter(|f| f.visible).map(|mark| {
                    let icon = if mark.collapsed {
                        nv_icons::Icon::ChevronRight
                    } else {
                        nv_icons::Icon::ChevronDown
                    };
                    let text: SharedString = icon.glyph().to_string().into();
                    let run = TextRun {
                        font: font(nv_icons::FONT_FAMILY),
                        ..plain_run(style, text.len(), style.fold_control)
                    };
                    let shaped =
                        window
                            .text_system()
                            .shape_line(text, px(s.fold_size), &[run], None);
                    let x = s.fold_x_center - shaped.width().as_f32() / 2.0;
                    (shaped, x)
                }));
            }
            let shaped = Rc::new(crate::sticky::StickyShaped {
                lines,
                numbers,
                icons,
            });
            cache.shaped = Some(shaped.clone());
            shaped
        }
    };
    StickyPaint { shaped, tinted }
}

pub struct Shaped<'a> {
    rows: &'a [(DisplayLine, ShapedLine)],
    probes: std::cell::Cell<usize>,
}

impl<'a> Shaped<'a> {
    pub fn new(rows: &'a [(DisplayLine, ShapedLine)]) -> Self {
        Self {
            rows,
            probes: std::cell::Cell::new(0),
        }
    }

    pub fn probes(&self) -> usize {
        self.probes.get()
    }
}

impl LineMeasure for Shaped<'_> {
    fn x_for_index(&self, line: &DisplayLine, text_ix: usize) -> f32 {
        // The shaped rows are sorted by `row`, which skips numbers across folds, zones
        // and wraps: binary search by row, never `row - first_row` indexing.
        let found = self.rows.binary_search_by(|(l, _)| {
            self.probes.set(self.probes.get() + 1);
            l.row.cmp(&line.row)
        });
        match found {
            Ok(ix) => self.rows[ix].1.x_for_index(text_ix).as_f32(),
            Err(_) => 0.0,
        }
    }
}

/// The shaped line of display `row` in `rows` (sorted by `row`), by binary search.
pub(crate) fn find_shaped_row(
    rows: &[(DisplayLine, ShapedLine)],
    row: u32,
) -> Option<&(DisplayLine, ShapedLine)> {
    let ix = rows.binary_search_by_key(&row, |(l, _)| l.row).ok()?;
    rows.get(ix)
}

fn run_font(style: &EditorStyle, bold: bool, italic: bool) -> Font {
    let mut f = font(style.font_family.clone());
    if bold {
        f.weight = FontWeight::BOLD;
    }
    if italic {
        f.style = FontStyle::Italic;
    }
    f
}

/// A hint whose font size is not the editor's: shaped rows have one size, so its text is
/// shaped and painted on its own (see [`Prepaint::hints`]).
fn hint_font_differs(style: &EditorStyle, inject: nv_display::InjectStyle) -> bool {
    match inject {
        nv_display::InjectStyle::Inlay { kind, .. } => {
            style.inlay_paint(kind).font_size != style.font_size.as_f32()
                || style.inlay.font_family.is_some()
        }
        _ => false,
    }
}

fn text_runs(
    style: &EditorStyle,
    palette: &[SemanticPaint],
    paints: &[Paint],
    runs: &[plan::Run],
) -> Vec<TextRun> {
    runs.iter()
        .map(|r| {
            let mut t = style.token(r.highlight);
            let mut struck = r.struck;
            if let Some(p) = r.semantic.and_then(|n| palette.get(n as usize)) {
                t.color = p.color.or(t.color);
                t.bold = p.bold.unwrap_or(t.bold);
                t.italic = p.italic.unwrap_or(t.italic);
                t.underline = p.underline.unwrap_or(t.underline);
                struck |= p.strikethrough.unwrap_or(false);
            }
            let mut color = t.color.unwrap_or(style.foreground);
            // Injected text has its own colour; a hint at a smaller font size is painted
            // over its slot (the shaped row keeps the editor's advance), so it is clear here.
            if let Some(inject) = r.inject {
                color = if hint_font_differs(style, inject) {
                    gpui::transparent_black()
                } else {
                    style.inject_color(inject)
                };
            }
            // A painted range's text, or the text itself when it is an extension's.
            let number = match r.inject {
                Some(nv_display::InjectStyle::Painted(n)) => Some(n),
                _ => r.painted,
            };
            let paint = number.and_then(|n| paints.get(n as usize));
            if let Some(p) = paint.filter(|p| p.styles_text()) {
                color = p.text.color.unwrap_or(color);
                color = color.opacity(p.opacity.unwrap_or(1.0));
                t.bold = p.text.bold.unwrap_or(t.bold);
                t.italic = p.text.italic.unwrap_or(t.italic);
                t.underline = p.text.underline.unwrap_or(t.underline);
                struck |= p.text.strikethrough.unwrap_or(false);
            }
            // `.bracket-highlighting-N { color }`, a decoration class over the token's.
            if let Some(c) = r.bracket.and_then(|c| style.brackets.color(c)) {
                color = c;
            }
            // `.bracket-match-inline { color: <editorBracketMatch.foreground> !important }`.
            if let (true, Some(c)) = (r.match_foreground, style.highlights.bracket_foreground) {
                color = c;
            }
            // VS Code 1.151.1: `.findMatchInline` / `.currentFindMatchInline { color }`.
            if let Some(kind) = r.find_text {
                let c = match kind {
                    plan::FindMatchText::Current => style.find.match_foreground,
                    plan::FindMatchText::Highlight => style.find.match_highlight_foreground,
                };
                if let Some(c) = c {
                    color = c;
                }
            }
            // `color: var(--vscode-editorLink-activeForeground) !important`.
            if r.link {
                color = style.link;
            }
            if r.faded {
                color = color.opacity(style.diagnostics.unnecessary_opacity);
            }
            // `.mtkcontrol { color: #fff !important; background: #960000 !important }`.
            let mut background_color = None;
            if r.control {
                color = gpui::rgb(crate::style::CONTROL_FOREGROUND).into();
                background_color = Some(gpui::rgb(crate::style::CONTROL_BACKGROUND).into());
            }
            TextRun {
                len: r.len,
                font: run_font(style, t.bold, t.italic),
                color,
                background_color,
                underline: (r.underline || t.underline || r.link).then_some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.),
                    wavy: false,
                }),
                strikethrough: struck.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(if r.struck {
                        style.diagnostics.deprecated
                    } else {
                        color
                    }),
                }),
            }
        })
        .collect()
}

fn shape(window: &mut Window, style: &EditorStyle, text: String, runs: &[TextRun]) -> ShapedLine {
    window
        .text_system()
        .shape_line(SharedString::from(text), style.font_size, runs, None)
}

/// `.monaco-editor .currentFindMatch`: `background-color: findMatchBackground`, `border: 2px
/// solid findMatchBorder` (`box-sizing: border-box`); no border when the colour is unset.
fn current_find_match_quad(
    mut q: gpui::PaintQuad,
    bg: Hsla,
    border: Option<Hsla>,
) -> gpui::PaintQuad {
    q.background = bg.into();
    if let Some(border) = border {
        q.border_widths = gpui::Edges::all(px(2.));
        q.border_color = border;
    }
    q
}

fn plain_run(style: &EditorStyle, len: usize, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: run_font(style, false, false),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// VS Code's zone arrow: a CSS border triangle `round(lineHeight / 3)` tall, its tip at
/// the zone's top, twice as wide as it is tall.
fn paint_zone_arrows(
    window: &mut Window,
    origin: gpui::Point<Pixels>,
    line_height: Pixels,
    plan: &RenderPlan,
    colors: &[(nv_editor::ZoneId, Hsla)],
) {
    let h = (line_height.as_f32() / 3.0).round();
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    for z in &plan.zones {
        let (Some(x), Some((_, color))) = (z.arrow, colors.iter().find(|(id, _)| *id == z.id))
        else {
            continue;
        };
        let mut path = PathBuilder::fill();
        path.add_polygon(&[at(x, z.y), at(x + h, z.y + h), at(x - h, z.y + h)], true);
        match path.build() {
            Ok(path) => window.paint_path(path, *color),
            Err(err) => tracing::warn!(%err, "failed to build a zone arrow"),
        }
    }
}

/// Diagnostic squiggles, each clipped to its mark (VS Code's decoration box).
fn paint_squiggles(
    window: &mut Window,
    style: &EditorStyle,
    origin: gpui::Point<Pixels>,
    marks: &[plan::SquiggleMark],
) {
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    for mark in marks {
        let Some(color) = style.diagnostics.squiggle(mark.kind) else {
            continue;
        };
        let clip = Bounds::new(
            at(mark.x, mark.y),
            size(px(mark.w), px(plan::SQUIGGLE_HEIGHT)),
        );
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            match mark.kind {
                nv_editor::Squiggle::Hint => {
                    for (x, y) in mark.dots() {
                        let dot = Bounds::new(at(x - 1.0, y - 1.0), size(px(2.), px(2.)));
                        window.paint_quad(fill(dot, color).corner_radii(px(1.)));
                    }
                }
                nv_editor::Squiggle::Unnecessary => {
                    // `border-bottom: 2px dashed`: 2px dashes and gaps along the bottom.
                    let mut x = mark.x;
                    while x < mark.x + mark.w {
                        let dash = Bounds::new(
                            at(x, mark.y + plan::SQUIGGLE_HEIGHT - 2.0),
                            size(px(2.), px(2.)),
                        );
                        window.paint_quad(fill(dash, color));
                        x += 4.0;
                    }
                }
                _ => {
                    let mut path = PathBuilder::fill();
                    for poly in mark.polygons() {
                        let points: Vec<_> = poly.iter().map(|&(x, y)| at(x, y)).collect();
                        path.add_polygon(&points, true);
                    }
                    match path.build() {
                        Ok(path) => window.paint_path(path, color),
                        Err(err) => tracing::warn!(%err, "failed to build a squiggle"),
                    }
                }
            }
        });
    }
}

/// The text of hints that have their own font size, shaped at it, with the x they sit at
/// and their row's y. `lines` are the shaped rows of `plan.rows`, in order.
/// The chevrons of the folding controls in view, shaped, with their x and y in the element.
fn fold_icons(
    window: &mut Window,
    style: &EditorStyle,
    plan: &RenderPlan,
) -> Vec<(ShapedLine, f32, f32)> {
    plan.fold_marks
        .iter()
        .filter(|mark| mark.visible)
        .map(|mark| {
            let icon = if mark.collapsed {
                nv_icons::Icon::ChevronRight
            } else {
                nv_icons::Icon::ChevronDown
            };
            let text: SharedString = icon.glyph().to_string().into();
            let run = TextRun {
                font: font(nv_icons::FONT_FAMILY),
                ..plain_run(style, text.len(), style.fold_control)
            };
            let shaped = window
                .text_system()
                .shape_line(text, px(mark.size), &[run], None);
            let x = mark.x_center - shaped.width().as_f32() / 2.0;
            (shaped, x, mark.y)
        })
        .collect()
}

/// The `↩` of each planned row that continues, with its x and y in the element.
fn wrap_indicators(
    window: &mut Window,
    style: &EditorStyle,
    plan: &RenderPlan,
) -> Vec<(ShapedLine, f32, f32)> {
    if plan.rows.iter().all(|r| r.indicator_x.is_none()) {
        return Vec::new();
    }
    let text = plan::WRAP_INDICATOR.to_string();
    let run = plain_run(style, text.len(), style.word_wrap_indicator_color);
    let shaped = shape(window, style, text, &[run]);
    plan.rows
        .iter()
        .filter_map(|r| Some((shaped.clone(), r.indicator_x?, r.y)))
        .collect()
}

fn hint_lines(
    window: &mut Window,
    style: &EditorStyle,
    plan: &RenderPlan,
    lines: &[ShapedLine],
) -> Vec<(ShapedLine, f32, f32)> {
    let mut out = Vec::new();
    for (row, shaped) in plan.rows.iter().zip(lines) {
        let mut at = 0;
        for run in row.runs.iter() {
            let start = at;
            at += run.len;
            let Some(inject @ nv_display::InjectStyle::Inlay { kind, .. }) = run.inject else {
                continue;
            };
            if !hint_font_differs(style, inject) {
                continue;
            }
            let paint = style.inlay_paint(kind);
            let Some(text) = row.text.get(start..at) else {
                continue;
            };
            let mut text_run = TextRun {
                color: paint.foreground,
                ..plain_run(style, text.len(), paint.foreground)
            };
            if let Some(family) = &style.inlay.font_family {
                text_run.font = font(family.clone());
            }
            let line = window.text_system().shape_line(
                SharedString::from(text.to_string()),
                px(paint.font_size),
                &[text_run],
                None,
            );
            out.push((line, shaped.x_for_index(start).as_f32(), row.y));
        }
    }
    out
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// The editor's rows as the minimap reads them.
struct MinimapText<'a> {
    editor: &'a mut nv_editor::Editor,
    columns: u32,
}

impl crate::cache::MinimapSource for MinimapText<'_> {
    fn runs(&mut self, rows: std::ops::Range<u32>) -> Vec<nv_display::ColumnRuns> {
        self.editor.column_runs(rows, self.columns)
    }

    fn texts(&mut self, rows: std::ops::Range<u32>) -> Vec<u64> {
        self.editor.column_texts(rows, self.columns)
    }
}

impl Element for EditorElement {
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
        self.view.update(cx, |view, cx| {
            let level = cx
                .try_global::<crate::zoom::EditorZoom>()
                .map_or(0.0, crate::zoom::EditorZoom::level);
            let scale = view.window_factor(cx);
            view.apply_zoom(level, scale);
            // Shared style handle: cloned only when this frame overrides the font (zoom).
            let mut style = view.style.clone();
            let font = view.font_at(level);
            if font != (style.font_size, style.line_height) {
                view.style_deep_copies += 1;
                let s = std::rc::Rc::make_mut(&mut style);
                s.font_size = font.0;
                s.line_height = font.1;
            }
            let digit_width = *view.digit_width.get_or_insert_with(|| {
                let run = plain_run(&style, 1, style.foreground);
                shape(window, &style, "0".into(), &[run]).width()
            });
            let space_width = *view.space_width.get_or_insert_with(|| {
                let run = plain_run(&style, 1, style.foreground);
                shape(window, &style, " ".into(), &[run]).width()
            });
            let char_width = *view.char_width.get_or_insert_with(|| {
                let run = plain_run(&style, 1, style.foreground);
                shape(window, &style, "n".into(), &[run]).width()
            });
            let mut metrics = Metrics {
                line_height: style.line_height.as_f32(),
                digit_width: digit_width.as_f32(),
                width: bounds.size.width.as_f32(),
                height: bounds.size.height.as_f32(),
                cursor_width: plan::line_cursor_width(
                    style.display.cursor_width,
                    char_width.as_f32(),
                ),
                minimap_width: 0.0,
                minimap_left: false,
                folding: style.folding
                    && style.display.folding
                    && style.display.show_folding_controls
                        != nv_settings::ShowFoldingControls::Never,
                glyph_margin: style.glyph_margin,
                line_numbers: style.display.line_numbers != nv_settings::LineNumbers::Off,
                line_decorations: style
                    .simple
                    .map_or(plan::LINE_DECORATIONS_WIDTH, |s| s.line_decorations_width),
            };
            view.editor
                .set_viewport_extent(metrics.height / metrics.line_height);
            let total = view.editor.display_row_count();
            // The number column follows the document's lines, not the rows folds leave.
            let lines = plan::line_count(&view.editor);
            // Wrap at what the text area holds (after the minimap's width): the document's own
            // Alt+Z state wins over the setting. The rows below are the wrapped ones.
            let mode = match view.editor.word_wrap_override() {
                Some(true) => nv_settings::WordWrap::On,
                Some(false) => nv_settings::WordWrap::Off,
                None => style.word_wrap,
            };
            view.viewport_wrapping = plan::is_viewport_wrapping(mode);
            let minimap_opts = style.minimap.as_ref().map(|m| MinimapOptions {
                side: m.side,
                size: m.size,
                render_characters: m.render_characters,
                max_column: m.max_column,
                scale: m.scale,
                show_slider_always: m.show_slider_always,
                pixel_ratio: window.scale_factor(),
            });
            if let Some(opts) = &minimap_opts {
                // The minimap's width comes from the room left of the gutter without it; with
                // it on the left, the gutter and the text then move right by that width.
                let scroll = view.editor.display_scroll(view.editor.scroll_row());
                let mm = plan::MinimapLayout::compute(
                    &metrics,
                    metrics.base_text_x(lines),
                    total,
                    scroll,
                    opts,
                    view.minimap_stable,
                    view.viewport_wrapping,
                );
                metrics.minimap_width = mm.width;
                metrics.minimap_left = opts.side == crate::minimap::MinimapSide::Left;
            }
            let spec = metrics
                .wrapping_column(
                    lines,
                    mode,
                    style.word_wrap_column,
                    style.display.word_wrap_indicator,
                )
                .map(|column| nv_display::WrapSpec {
                    column,
                    indent: match style.display.wrapping_indent {
                        nv_settings::WrappingIndent::None => nv_display::WrapIndent::None,
                        nv_settings::WrappingIndent::Same => nv_display::WrapIndent::Same,
                        nv_settings::WrappingIndent::Indent => nv_display::WrapIndent::Indent,
                        nv_settings::WrappingIndent::DeepIndent => {
                            nv_display::WrapIndent::DeepIndent
                        }
                    },
                    word_break: match style.display.word_break {
                        nv_settings::WordBreak::Normal => nv_display::WordBreak::Normal,
                        nv_settings::WordBreak::KeepAll => nv_display::WordBreak::KeepAll,
                    },
                    tab_size: view.editor.options.tab_size,
                });
            view.editor.set_wrap(spec);
            let total = view.editor.display_row_count();
            let rows = plan::editor_rows_to_shape(&view.editor, &metrics);
            let highlights = view.frame_highlights(cx);
            let bracket_foreground = style.highlights.bracket_foreground.is_some();
            let marked = view.marked.clone();
            let find_fg = style.find.match_foreground.is_some()
                || style.find.match_highlight_foreground.is_some();
            let (find_matches, current_match, find_scope, find_matches_epoch) =
                if view.editor.find_state().revealed {
                    (
                        view.editor.find_matches_shared(),
                        view.editor.current_find_match(),
                        view.editor.find_scope().unwrap_or_default(),
                        // Read last: the calls above may run the search.
                        view.editor.find_matches_generation(),
                    )
                } else {
                    Default::default()
                };
            let key = RowsKey {
                version: view.editor.version(),
                rows: rows.clone(),
                tab_size: view.editor.options.tab_size,
                marked: marked.clone(),
                diagnostics: view.editor.diagnostics_generation(),
                semantic: view.editor.semantic_generation(),
                painted: view.editor.painted_generation(),
                link: view.link.clone(),
                inline_active: view.inline_active,
                injections: view.editor.injection_generation(),
                display: view.editor.display_generation(),
                bracket_match: bracket_foreground.then(|| highlights.brackets.clone()),
                find_text: find_fg.then(|| (find_matches_epoch, current_match.clone())),
            };
            // A blink or a repaint reuses the last frame's rows: no row text, highlight query
            // or shaping (and the line cache keeps its generations).
            let reused = view
                .layout
                .as_mut()
                .filter(|l| l.rows_key.as_ref() == Some(&key))
                .map(|l| (std::mem::take(&mut l.rows), l.brackets.clone()));
            let (shaped, brackets): (Vec<(DisplayLine, ShapedLine)>, Rc<[BracketMark]>) =
                match reused {
                    Some(reused) => reused,
                    None => {
                        view.row_builds += 1;
                        // The rows' bracket colours: the editor reads the text around them, once.
                        let brackets: Rc<[BracketMark]> = if style.brackets.enabled {
                            view.editor
                                .bracket_marks_in_rows(
                                    rows.clone(),
                                    style.brackets.independent_color_pool,
                                )
                                .into()
                        } else {
                            Rc::default()
                        };
                        let lines = view.editor.display_lines(rows);
                        view.cache.begin_frame();
                        let shaped = lines
                            .into_iter()
                            .map(|line| {
                                let m = plan::marked_in_line(&line, marked.as_ref());
                                let mut inline = plan::line_inline(
                                    &line,
                                    &view.editor,
                                    &brackets,
                                    key.link.as_ref(),
                                    key.bracket_match.as_deref().unwrap_or(&[]),
                                );
                                if let Some((id, link)) = key.inline_active
                                    && let Some(span) = line.injected.iter().find(|s| s.id == id)
                                {
                                    inline.push((
                                        span.text_range.clone(),
                                        if link {
                                            nv_editor::InlineStyle::Link
                                        } else {
                                            nv_editor::InlineStyle::Underline
                                        },
                                    ));
                                }
                                let find_spans = if find_fg {
                                    plan::find_text_in_line(
                                        &line,
                                        &find_matches,
                                        current_match.as_ref(),
                                    )
                                } else {
                                    Vec::new()
                                };
                                let cache_key = LayoutKey {
                                    version: key.version,
                                    row: line.row,
                                    tab_size: key.tab_size,
                                    marked: m.as_ref().map(|r| (r.start, r.end)),
                                    inline: inline
                                        .iter()
                                        .map(|(r, s)| (r.start, r.end, *s))
                                        .collect(),
                                    find_text: find_spans
                                        .iter()
                                        .map(|(r, k)| (r.start, r.end, *k))
                                        .collect(),
                                    injections: crate::cache::row_injections(&line),
                                    display: key.display,
                                };
                                let s = view.cache.get_or_insert_with(cache_key, || {
                                    view.shaped_rows += 1;
                                    let runs = text_runs(
                                        &style,
                                        &view.semantic_palette,
                                        &view.paints,
                                        &plan::runs_with(&line, m, &inline, &find_spans),
                                    );
                                    shape(window, &style, line.text.clone(), &runs)
                                });
                                (line, s)
                            })
                            .collect();
                        (shaped, brackets)
                    }
                };

            // VS Code `_maxLineWidth`: the widest visible line (ceiled), kept while scrolling
            // and recomputed when every line is visible.
            let visible = plan::editor_visible_rows(&view.editor, &metrics);
            // Features that ask for what is on screen (inlay hints) hear when it changes.
            let shown = if visible.is_empty() {
                0..0
            } else {
                let map = view.editor.display_map();
                let rope = view.editor.rope();
                map.buffer_row_of(&rope, visible.start)
                    ..map.buffer_row_of(&rope, visible.end - 1) + 1
            };
            view.visible_rows = visible.clone();
            if shown != view.visible_lines {
                view.visible_lines = shown;
                cx.emit(crate::EditorEvent::Scrolled);
            }
            let widest = shaped
                .iter()
                .filter(|(l, _)| visible.contains(&l.row))
                .map(|(_, s)| s.width().as_f32().ceil())
                .fold(0.0, f32::max);
            view.max_line_width = if view.viewport_wrapping {
                // Wrapped text never scrolls sideways.
                0.0
            } else if visible.start == 0 && visible.end == total {
                widest
            } else {
                view.max_line_width.max(widest)
            };
            if std::mem::take(&mut view.reveal_x) {
                view.scroll_x = view::reveal_x(&view.editor, &shaped, &metrics, view.scroll_x);
            }
            view.scroll_x = view
                .scroll_x
                .trunc()
                .clamp(0.0, view.max_scroll_x_in(&metrics));

            let state = ViewState {
                // Not `focus_handle.is_focused`: that stays true in an inactive window.
                focused: view.focused,
                cursor_visible: view.cursor_visible,
                marked,
                scroll_x: view.scroll_x,
                max_line_width: view.max_line_width,
                find_matches,
                current_match,
                find_scope,
                range_highlight: view.range_highlight.clone(),
                minimap: minimap_opts,
                minimap_stable: view.minimap_stable,
                decorations: view.decorations.clone(),
                paints: view.paints.clone(),
                link: view.link.clone(),
                highlights: view.highlights.clone(),
                word_highlights: view.word_highlights.clone(),
                words_epoch: view.words_epoch,
                selection_highlights_epoch: highlights.selection_epoch,
                find_matches_epoch,
                brackets: brackets.clone(),
                bracket_match: highlights.brackets,
                selection_highlights: highlights.selection,
                document_highlights_active: view.document_highlights_active,
                bracket_match_foreground: bracket_foreground,
                rulers: plan::RulerOptions {
                    marks: plan::ruler_marks(&style.display.rulers),
                    char_width: char_width.as_f32(),
                },
                line_numbers: style.display.line_numbers,
                render_final_newline: style.display.render_final_newline,
                cursor_style: style.display.cursor_style,
                dnd_target: view.dnd.as_ref().and_then(|d| d.target),
                char_width: char_width.as_f32(),
                line_highlight: style.display.render_line_highlight,
                line_highlight_only_when_focus: style.display.render_line_highlight_only_when_focus,
                line_highlight_border: style.line_highlight_border.is_some(),
                viewport_wrapping: view.viewport_wrapping,
                inlay_font_size: style.inlay_paint(nv_display::InlayKind::Other).font_size,
                fold: plan::FoldViewState {
                    controls_hover: view.fold_hover,
                },
                sticky: view.sticky,
                whitespace_cache: Some(view.whitespace_cache.clone()),
                minimap_hidden: !view.minimap_visible(),
                minimap_cache: Some(view.minimap_cache.clone()),
                row_text_cache: Some(view.row_text_cache.clone()),
                rows_epoch: view.row_builds as u64,
                whitespace: crate::whitespace::WhitespaceOptions {
                    mode: style.render_whitespace,
                    space_width: space_width.as_f32(),
                },
                fold_controls: style.display.show_folding_controls,
                fold_highlight: style.display.folding_highlight,
                font_size: style.font_size.as_f32(),
                wrap_indicator: style.display.word_wrap_indicator,
                guides: plan::GuideOptions {
                    indentation: style.guides.indentation,
                    highlight_active: style.guides.highlight_active,
                    space_width: space_width.as_f32(),
                    scale: window.scale_factor(),
                },
            };
            let display_lines: Vec<&DisplayLine> = shaped.iter().map(|(l, _)| l).collect();
            let mut plan = plan::build_plan(
                &view.editor,
                &display_lines,
                &metrics,
                &Shaped::new(&shaped),
                &state,
            );
            crate::sticky::attach_sticky_cached(
                &mut plan,
                &mut view.editor,
                &style,
                &metrics,
                &state,
                &mut view.sticky_cache,
            );
            crate::overview::attach_overview(
                &mut plan,
                &view.editor,
                &style,
                &metrics,
                &state,
                &mut view.overview_cache,
            );
            // A simple widget scrolls without scrollbars or an overview ruler.
            if style.simple.is_some() {
                plan.overview = None;
                plan.rects.retain(|r| {
                    !matches!(
                        r.kind,
                        RectKind::ScrollbarThumb | RectKind::HorizontalScrollbarThumb
                    )
                });
            }
            // The rows the content takes changed (an edit, or a new wrapping width): a host
            // that sizes the view to its content hears of it.
            if view.content_rows != Some(total) {
                view.content_rows = Some(total);
                cx.emit(crate::EditorEvent::ContentHeightChanged);
            }
            // R2: if display_lines / minimap deferred injection layers due to the per-frame
            // budget, start polling so the next frame finishes them.
            if view.editor.syntax_parsing() {
                view.start_syntax_poll(cx);
            }
            // The focus follows the widget: it goes with the lines, and stays inside them.
            view.sticky.focused = match (&plan.sticky, view.sticky.focused) {
                (Some(s), Some(i)) => Some(i.min(s.lines.len() - 1)),
                _ => None,
            };
            let tinted: Vec<usize> = view
                .pointer
                .and_then(|p| view.sticky_line_at(p))
                .into_iter()
                .chain(view.sticky.focused)
                .collect();
            let sticky = plan.sticky.as_ref().map(|s| {
                sticky_paint(
                    window,
                    &style,
                    &view.semantic_palette,
                    &view.paints,
                    s,
                    &mut view.sticky_cache,
                    tinted,
                )
            });
            let sticky_shaped = sticky.as_ref().map(|p| p.shaped.clone());
            view.minimap_stable = plan
                .minimap
                .map(|mm| mm.geometry.stable)
                .unwrap_or_default();
            let plan = Rc::new(plan);

            let numbers = plan
                .rows
                .iter()
                .filter_map(|r| {
                    let n = r.number?.to_string();
                    let color = style.number_color(r.active, r.dimmed);
                    let run = plain_run(&style, n.len(), color);
                    Some((shape(window, &style, n, &[run]), r.y, r.number_left))
                })
                .collect();

            // A blink or a repaint reuses the last frame's minimap rows; a scroll or an edit
            // builds only the rows it brings in or changes.
            let minimap_visible = view.minimap_visible();
            let minimap_key = plan
                .minimap
                .filter(|_| minimap_visible)
                .map(|mm| MinimapKey {
                    version: key.version,
                    rows: mm.rows(&metrics, total),
                    tab_size: key.tab_size,
                    columns: mm.columns(),
                    sampled: mm.geometry.sampling,
                    total,
                    display: view.editor.display_generation(),
                });
            let reused = view
                .layout
                .as_ref()
                .filter(|l| l.minimap.0.is_some() && l.minimap.0 == minimap_key)
                .map(|l| l.minimap.1.clone());
            let minimap = match (reused, &minimap_key) {
                (Some(rows), _) => rows,
                (None, Some(k)) => {
                    view.minimap_builds += 1;
                    let rows_key = MinimapRowsKey {
                        version: k.version,
                        tab_size: k.tab_size,
                        columns: k.columns,
                        display: k.display,
                    };
                    let shown: Vec<u32> = match (k.sampled, plan.minimap) {
                        // A sampled minimap shows every n-th display row.
                        (true, Some(mm)) => {
                            k.rows.clone().map(|r| mm.display_row(r, total)).collect()
                        }
                        _ => k.rows.clone().collect(),
                    };
                    let mut source = MinimapText {
                        editor: &mut view.editor,
                        columns: k.columns,
                    };
                    let rows = &mut view.minimap_rows;
                    Rc::new(rows.rows_after_edits(rows_key, &shown, &mut source))
                }
                _ => Rc::default(),
            };
            // Kept for the next frame only when no row waits for its colours.
            let recolouring = minimap_key.is_some() && view.minimap_rows.recolouring();
            let minimap_key = minimap_key.filter(|_| !recolouring);
            if recolouring {
                cx.notify();
            }
            let slider = view.minimap_slider_color();
            // The plan's rows are the shaped rows inside the viewport, in order.
            let lines_out: Vec<ShapedLine> = shaped
                .iter()
                .filter(|(l, _)| plan.rows.iter().any(|r| r.row == l.row))
                .map(|(_, s)| s.clone())
                .collect();
            let hints = hint_lines(window, &style, &plan, &lines_out);
            let fold_icons = fold_icons(window, &style, &plan);
            let wrap_indicators = wrap_indicators(window, &style, &plan);
            let cursor_glyphs = plan
                .cursor_glyphs
                .iter()
                .map(|g| {
                    let run = plain_run(&style, g.text.len(), style.cursor_text);
                    (shape(window, &style, g.text.clone(), &[run]), g.x, g.y)
                })
                .collect();
            // The find widget fits the editor's width: draw it again once that changes.
            if view.editor.find_state().revealed
                && view.layout.as_ref().map(|l| l.bounds.size.width) != Some(bounds.size.width)
            {
                cx.notify();
            }
            // Zone widgets wait for the first layout: draw once more to show them.
            let first = view.layout.is_none()
                && (!view.zone_views.is_empty() || view.lens_zone_count() > 0);
            view.layout = Some(LayoutSnapshot {
                bounds,
                metrics,
                text_x: plan.text_x,
                scroll_row: view.editor.scroll_row(),
                scroll_x: view.scroll_x,
                rows: shaped,
                brackets,
                rows_key: Some(key),
                plan: plan.clone(),
                sticky_shaped,
                minimap: (minimap_key, minimap.clone()),
            });
            if first {
                cx.notify();
            }

            let now = cx.background_executor().now();
            let scroll = ScrollState {
                top: view.editor.scroll_row() * metrics.line_height,
                left: view.scroll_x,
                height: metrics.height,
                scroll_height: plan::scroll_height(&view.editor, &metrics, view.max_line_width),
                width: metrics.width,
                scroll_width: metrics.scroll_width(lines, view.max_line_width),
            };
            let has = |kind| plan.rects.iter().any(|r| r.kind == kind);
            let needed = (
                has(RectKind::ScrollbarThumb),
                has(RectKind::HorizontalScrollbarThumb),
            );
            view.update_scrollbars(scroll, needed, now, cx);
            let [v, h] = view.slider_states();
            let bars = view.scrollbars();
            let sliders = [
                (bars.vertical().opacity(now), v),
                (bars.horizontal().opacity(now), h),
            ];
            let animating = bars.animating(now);
            let sticky_hitbox = plan.sticky.as_ref().map(|s| {
                let r = Bounds::new(bounds.origin, size(px(s.width), px(s.height)));
                window.insert_hitbox(r, HitboxBehavior::Normal)
            });
            let arrow_hitboxes = view
                .arrow_regions()
                .map(|r| window.insert_hitbox(r, HitboxBehavior::Normal))
                .collect();
            Prepaint {
                plan,
                sticky,
                minimap,
                slider,
                minimap_visible,
                minimap_shadow: view.minimap_shadow_visible(),
                lines: lines_out,
                hints,
                fold_icons,
                wrap_indicators,
                cursor_glyphs,
                numbers,
                style,
                focused: state.focused,
                sliders,
                animating,
                arrow_hitboxes,
                sticky_hitbox,
                zone_arrows: view.zone_arrows.clone(),
            }
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        let style: &EditorStyle = &prepaint.style;
        let focused = prepaint.focused;
        let origin = bounds.origin;
        let lh = style.line_height;
        let quad = |r: &plan::Rect| {
            let c = r.radii;
            fill(
                Bounds::new(
                    point(origin.x + px(r.x), origin.y + px(r.y)),
                    size(px(r.w), px(r.h)),
                ),
                gpui::transparent_black(),
            )
            .corner_radii(gpui::Corners {
                top_left: px(c.top_left),
                top_right: px(c.top_right),
                bottom_right: px(c.bottom_right),
                bottom_left: px(c.bottom_left),
            })
        };
        let paint = |window: &mut Window, r: &plan::Rect| {
            if let Some(color) = style.rect_color(r.kind, focused) {
                let mut q = quad(r);
                q.background = color.into();
                window.paint_quad(q);
            }
        };
        let plan = &prepaint.plan;
        window.paint_quad(fill(bounds, style.background));
        if let Some(gutter) = style.gutter_background {
            let area = Bounds::new(origin, size(px(plan.text_x), bounds.size.height));
            window.paint_quad(fill(area, gutter));
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for r in &plan.rects {
                if matches!(
                    r.kind,
                    RectKind::Line(LineKind::Inserted | LineKind::Removed)
                        | RectKind::CurrentLineMargin
                ) {
                    paint(window, r);
                }
            }
            // The margin's frame (`current-line-exact-margin`), without the right edge where
            // the content's overlay continues it.
            for r in &plan.rects {
                if let RectKind::CurrentLineBorder {
                    margin: true,
                    no_right,
                } = r.kind
                {
                    paint_frame(window, style, &quad(r), no_right);
                }
            }
        });
        // Text-area layers are clipped at the gutter and the minimap, like VS Code's
        // scrollable content.
        let content_right = plan.minimap.map_or(bounds.size.width, |mm| px(mm.x));
        let text_area = Bounds::new(
            point(origin.x + px(plan.text_x), origin.y),
            size(
                (content_right - px(plan.text_x)).max(px(0.)),
                bounds.size.height,
            ),
        )
        .intersect(&bounds);
        window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
            for r in &plan.rects {
                if r.kind == RectKind::Line(LineKind::Padding) {
                    let mut q = quad(r);
                    let (on, off) = DIAGONAL_FILL;
                    q.background = pattern_slash(style.diff.diagonal_fill, on, off);
                    window.paint_quad(q);
                }
            }
            for r in &plan.rects {
                if matches!(
                    r.kind,
                    RectKind::CurrentLine
                        | RectKind::Ruler { .. }
                        | RectKind::FoldedBackground
                        | RectKind::InlayBackground(_)
                        | RectKind::Selection
                        | RectKind::SelectionCutout
                        | RectKind::IndentGuide { .. }
                        | RectKind::RangeHighlight
                        | RectKind::FindScope
                        | RectKind::Text(_)
                        | RectKind::WordHighlight
                        | RectKind::WordHighlightStrong
                        | RectKind::WordHighlightText
                        | RectKind::FindMatch
                ) {
                    paint(window, r);
                }
                if let RectKind::Painted(n) = r.kind
                    && let Some(p) = plan.paints.get(n as usize)
                {
                    let mut q = quad(r);
                    q.background = p.background.unwrap_or_default().into();
                    q.corner_radii = gpui::Corners::all(px(p.radius));
                    if let Some((color, [top, right, bottom, left])) = p.border {
                        q.border_widths = gpui::Edges {
                            top: px(top),
                            right: px(right),
                            bottom: px(bottom),
                            left: px(left),
                        };
                        q.border_color = color;
                    }
                    window.paint_quad(q);
                }
                // `box-sizing: border-box` with a 2px border.
                if r.kind == RectKind::MatchHighlight {
                    let mut q = quad(r);
                    q.background = style.match_highlight.into();
                    if let Some(border) = style.match_highlight_border {
                        q.border_widths = gpui::Edges::all(px(2.));
                        q.border_color = border;
                    }
                    window.paint_quad(q);
                }
                if r.kind == RectKind::CurrentFindMatch {
                    window.paint_quad(current_find_match_quad(
                        quad(r),
                        style.find.match_background,
                        style.find.match_border,
                    ));
                }
                // `current-line-exact`: a frame over the row's overlay.
                if let RectKind::CurrentLineBorder {
                    margin: false,
                    no_right,
                } = r.kind
                {
                    paint_frame(window, style, &quad(r), no_right);
                }
                // `box-sizing: border-box` with a 1px border where the theme has one.
                if matches!(
                    r.kind,
                    RectKind::BracketMatch | RectKind::SelectionHighlight
                ) {
                    let h = &style.highlights;
                    let (fill_color, border) = match r.kind {
                        RectKind::BracketMatch => (h.bracket_background, h.bracket_border),
                        _ => (h.selection_background, h.selection_border),
                    };
                    let mut q = quad(r);
                    q.background = fill_color.into();
                    if let Some(border) = border {
                        q.border_widths = gpui::Edges::all(px(1.));
                        q.border_color = border;
                    }
                    window.paint_quad(q);
                }
                // `outline: 1px solid`: outside the placeholder's box.
                if matches!(
                    r.kind,
                    RectKind::SnippetTabstop | RectKind::SnippetFinalTabstop
                ) {
                    let (fill_color, outline) = match r.kind {
                        RectKind::SnippetTabstop => {
                            (style.snippet_tabstop, style.snippet_tabstop_border)
                        }
                        _ => (gpui::transparent_black(), style.snippet_final_border),
                    };
                    let mut q = quad(r);
                    q.background = fill_color.into();
                    window.paint_quad(q);
                    if let Some(outline) = outline {
                        let mut o = quad(&plan::Rect {
                            x: r.x - 1.0,
                            y: r.y - 1.0,
                            w: r.w + 2.0,
                            h: r.h + 2.0,
                            ..*r
                        });
                        o.background = gpui::transparent_black().into();
                        o.border_widths = gpui::Edges::all(px(1.));
                        o.border_color = outline;
                        window.paint_quad(o);
                    }
                }
            }
            paint_squiggles(window, style, origin, &plan.squiggles);
            paint_zone_arrows(window, origin, lh, plan, &prepaint.zone_arrows);
            for (row, line) in plan.rows.iter().zip(&prepaint.lines) {
                let at = point(
                    origin.x + px(plan.text_x - plan.scroll_x),
                    origin.y + px(row.y),
                );
                if let Err(err) = line.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint line");
                }
            }
            for (indicator, x, y) in &prepaint.wrap_indicators {
                let at = point(origin.x + px(*x), origin.y + px(*y));
                if let Err(err) = indicator.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint a wrap indicator");
                }
            }
            for (hint, x, y) in &prepaint.hints {
                let at = point(
                    origin.x + px(plan.text_x - plan.scroll_x + x),
                    origin.y + px(*y),
                );
                if let Err(err) = hint.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint an inlay hint");
                }
            }
            paint_whitespace(window, style, origin, lh, plan);
            for r in &plan.rects {
                match r.kind {
                    RectKind::Cursor => paint(window, r),
                    // `.dnd-target`: `border-right: 2px dotted` (2px dots, 2px apart).
                    RectKind::DndTarget => {
                        let mut y = r.y;
                        while y + 2.0 <= r.y + r.h {
                            let dot = Bounds::new(
                                point(origin.x + px(r.x), origin.y + px(y)),
                                size(px(r.w), px(2.)),
                            );
                            window.paint_quad(fill(dot, style.dnd_target_border));
                            y += 4.0;
                        }
                    }
                    // A transparent box with a 1px border.
                    RectKind::CursorOutline => {
                        let mut q = quad(r);
                        q.border_widths = gpui::Edges::all(px(1.));
                        q.border_color = style.cursor;
                        window.paint_quad(q);
                    }
                    _ => {}
                }
            }
            for (glyph, x, y) in &prepaint.cursor_glyphs {
                let at = point(origin.x + px(*x), origin.y + px(*y));
                if let Err(err) = glyph.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint the character under the cursor");
                }
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for r in &plan.rects {
                let RectKind::QuickDiff { kind, secondary } = r.kind else {
                    continue;
                };
                let color = style.diff.mark(kind, secondary);
                match kind {
                    QuickDiffKind::Added => paint(window, r),
                    QuickDiffKind::Modified => {
                        let mut q = quad(r);
                        let (on, off) = MODIFIED_PATTERN;
                        q.background = pattern_slash(color, on, off);
                        window.paint_quad(q);
                    }
                    QuickDiffKind::Deleted => {
                        let (x, y) = (origin.x + px(r.x), origin.y + px(r.y));
                        let mut b = PathBuilder::fill();
                        b.move_to(point(x, y));
                        b.line_to(point(x + px(r.w), y + px(r.h / 2.0)));
                        b.line_to(point(x, y + px(r.h)));
                        b.close();
                        match b.build() {
                            Ok(path) => window.paint_path(path, color),
                            Err(err) => tracing::warn!(?err, "failed to build a deleted mark"),
                        }
                    }
                }
            }
            for r in &plan.rects {
                let RectKind::Sign(kind) = r.kind else {
                    continue;
                };
                let (Some(color), icon) = (
                    style.rect_color(r.kind, focused),
                    if kind == LineKind::Removed {
                        nv_icons::Icon::Remove
                    } else {
                        nv_icons::Icon::Add
                    },
                ) else {
                    continue;
                };
                let text: SharedString = icon.glyph().to_string().into();
                let run = TextRun {
                    font: font(nv_icons::FONT_FAMILY),
                    ..plain_run(style, text.len(), color)
                };
                let sign = window
                    .text_system()
                    .shape_line(text, px(plan::SIGN_SIZE), &[run], None);
                let at = point(origin.x + px(r.x), origin.y + px(r.y));
                if let Err(err) = sign.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint a diff sign");
                }
            }
            for (number, y, left) in &prepaint.numbers {
                let x = if *left {
                    origin.x + px(plan.number_left)
                } else {
                    origin.x + px(plan.number_right) - number.width()
                };
                let at = point(x, origin.y + px(*y));
                if let Err(err) = number.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint line number");
                }
            }
            for (icon, x, y) in &prepaint.fold_icons {
                let at = point(origin.x + px(*x), origin.y + px(*y));
                if let Err(err) = icon.paint(at, lh, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%err, "failed to paint a folding control");
                }
            }
            if let Some(ruler) = &plan.overview {
                paint_overview(window, origin, ruler);
            }
            if let (Some(widget), Some(paints)) = (&plan.sticky, &prepaint.sticky) {
                paint_sticky(window, cx, style, origin, lh, widget, paints);
                for r in plan
                    .rects
                    .iter()
                    .filter(|r| r.kind == RectKind::StickyBorder)
                {
                    paint(window, r);
                }
            }
            // `.minimap{z-index:5}` is above `.sticky-widget{z-index:4}`.
            if let Some(mm) = &plan.minimap {
                if prepaint.minimap_visible {
                    // The canvas is opaque: the gutter, the margin and the bands behind a
                    // left-hand minimap do not show through its translucent characters.
                    if let Some(ms) = &style.minimap {
                        let r = plan::Rect::new(
                            RectKind::Selection,
                            mm.x,
                            0.0,
                            mm.width,
                            bounds.size.height.as_f32(),
                        );
                        let mut q = quad(&r);
                        q.background = ms.fill(style.background).into();
                        window.paint_quad(q);
                    }
                    let runs = (mm.start_row..)
                        .zip(prepaint.minimap.iter())
                        .flat_map(|(row, runs)| runs.iter().map(move |r| mm.place(row, r)));
                    for run in runs {
                        let c = style.token(run.highlight).color.unwrap_or(style.foreground);
                        let r = plan::Rect::new(RectKind::Selection, run.x, run.y, run.w, run.h);
                        let mut q = quad(&r);
                        q.background = c.opacity(MINIMAP_CHAR_OPACITY).into();
                        window.paint_quad(q);
                    }
                    // The selections, then the tints, over the chars.
                    if let Some(ms) = &style.minimap {
                        for d in plan.minimap_decos.iter() {
                            let r = plan::Rect::new(RectKind::Selection, d.x, d.y, d.w, d.h);
                            let mut q = quad(&r);
                            q.background = ms.color(d.kind, style).into();
                            window.paint_quad(q);
                        }
                    }
                    if let Some(c) = prepaint.slider {
                        let r = plan::Rect::new(
                            RectKind::ScrollbarThumb,
                            mm.x,
                            mm.slider_top,
                            mm.width,
                            mm.slider_height,
                        );
                        let mut q = quad(&r);
                        q.background = c.into();
                        window.paint_quad(q);
                    }
                }
                // `.minimap-shadow-visible`: 6px left of the minimap, a soft edge.
                if prepaint.minimap_shadow {
                    let r = plan::Rect::new(
                        RectKind::Selection,
                        mm.x - crate::style::MINIMAP_SHADOW_WIDTH,
                        0.0,
                        crate::style::MINIMAP_SHADOW_WIDTH,
                        bounds.size.height.as_f32(),
                    );
                    let mut q = quad(&r);
                    let edge = gpui::hsla(0., 0., 0., crate::style::MINIMAP_SHADOW_ALPHA);
                    q.background = gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(gpui::hsla(0., 0., 0., 0.), 0.),
                        gpui::linear_color_stop(edge, 1.),
                    );
                    window.paint_quad(q);
                }
            }
            for r in &plan.rects {
                let (opacity, state) = match r.kind {
                    RectKind::ScrollbarThumb => prepaint.sliders[0],
                    RectKind::HorizontalScrollbarThumb => prepaint.sliders[1],
                    _ => continue,
                };
                if opacity > 0.0 {
                    let mut q = quad(r);
                    q.background = style.slider_color(state, opacity).into();
                    window.paint_quad(q);
                }
            }
        });
        if let Some(hitbox) = &prepaint.sticky_hitbox {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        for hitbox in &prepaint.arrow_hitboxes {
            window.set_cursor_style(CursorStyle::Arrow, hitbox);
        }
        if prepaint.animating {
            window.request_animation_frame();
        }
        // A drag follows the pointer anywhere in the window (element listeners only see it
        // while it hovers the editor), and ends wherever the button comes up.
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && ev.pressed_button == Some(MouseButton::Left) {
                view.update(cx, |v, cx| v.drag_to(ev.position, ev.modifiers, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            if ev.button == MouseButton::Left {
                view.update(cx, |v, cx| v.end_drag(ev.position, ev.modifiers, cx));
            }
            if matches!(ev.button, MouseButton::Left | MouseButton::Middle) {
                view.update(cx, |v, cx| {
                    v.fold_mouse_up(ev.position, ev.button, ev.modifiers, cx)
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_editor::BracketClass;
    use nv_theme::Theme;

    fn run(bracket: Option<BracketClass>, link: bool) -> plan::Run {
        plan::Run {
            len: 1,
            highlight: None,
            underline: false,
            faded: false,
            struck: false,
            link,
            semantic: None,
            painted: None,
            bracket,
            inject: None,
            control: false,
            match_foreground: false,
            find_text: None,
        }
    }

    #[test]
    fn find_text_runs_take_the_find_foregrounds_where_set() {
        let mut style = EditorStyle::from_theme(&Theme::dark_2026());
        style.foreground = gpui::hsla(0.4, 0.5, 0.5, 1.0);
        let current = gpui::hsla(0.1, 0.5, 0.9, 1.0);
        let other = gpui::hsla(0.2, 0.5, 0.1, 1.0);
        let mut runs = vec![
            plan::Run {
                find_text: Some(plan::FindMatchText::Current),
                ..run(None, false)
            },
            plan::Run {
                find_text: Some(plan::FindMatchText::Highlight),
                ..run(None, false)
            },
            run(None, false),
        ];
        style.find.match_foreground = Some(current);
        style.find.match_highlight_foreground = Some(other);
        let got = text_runs(&style, &[], &[], &runs);
        assert_eq!(got[0].color, current);
        assert_eq!(got[1].color, other);
        assert_eq!(got[2].color, style.foreground);

        // Where a foreground is unset, the token colour is kept.
        style.find.match_foreground = None;
        style.find.match_highlight_foreground = None;
        runs[0].find_text = Some(plan::FindMatchText::Current);
        assert_eq!(
            text_runs(&style, &[], &[], &runs)[0].color,
            style.foreground
        );
    }

    #[test]
    fn a_bracket_run_takes_its_class_colour_over_the_token_and_under_a_link() {
        let style = EditorStyle::from_theme(&Theme::dark_2026());
        let runs = text_runs(
            &style,
            &[],
            &[],
            &[
                run(None, false),
                run(Some(BracketClass::Level(1)), false),
                run(Some(BracketClass::Unexpected), false),
                run(Some(BracketClass::Level(1)), true),
            ],
        );
        assert_eq!(runs[0].color, style.foreground);
        assert_eq!(
            runs[1].color,
            style.brackets.colors[1 % style.brackets.colors.len()]
        );
        assert_eq!(runs[2].color, style.brackets.unexpected.expect("a colour"));
        assert_eq!(runs[3].color, style.link);
    }

    #[test]
    fn a_class_without_a_colour_leaves_the_token_colour() {
        let mut style = EditorStyle::from_theme(&Theme::dark_2026());
        style.brackets.colors.clear();
        let runs = text_runs(
            &style,
            &[],
            &[],
            &[run(Some(BracketClass::Level(0)), false)],
        );
        assert_eq!(runs[0].color, style.foreground);
    }

    #[test]
    fn the_current_find_match_quad_has_its_border_only_when_set() {
        let bg = Hsla {
            h: 0.5,
            s: 0.5,
            l: 0.5,
            a: 0.5,
        };
        let border = Hsla {
            h: 0.1,
            s: 0.8,
            l: 0.6,
            a: 1.0,
        };
        let q = current_find_match_quad(
            fill(
                Bounds::new(point(px(0.), px(0.)), size(px(20.), px(18.))),
                gpui::transparent_black(),
            ),
            bg,
            Some(border),
        );
        assert_eq!(q.border_widths, gpui::Edges::all(px(2.)));
        assert_eq!(q.border_color, border);
        let unbordered = current_find_match_quad(
            fill(
                Bounds::new(point(px(0.), px(0.)), size(px(20.), px(18.))),
                gpui::transparent_black(),
            ),
            bg,
            None,
        );
        assert_eq!(unbordered.border_widths, gpui::Edges::all(px(0.)));
    }
}
