//! The minimap's geometry, a port of VS Code's `EditorLayoutInfoComputer._computeMinimapLayout`
//! and `computeContainedMinimapLineCount` (bundle 1.141.0, `workbench.desktop.main.js`
//! offsets ~417 900 and ~418 300) and of the line sampling of `lKt.compute`. The arithmetic is
//! `f64` with the same `floor`, `ceil` and `round` as the bundle, so the numbers agree.
pub use nv_settings::{MinimapAutohide, MinimapSide, MinimapSize};

/// `BK` (`Sq` in the bundle): canvas pixels before the first char.
pub const MINIMAP_GUTTER_PX: f32 = 8.0;

/// `editor.minimap.*` as the geometry reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapOptions {
    pub side: MinimapSide,
    pub size: MinimapSize,
    pub render_characters: bool,
    pub max_column: u32,
    pub scale: u32,
    /// `showSlider: always`.
    pub show_slider_always: bool,
    /// The window's scale factor.
    pub pixel_ratio: f32,
}

impl Default for MinimapOptions {
    fn default() -> Self {
        Self {
            side: MinimapSide::Right,
            size: MinimapSize::Proportional,
            render_characters: true,
            max_column: 120,
            scale: 1,
            show_slider_always: false,
            pixel_ratio: 1.0,
        }
    }
}

impl MinimapOptions {
    pub fn with_max_column(self, max_column: u32) -> Self {
        Self { max_column, ..self }
    }
}

/// How a char is drawn (`renderMinimap`: 1 characters, 2 blocks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapRender {
    Characters,
    Blocks,
}

/// The editor's layout inputs of `_computeMinimapLayout`, in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryInput {
    pub outer_width: f32,
    pub outer_height: f32,
    pub line_height: f32,
    pub typical_char_width: f32,
    pub vertical_scrollbar_width: f32,
    pub view_line_count: u32,
    /// The width left after the glyph margin, line numbers and line decorations, without the
    /// minimap.
    pub remaining_width: f32,
    pub is_viewport_wrapping: bool,
}

/// What `fit` compares to know the previous layout was computed for the same settings
/// (`stableMinimapLayoutInput`: everything but the line count).
#[derive(Clone, Copy, Debug, PartialEq)]
struct StableKey {
    outer_height: f32,
    line_height: f32,
    typical_char_width: f32,
    pixel_ratio: f32,
    scale: u32,
    show_slider_always: bool,
    render_characters: bool,
    max_column: u32,
    size: MinimapSize,
    side: MinimapSide,
    vertical_scrollbar_width: f32,
    is_viewport_wrapping: bool,
}

/// `stableMinimapLayoutInput`, `stableFitRemainingWidth` and `stableFitMaxMinimapScale`: while
/// the viewport wraps, a `fit` minimap that was stretched stays stretched (and at the same
/// scale) as long as the remaining width does not grow, so wrapping does not make it flicker
/// between two layouts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StableFit {
    input: Option<StableKey>,
    remaining_width: f64,
    max_scale: u32,
}

/// The computed minimap (`EditorLayoutInfo.minimap` and what the renderer derives from it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapGeometry {
    pub render: MinimapRender,
    /// CSS pixels from the editor's left edge, and wide.
    pub left: f32,
    pub width: f32,
    /// `minimapScale` and `minimapLineHeight` (device pixels).
    pub scale: u32,
    pub device_line_height: u32,
    /// CSS pixels: one minimap row, one char, the space before the first char.
    pub row_pitch: f32,
    pub char_width: f32,
    pub gutter: f32,
    /// Where the chars sit inside a row and how tall they are (CSS pixels).
    pub text_offset: f32,
    pub text_height: f32,
    pub canvas_height: u32,
    pub height_is_editor_height: bool,
    pub sampling: bool,
    pub stable: StableFit,
}

/// JS `Math.round`.
fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `computeContainedMinimapLineCount`'s result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContainedLines {
    pub typical_viewport_lines: f32,
    pub extra_before: u32,
    /// Fractional when the viewport is not a whole number of lines (`e - 1`).
    pub extra_beyond: f32,
    pub desired_ratio: f32,
    pub minimap_line_count: u32,
}

fn contained(
    view_line_count: u32,
    height: f64,
    line_height: f64,
    ratio: f64,
) -> (f64, f64, f64, u32) {
    let typical = height / line_height;
    // `scrollBeyondLastLine` is true and there is no padding.
    let beyond = (typical - 1.0).max(0.0);
    let desired = (f64::from(view_line_count) + beyond) / (ratio * height);
    // A cast from a NaN or an infinity is 0 or `u32::MAX`: a zero-height editor has no rows.
    let count = (f64::from(view_line_count) / desired).floor() as u32;
    (typical, beyond, desired, count)
}

/// `computeContainedMinimapLineCount` with `scrollBeyondLastLine` true and no padding.
pub fn contained_line_count(
    view_line_count: u32,
    height: f32,
    line_height: f32,
    pixel_ratio: f32,
) -> ContainedLines {
    let (typical, beyond, desired, count) = contained(
        view_line_count,
        f64::from(height),
        f64::from(line_height),
        f64::from(pixel_ratio),
    );
    ContainedLines {
        typical_viewport_lines: typical as f32,
        extra_before: 0,
        extra_beyond: beyond as f32,
        desired_ratio: desired as f32,
        minimap_line_count: count,
    }
}

/// The sampled view line (1-based) of each minimap line (`lKt.compute`, first-time branch):
/// minimap line `k` (0-based) shows `round(k * S / L + S / (2 * L))`, the last one is `S`.
/// Empty when `minimap_line_count >= view_line_count` (nothing is sampled).
pub fn sampled_lines(view_line_count: u32, minimap_line_count: u32) -> Vec<u32> {
    if minimap_line_count >= view_line_count || minimap_line_count == 0 {
        return Vec::new();
    }
    (0..minimap_line_count)
        .map(|k| sampled_line(k, view_line_count, minimap_line_count))
        .collect()
}

/// [`sampled_lines`]' entry `k` (0-based), computed on its own.
pub fn sampled_line(k: u32, view_line_count: u32, minimap_line_count: u32) -> u32 {
    if k + 1 >= minimap_line_count {
        return view_line_count;
    }
    let (s, l) = (f64::from(view_line_count), f64::from(minimap_line_count));
    (round(f64::from(k) * s / l + s / (2.0 * l)) as u32).clamp(1, view_line_count)
}

/// `_computeMinimapLayout` for an enabled minimap. `stable` is what the previous call
/// returned in [`MinimapGeometry::stable`] (the default for the first).
pub fn compute_geometry(
    opts: &MinimapOptions,
    input: &GeometryInput,
    stable: StableFit,
) -> MinimapGeometry {
    let ratio = f64::from(opts.pixel_ratio);
    let (outer_width, outer_height) = (f64::from(input.outer_width), f64::from(input.outer_height));
    let line_height = f64::from(input.line_height);
    let typical = f64::from(input.typical_char_width);
    let key = StableKey {
        outer_height: input.outer_height,
        line_height: input.line_height,
        typical_char_width: input.typical_char_width,
        pixel_ratio: opts.pixel_ratio,
        scale: opts.scale,
        show_slider_always: opts.show_slider_always,
        render_characters: opts.render_characters,
        max_column: opts.max_column,
        size: opts.size,
        side: opts.side,
        vertical_scrollbar_width: input.vertical_scrollbar_width,
        is_viewport_wrapping: input.is_viewport_wrapping,
    };
    let same_inputs = stable.input == Some(key);
    let mut scale = if ratio >= 2.0 {
        round(f64::from(opts.scale) * 2.0)
    } else {
        f64::from(opts.scale)
    };
    let view_lines = input.view_line_count;
    let remaining = f64::from(input.remaining_width);
    let wrapping = input.is_viewport_wrapping;
    let char_rows = if opts.render_characters { 2.0 } else { 3.0 };
    let mut canvas_height = (ratio * outer_height).floor();
    let (mut height_is_editor, mut sampling) = (false, false);
    let mut device_line_height = char_rows * scale;
    let mut unit = scale / ratio;
    let mut z = 1.0;
    let mut stable = stable;
    if matches!(opts.size, MinimapSize::Fill | MinimapSize::Fit) {
        let before = 0.0;
        let (typical_lines, beyond, desired, count) =
            contained(view_lines, outer_height, line_height, ratio);
        let rows = f64::from(view_lines);
        if rows / f64::from(count) > 1.0 {
            height_is_editor = true;
            sampling = true;
            scale = 1.0;
            device_line_height = 1.0;
            unit = scale / ratio;
        } else {
            let mut stretch = false;
            let mut max_scale = scale + 1.0;
            if opts.size == MinimapSize::Fit {
                let needed = ((before + rows + beyond) * device_line_height).ceil();
                if wrapping && same_inputs && remaining <= stable.remaining_width {
                    stretch = true;
                    max_scale = f64::from(stable.max_scale);
                } else {
                    stretch = needed > canvas_height;
                }
            }
            if opts.size == MinimapSize::Fill || stretch {
                height_is_editor = true;
                let before_scale = scale;
                device_line_height = (line_height * ratio).min(1f64.max((1.0 / desired).floor()));
                if wrapping && same_inputs && remaining <= stable.remaining_width {
                    max_scale = f64::from(stable.max_scale);
                }
                scale = max_scale.min(1f64.max((device_line_height / char_rows).floor()));
                if scale > before_scale {
                    z = 2f64.min(scale / before_scale);
                }
                unit = scale / ratio / z;
                canvas_height =
                    (typical_lines.max(before + rows + beyond) * device_line_height).ceil();
                if wrapping {
                    stable = StableFit {
                        input: Some(key),
                        remaining_width: remaining,
                        max_scale: scale as u32,
                    };
                } else {
                    stable.input = None;
                    stable.remaining_width = 0.0;
                }
            }
        }
    }
    let max_width = (f64::from(opts.max_column) * unit).floor();
    let room = ((remaining - f64::from(input.vertical_scrollbar_width) - 2.0) * unit
        / (typical + unit))
        .floor()
        .max(0.0)
        + f64::from(MINIMAP_GUTTER_PX);
    let width = max_width.min(room);
    let left = if opts.side == MinimapSide::Left {
        0.0
    } else {
        outer_width - width - f64::from(input.vertical_scrollbar_width)
    };
    // CSS pixels per canvas pixel: the canvas is stretched to the editor's height.
    let pitch_scale = if canvas_height > 0.0 {
        outer_height / canvas_height
    } else {
        0.0
    };
    // `_renderLine`: chars are `scale` wide and `2 * scale` tall, centred in a taller row;
    // blocks are as big but their rows are 3 * scale tall, and the offset leaves from 3.
    let text_rows = scale * if opts.render_characters { 2.0 } else { 3.0 };
    let offset = if device_line_height > text_rows {
        ((device_line_height - text_rows) / 2.0).floor()
    } else {
        0.0
    };
    MinimapGeometry {
        render: if opts.render_characters {
            MinimapRender::Characters
        } else {
            MinimapRender::Blocks
        },
        left: left as f32,
        width: width as f32,
        scale: scale as u32,
        device_line_height: device_line_height as u32,
        row_pitch: (device_line_height * pitch_scale) as f32,
        char_width: unit as f32,
        gutter: (f64::from(MINIMAP_GUTTER_PX) / (ratio * z)) as f32,
        text_offset: (offset * pitch_scale) as f32,
        text_height: (2.0 * scale * pitch_scale) as f32,
        canvas_height: canvas_height as u32,
        height_is_editor_height: height_is_editor,
        sampling,
        stable,
    }
}

/// The visual column of byte `byte` of `text` as the minimap lays its chars out: tabs to the
/// next stop, wide chars two cells, anything else one. A `byte` past the end is the text's
/// width.
pub fn visual_column(text: &str, byte: usize, tab_size: u32) -> u32 {
    text.char_indices()
        .take_while(|&(i, _)| i < byte)
        .fold(0, |col, (_, c)| {
            col + nv_display::char_columns(c, col, tab_size)
        })
}

/// What a minimap decoration is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapDecoKind {
    /// The row band of a selection that spans rows (`minimap.selectionHighlight` at half
    /// alpha).
    SelectionLine,
    /// A selected character range.
    Selection,
    /// A tint (a collapsed header, a find match, an occurrence).
    Mark(crate::plan::MinimapMarkKind),
}

/// A decoration rectangle in element coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapDeco {
    pub kind: MinimapDecoKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
