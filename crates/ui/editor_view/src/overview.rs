//! The overview ruler (VS Code `mKt` renderer and `_Bi` collector): the vertical scrollbar's
//! column, with a mark for each find match, occurrence, diagnostic and change, and a mark
//! for each cursor. Coordinates are logical pixels from the ruler's top; the canvas
//! arithmetic runs in device pixels (`ratio`), floors included, as VS Code's does.
use crate::{
    EditorStyle,
    plan::{Metrics, SCROLLBAR_WIDTH, ViewState, WordHighlight, scroll_height},
};
use nv_editor::{Editor, Squiggle};
use std::collections::HashMap;

/// `overviewRulerLanes` (option 95): not a user setting.
pub const OVERVIEW_LANES: u32 = 3;
/// A mark is at least this many device pixels tall (`6 * pixelRatio`).
pub const MIN_MARK: f32 = 6.0;
pub const CURSOR_MARK: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Left = 1,
    Center = 2,
    Right = 4,
    Full = 7,
}

/// The x and width of each lane bit mask (`_initLanes`), in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneGeometry {
    pub x: [f32; 8],
    pub w: [f32; 8],
}

/// `_initLanes(1, width, lanes)`.
pub fn lanes(width: f32, lane_count: u32) -> LaneGeometry {
    let o = 1.0;
    let i = width - o;
    let (x, w) = if lane_count >= 3 {
        let n = (i / 3.0).floor();
        let r = n;
        let a = i - n - r;
        let (c, l, u) = (o, o + n, o + n + a);
        (
            [0.0, c, l, c, u, c, l, c],
            [0.0, n, a, n + a, r, n + a + r, a + r, n + a + r],
        )
    } else if lane_count == 2 {
        let n = (i / 2.0).floor();
        let r = i - n;
        let (a, c) = (o, o + n);
        (
            [0.0, a, a, a, c, a, a, a],
            [0.0, n, n, n, r, n + r, n + r, n + r],
        )
    } else {
        ([0.0, o, o, o, o, o, o, o], [0.0, i, i, i, i, i, i, i])
    };
    LaneGeometry { x, w }
}

/// A decoration on the ruler: the resolved colour as 0xRRGGBBAA (VS Code's group key).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverviewItem {
    pub rgba: u32,
    pub z: i32,
    pub lane: Lane,
    /// Display rows.
    pub start_row: u32,
    pub end_row: u32,
}

/// A rectangle to fill, in ruler-local pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverviewMark {
    pub rgba: u32,
    pub lane: Lane,
    pub y: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorMark {
    pub rgba: u32,
    pub y: f32,
    pub h: f32,
}

/// One colour's ranges: `(lane, first row, last row)` (`Pye` with its `data` triples).
struct Group {
    rgba: u32,
    z: i32,
    ranges: Vec<(Lane, u32, u32)>,
}

/// `_Bi.accept` over `items` in document order, then the groups in paint order.
fn collect(items: &[OverviewItem]) -> Vec<Group> {
    let mut by_colour: HashMap<u32, usize> = HashMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for item in items {
        match by_colour.get(&item.rgba) {
            Some(&g) => {
                let ranges = &mut groups[g].ranges;
                let last = ranges.last_mut().expect("a group has a range");
                if last.0 == item.lane && last.2 + 1 >= item.start_row {
                    last.2 = last.2.max(item.end_row);
                } else {
                    ranges.push((item.lane, item.start_row, item.end_row));
                }
            }
            None => {
                by_colour.insert(item.rgba, groups.len());
                groups.push(Group {
                    rgba: item.rgba,
                    z: item.z,
                    ranges: vec![(item.lane, item.start_row, item.end_row)],
                });
            }
        }
    }
    groups.sort_by_key(|g| (g.z, g.rgba));
    groups
}

/// [`layout_marks_at`] on a 1x display.
pub fn layout_marks(
    items: &[OverviewItem],
    line_top: &dyn Fn(u32) -> f32,
    scroll_height: f32,
    height: f32,
    line_height: f32,
) -> Vec<OverviewMark> {
    layout_marks_at(items, line_top, scroll_height, height, line_height, 1.0)
}

/// The rectangles of the canvas loop (`_render`): `height` and the results are logical pixels,
/// the floors happen in device pixels (`ratio` per logical one).
pub fn layout_marks_at(
    items: &[OverviewItem],
    line_top: &dyn Fn(u32) -> f32,
    scroll_height: f32,
    height: f32,
    line_height: f32,
    ratio: f32,
) -> Vec<OverviewMark> {
    let ratio = f64::from(if ratio > 0.0 { ratio } else { 1.0 });
    let canvas = (f64::from(height) * ratio).floor();
    if canvas <= 0.0 || scroll_height <= 0.0 {
        return Vec::new();
    }
    let scale = canvas / f64::from(scroll_height);
    let min = (f64::from(MIN_MARK) * ratio).floor();
    let half = (min / 2.0).floor();
    let mut out = Vec::new();
    for group in collect(items) {
        let (mut lane, mut start, mut end) = (Lane::Left, 0.0f64, 0.0f64);
        let flush = |out: &mut Vec<OverviewMark>, lane, start: f64, end: f64| {
            out.push(OverviewMark {
                rgba: group.rgba,
                lane,
                y: (start / ratio) as f32,
                h: ((end - start) / ratio) as f32,
            });
        };
        for (k, &(l, first, last)) in group.ranges.iter().enumerate() {
            let mut u = (f64::from(line_top(first)) * scale).floor();
            let mut z = ((f64::from(line_top(last)) + f64::from(line_height)) * scale).floor();
            if z - u < min {
                let mut mid = ((u + z) / 2.0).floor();
                if mid < half {
                    mid = half;
                } else if mid + half > canvas {
                    mid = canvas - half;
                }
                u = mid - half;
                z = mid + half;
            }
            if u > end + 1.0 || l != lane || k == 0 {
                if k != 0 {
                    flush(&mut out, lane, start, end);
                }
                lane = l;
                start = u;
                end = z;
            } else if z > end {
                end = z;
            }
        }
        flush(&mut out, lane, start, end);
    }
    out
}

/// [`layout_cursors_at`] on a 1x display.
pub fn layout_cursors(
    rows_and_colours: &[(u32, u32)],
    line_top: &dyn Fn(u32) -> f32,
    scroll_height: f32,
    height: f32,
) -> Vec<CursorMark> {
    layout_cursors_at(rows_and_colours, line_top, scroll_height, height, 1.0)
}

/// The cursor loop of `_render`: 2 device pixels tall, merged when their rectangles touch
/// and their colour is the same. A colour of 0 is none (the cursor is skipped).
pub fn layout_cursors_at(
    rows_and_colours: &[(u32, u32)],
    line_top: &dyn Fn(u32) -> f32,
    scroll_height: f32,
    height: f32,
    ratio: f32,
) -> Vec<CursorMark> {
    let ratio = f64::from(if ratio > 0.0 { ratio } else { 1.0 });
    let canvas = (f64::from(height) * ratio).floor();
    if canvas <= 0.0 || scroll_height <= 0.0 {
        return Vec::new();
    }
    let scale = canvas / f64::from(scroll_height);
    let tall = (f64::from(CURSOR_MARK) * ratio).floor();
    let half = (tall / 2.0).floor();
    let mut out = Vec::new();
    let (mut start, mut end, mut colour) = (-100.0f64, -100.0f64, 0u32);
    let push = |out: &mut Vec<CursorMark>, colour: u32, start: f64, end: f64| {
        out.push(CursorMark {
            rgba: colour,
            y: (start / ratio) as f32,
            h: ((end - start) / ratio) as f32,
        });
    };
    for (k, &(row, c)) in rows_and_colours.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let mut u = (f64::from(line_top(row)) * scale).floor();
        if u < half {
            u = half;
        } else if u + half > canvas {
            u = canvas - half;
        }
        let z = u - half;
        let e = z + tall;
        if z > end + 1.0 || c != colour {
            if k != 0 && colour != 0 {
                push(&mut out, colour, start, end);
            }
            start = z;
            end = e;
        } else if e > end {
            end = e;
        }
        colour = c;
    }
    if colour != 0 {
        push(&mut out, colour, start, end);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverviewPlan {
    /// The ruler's left edge in the editor, its width and its height.
    pub x: f32,
    pub width: f32,
    pub height: f32,
    /// Device pixels per logical pixel the marks were laid out in.
    pub ratio: f32,
    /// Lane geometry in logical pixels.
    pub geometry: LaneGeometry,
    pub marks: std::rc::Rc<[OverviewMark]>,
    pub cursors: Vec<CursorMark>,
    /// The 1px left and top lines.
    pub border: Option<u32>,
    pub background: Option<u32>,
}

impl OverviewPlan {
    /// The x and width of `lane`, from the editor's left edge.
    pub fn lane_span(&self, lane: Lane) -> (f32, f32) {
        let i = lane as usize;
        (self.x + self.geometry.x[i], self.geometry.w[i])
    }
}

/// The ruler's items for the current state, in document order (the order of the first row),
/// before layout. Find matches and the occurrences of the word are skipped when the style has
/// no colour for them.
pub fn overview_items(
    editor: &Editor,
    state: &ViewState,
    style: &EditorStyle,
) -> Vec<OverviewItem> {
    let o = &style.overview;
    let row = |offset: usize| editor.display_row(offset);
    let mut items = Vec::new();
    let mut push = |colour: Option<u32>, z: i32, lane: Lane, range: &std::ops::Range<usize>| {
        if let Some(rgba) = colour {
            let (start_row, end_row) = (row(range.start), row(range.end));
            items.push(OverviewItem {
                rgba,
                z,
                lane,
                start_row,
                end_row: end_row.max(start_row),
            });
        }
    };
    for m in state.find_matches.iter() {
        push(o.find, 10, Lane::Center, m);
    }
    if let Some(m) = &state.current_match {
        push(o.find, 13, Lane::Center, m);
    }
    for (range, kind) in state.word_highlights.iter() {
        let colour = match kind {
            WordHighlight::Read => o.word_read,
            WordHighlight::Write => o.word_write,
            WordHighlight::Text => o.word_text,
        };
        push(colour, 0, Lane::Center, range);
    }
    if let Some(range) = &state.range_highlight {
        push(o.range, 0, Lane::Full, range);
    }
    // A pair `matchBracket` found marks both brackets; an enclosing one does not.
    for pair in state.bracket_match.iter().filter(|p| p.overview) {
        push(o.bracket, 0, Lane::Center, &pair.open);
        push(o.bracket, 0, Lane::Center, &pair.close);
    }
    // The occurrences of the selection are the provider's marks when one is registered.
    if !state.document_highlights_active {
        for r in state.selection_highlights.iter() {
            push(o.selection_highlight, 0, Lane::Center, r);
        }
    }
    let diagnostics = editor.diagnostics();
    for d in diagnostics.iter() {
        let (colour, z) = match d.squiggle {
            Some(Squiggle::Error) => (o.error, 30),
            Some(Squiggle::Warning) => (o.warning, 20),
            Some(Squiggle::Info) => (o.info, 10),
            _ => continue,
        };
        push(colour, z, Lane::Right, &d.range);
    }
    let rope = editor.rope();
    let map = editor.display_map();
    for mark in &state.decorations.marks {
        use crate::plan::QuickDiffKind::*;
        let colour = match mark.kind {
            Modified => o.modified,
            Added => o.added,
            Deleted => o.deleted,
        };
        let Some(rgba) = colour else { continue };
        let first = mark.rows.start;
        let last = mark.rows.end.saturating_sub(1).max(first);
        items.push(OverviewItem {
            rgba,
            z: 0,
            lane: Lane::Left,
            start_row: map.first_row_of(&rope, first),
            end_row: map.first_row_of(&rope, last),
        });
    }
    items.sort_by_key(|i| i.start_row);
    items
}

/// The ruler for the editor's state, `None` when the style hides it. The cursor marks are
/// cheap and follow every selection change; `marks` lets a caller keep the (expensive) marks
/// of the last frame while nothing they depend on changed.
pub fn build_overview_with(
    editor: &Editor,
    state: &ViewState,
    m: &Metrics,
    style: &EditorStyle,
    marks: Option<std::rc::Rc<[OverviewMark]>>,
) -> Option<OverviewPlan> {
    if m.height <= 0.0 || m.width < SCROLLBAR_WIDTH {
        return None;
    }
    let ratio = if state.guides.scale > 0.0 {
        state.guides.scale
    } else {
        1.0
    };
    let width = SCROLLBAR_WIDTH;
    let height = m.height;
    let total = scroll_height(editor, m, state.max_line_width);
    let line_top = |row: u32| editor.layout_row(row) * m.line_height;
    let marks = marks.unwrap_or_else(|| {
        let items = overview_items(editor, state, style);
        layout_marks_at(&items, &line_top, total, height, m.line_height, ratio).into()
    });
    let cursors = if style.display.hide_cursor_in_overview_ruler {
        Vec::new()
    } else {
        let sels = editor.selections();
        let many = sels.len() > 1;
        if !many {
            // One cursor: no list to build or sort.
            let r = sels.primary();
            let one = [(
                editor.display_row(r.head),
                style.overview.cursor.unwrap_or(0),
            )];
            layout_cursors_at(&one, &line_top, total, height, ratio)
        } else {
            let primary = sels.primary_index();
            let ranges = sels.ranges();
            let heads_ordered = ranges.windows(2).all(|w| w[0].head <= w[1].head);
            let rows: Vec<(u32, u32)> = if heads_ordered {
                ranges
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let colour = if i == primary {
                            style.overview.cursor_primary
                        } else {
                            style.overview.cursor_secondary
                        };
                        (editor.display_row(r.head), colour.unwrap_or(0))
                    })
                    .collect()
            } else {
                let mut at: Vec<(usize, u32, u32)> = ranges
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let colour = if i == primary {
                            style.overview.cursor_primary
                        } else {
                            style.overview.cursor_secondary
                        };
                        (r.head, editor.display_row(r.head), colour.unwrap_or(0))
                    })
                    .collect();
                editor
                    .overview_cursor_sorts_counter()
                    .set(editor.overview_cursor_sorts() + 1);
                at.sort_by_key(|&(head, ..)| head);
                at.iter().map(|&(_, row, c)| (row, c)).collect()
            };
            layout_cursors_at(&rows, &line_top, total, height, ratio)
        }
    };
    let border = if style.display.overview_ruler_border {
        style.overview.border
    } else {
        None
    };
    let g = lanes((width * ratio).floor(), OVERVIEW_LANES);
    let geometry = LaneGeometry {
        x: g.x.map(|v| v / ratio),
        w: g.w.map(|v| v / ratio),
    };
    Some(OverviewPlan {
        x: (m.width - width).max(0.0),
        width,
        height,
        ratio,
        geometry,
        marks,
        cursors,
        border,
        background: style.overview.background.or_else(|| {
            // The bundle needs the minimap on and on the right (`l && u === "right"`).
            style
                .minimap
                .as_ref()
                .is_some_and(|m| m.side == nv_settings::MinimapSide::Right)
                .then_some(style.overview.editor_background)
        }),
    })
}

/// [`build_overview_with`] building everything.
pub fn build_overview(
    editor: &Editor,
    state: &ViewState,
    m: &Metrics,
    style: &EditorStyle,
) -> Option<OverviewPlan> {
    build_overview_with(editor, state, m, style, None)
}

/// What the ruler's marks depend on besides the style: a frame with the same key reuses the
/// last frame's marks (scrolling never changes them).
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewKey {
    version: u64,
    display: u64,
    diagnostics: u64,
    find: (usize, usize),
    current: Option<std::ops::Range<usize>>,
    words: u64,
    range: Option<std::ops::Range<usize>>,
    brackets: (usize, usize),
    selection: (usize, usize, bool),
    decorations: usize,
    sizes: [u32; 3],
    /// The device pixel ratio the marks were floored with.
    ratio: u32,
}

pub fn overview_key(editor: &Editor, state: &ViewState, m: &Metrics) -> OverviewKey {
    OverviewKey {
        version: editor.version(),
        display: editor.display_generation(),
        diagnostics: editor.diagnostics_generation(),
        find: (
            state.find_matches.as_ptr() as usize,
            state.find_matches.len(),
        ),
        current: state.current_match.clone(),
        words: state.words_epoch,
        range: state.range_highlight.clone(),
        brackets: (
            state.bracket_match.as_ptr() as usize,
            state.bracket_match.len(),
        ),
        selection: (
            state.selection_highlights.as_ptr() as usize,
            state.selection_highlights.len(),
            state.document_highlights_active,
        ),
        decorations: std::rc::Rc::as_ptr(&state.decorations) as usize,
        sizes: [
            m.height.to_bits(),
            m.line_height.to_bits(),
            scroll_height(editor, m, state.max_line_width).to_bits(),
        ],
        ratio: state.guides.scale.to_bits(),
    }
}

/// Put the ruler into `plan`. `cache` keeps the last marks with the key they were made for.
pub fn attach_overview(
    plan: &mut crate::plan::RenderPlan,
    editor: &Editor,
    style: &EditorStyle,
    m: &Metrics,
    state: &ViewState,
    cache: &mut Option<(OverviewKey, std::rc::Rc<[OverviewMark]>)>,
) {
    let key = overview_key(editor, state, m);
    let reused = cache
        .as_ref()
        .filter(|(k, _)| *k == key)
        .map(|(_, marks)| marks.clone());
    let kept = reused.is_some();
    plan.overview = build_overview_with(editor, state, m, style, reused);
    if let (Some(o), false) = (&plan.overview, kept) {
        *cache = Some((key, o.marks.clone()));
    }
}
