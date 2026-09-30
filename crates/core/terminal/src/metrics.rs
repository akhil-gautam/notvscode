//! Cell and grid geometry, computed the way VS Code sizes xterm.js
//! (`TerminalInstance._getDimension`, `_getXtermScaledDimensions`) and xterm.js's WebGL
//! renderer rounds cells to device pixels (`WebglRenderer._updateDimensions`).

/// `.xterm { padding-left: var(--vscode-spacing-size200) }`.
pub const PADDING_LEFT: f32 = 20.0;
/// Modern UI panel: `.xterm { padding-block: var(--vscode-spacing-size80) }`.
pub const PADDING_TOP: f32 = 8.0;
pub const PADDING_BOTTOM: f32 = 8.0;
/// `XtermTerminal.scrollbarWidth` with `workbench.experimental.modernUI` (the default).
pub const SCROLLBAR_WIDTH: f32 = 10.0;
/// xterm.js never draws wider than this many CSS pixels.
pub const MAX_CANVAS_WIDTH: f32 = 4096.0;

/// A monospace font's character box in points (CSS px), as xterm.js's `CharSizeService`
/// measures it: the advance of `W` and the line box height (ascent + descent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub char_width: f32,
    pub char_height: f32,
}

/// One cell's size and where its glyph sits, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellGeometry {
    pub scale: f32,
    pub char_width: u32,
    pub char_height: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    /// Glyph box offset inside the cell (line height > 1 centres it; letter spacing splits).
    pub char_top: u32,
    pub char_left: u32,
}

impl CellGeometry {
    /// `font` at `scale` (device pixels per point) with `terminal.integrated.lineHeight` and
    /// `letterSpacing`.
    pub fn new(font: FontMetrics, scale: f32, line_height: f32, letter_spacing: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let line_height = if line_height.is_finite() {
            line_height.max(1.0)
        } else {
            1.0
        };
        let char_width = (font.char_width * scale).floor().max(1.0) as u32;
        let char_height = (font.char_height * scale).ceil().max(1.0) as u32;
        let cell_height = ((char_height as f32) * line_height).floor().max(1.0) as u32;
        let char_top = if line_height == 1.0 {
            0
        } else {
            ((cell_height - char_height) as f32 / 2.0).round() as u32
        };
        // Settings clamp only the low end: keep a huge or non-finite spacing to a usable cell.
        let letter_spacing = if letter_spacing.is_finite() {
            letter_spacing.clamp(-5.0, 1000.0)
        } else {
            0.0
        };
        let spacing = letter_spacing.round();
        let cell_width = (char_width as f32 + spacing).max(1.0) as u32;
        let char_left = (letter_spacing / 2.0).floor().max(0.0) as u32;
        Self {
            scale,
            char_width,
            char_height,
            cell_width,
            cell_height,
            char_top,
            char_left,
        }
    }

    /// Cell width in points.
    pub fn cell_width_pt(&self) -> f32 {
        self.cell_width as f32 / self.scale
    }

    /// Cell height in points.
    pub fn cell_height_pt(&self) -> f32 {
        self.cell_height as f32 / self.scale
    }
}

/// The area the grid gets inside a terminal pane of `width` × `height` points: padding and
/// the scrollbar come off (`_getDimension`).
pub fn content_size(width: f32, height: f32) -> (f32, f32) {
    let w = (width - PADDING_LEFT - SCROLLBAR_WIDTH).min(MAX_CANVAS_WIDTH);
    let h = height - PADDING_TOP - PADDING_BOTTOM;
    (w.max(0.0), h.max(0.0))
}

/// Columns and rows that fit `width` × `height` points of content (at least 1 × 1), VS
/// Code's `_getXtermScaledDimensions`: columns use the unrounded character width plus
/// letter spacing, rows the device-rounded line height.
pub fn grid_size(
    font: FontMetrics,
    scale: f32,
    line_height: f32,
    letter_spacing: f32,
    width: f32,
    height: f32,
) -> (u16, u16) {
    let geometry = CellGeometry::new(font, scale, line_height, letter_spacing);
    let scale = geometry.scale;
    let char_width = font.char_width * scale + letter_spacing;
    let cols = if char_width > 0.0 {
        (width * scale / char_width).floor()
    } else {
        1.0
    };
    let rows = (height * scale / geometry.cell_height as f32).floor();
    let clamp = |v: f32| {
        if v.is_finite() {
            v.clamp(1.0, u16::MAX as f32) as u16
        } else {
            1
        }
    };
    (clamp(cols), clamp(rows))
}
