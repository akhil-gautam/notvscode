//! [`Frame`]: the visible screen resolved to colours and glyph attributes, the way xterm.js's
//! WebGL renderer colours cells (`CellColorResolver`, `TextureAtlas._getForegroundColor`).
use crate::{
    Terminal,
    colors::{Rgb8, TerminalPalette, blend, ensure_contrast_ratio, excluded_from_contrast},
};
use alacritty_terminal::{
    grid::Dimensions,
    index::Point,
    term::{
        TermMode,
        cell::{Cell, Flags},
        color::Colors,
    },
    vte::ansi::{Color, CursorShape, NamedColor},
};
use nv_settings::{InactiveCursorStyle, TerminalSettings};

/// How the frame is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameOptions {
    pub focused: bool,
    /// `terminal.integrated.minimumContrastRatio` (1 turns it off).
    pub minimum_contrast_ratio: f32,
    /// `terminal.integrated.drawBoldTextInBrightColors`.
    pub bold_is_bright: bool,
    /// `terminal.integrated.cursorStyleInactive`.
    pub cursor_inactive: InactiveCursorStyle,
}

impl Default for FrameOptions {
    fn default() -> Self {
        Self {
            focused: true,
            minimum_contrast_ratio: 4.5,
            bold_is_bright: true,
            cursor_inactive: InactiveCursorStyle::Outline,
        }
    }
}

impl FrameOptions {
    pub fn from_settings(t: &TerminalSettings, focused: bool) -> Self {
        Self {
            focused,
            minimum_contrast_ratio: t.minimum_contrast_ratio,
            bold_is_bright: t.draw_bold_text_in_bright_colors,
            cursor_inactive: t.cursor_style_inactive,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// One grid cell, ready to paint.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameCell {
    pub ch: char,
    /// Combining characters drawn with `ch`.
    pub zerowidth: Vec<char>,
    pub fg: Rgb8,
    /// 0.5 for dim (faint) text.
    pub fg_alpha: f32,
    /// `None`: the terminal background shows through.
    pub bg: Option<Rgb8>,
    pub bold: bool,
    pub italic: bool,
    pub underline: Underline,
    pub underline_color: Rgb8,
    pub strikeout: bool,
    /// The first half of a double-width character (it spans two cells).
    pub wide: bool,
    /// The second half of a double-width character, or padding before one that wrapped:
    /// nothing is drawn.
    pub spacer: bool,
    /// Concealed (SGR 8): only the background is drawn.
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameCursorShape {
    Block,
    /// `outline`: a 1px box.
    Outline,
    /// `line`: a bar `cursorWidth` wide at the cell's left.
    Line,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameCursor {
    /// Viewport row and column.
    pub row: usize,
    pub col: usize,
    pub shape: FrameCursorShape,
    /// Over a double-width character: the block covers both cells.
    pub wide: bool,
    pub color: Rgb8,
    /// The character under a block cursor is drawn in this colour.
    pub text_color: Rgb8,
    pub blinking: bool,
}

/// The visible screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub cols: usize,
    pub rows: usize,
    /// `rows × cols`, row-major.
    pub cells: Vec<FrameCell>,
    pub cursor: Option<FrameCursor>,
    pub background: Rgb8,
    /// Lines the view is scrolled up from the bottom.
    pub display_offset: usize,
    /// Lines above the screen.
    pub history_size: usize,
    pub mode: TermMode,
}

impl Frame {
    pub fn cell(&self, row: usize, col: usize) -> Option<&FrameCell> {
        if col >= self.cols {
            return None;
        }
        self.cells.get(row * self.cols + col)
    }

    /// One viewport row's text (spacers skipped, trailing blanks kept).
    pub fn row_text(&self, row: usize) -> String {
        (0..self.cols)
            .filter_map(|c| self.cell(row, c))
            .filter(|c| !c.spacer)
            .map(|c| c.ch)
            .collect()
    }
}

/// What a colour index resolves to: the program's OSC 4/10/11/12 override, else the theme.
pub(crate) fn resolve_index(palette: &TerminalPalette, overrides: &Colors, index: usize) -> Rgb8 {
    if let Some(rgb) = overrides[index] {
        return Rgb8(rgb.r, rgb.g, rgb.b);
    }
    match index {
        0..=255 => palette.indexed(index as u8),
        i if i == NamedColor::Background as usize => palette.background,
        i if i == NamedColor::Cursor as usize => palette.cursor,
        i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
            palette.ansi[i - NamedColor::DimBlack as usize]
        }
        _ => palette.foreground,
    }
}

/// A cell colour: `Some(index)` for palette colours, the RGB for true colour; `None` is the
/// default (foreground or background).
enum Resolved {
    Default,
    Palette(usize),
    True(Rgb8),
}

fn classify(c: Color) -> Resolved {
    match c {
        Color::Spec(rgb) => Resolved::True(Rgb8(rgb.r, rgb.g, rgb.b)),
        Color::Indexed(i) => Resolved::Palette(i as usize),
        Color::Named(n) => match n as usize {
            i @ 0..=15 => Resolved::Palette(i),
            i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
                Resolved::Palette(i - NamedColor::DimBlack as usize)
            }
            _ if n == NamedColor::Cursor => Resolved::Palette(NamedColor::Cursor as usize),
            _ => Resolved::Default,
        },
    }
}

struct Resolver<'a> {
    palette: &'a TerminalPalette,
    overrides: &'a Colors,
    options: FrameOptions,
}

impl Resolver<'_> {
    fn default_fg(&self) -> Rgb8 {
        resolve_index(
            self.palette,
            self.overrides,
            NamedColor::Foreground as usize,
        )
    }

    fn default_bg(&self) -> Rgb8 {
        resolve_index(
            self.palette,
            self.overrides,
            NamedColor::Background as usize,
        )
    }

    fn cell(&self, cell: &Cell, selected: bool) -> FrameCell {
        let flags = cell.flags;
        let bold = flags.contains(Flags::BOLD);
        let dim = flags.contains(Flags::DIM);
        let inverse = flags.contains(Flags::INVERSE);
        let fg_color = |c: Color| match classify(c) {
            Resolved::Default => (self.default_fg(), true),
            Resolved::Palette(mut i) => {
                if self.options.bold_is_bright && bold && i < 8 {
                    i += 8;
                }
                (resolve_index(self.palette, self.overrides, i), false)
            }
            Resolved::True(rgb) => (rgb, false),
        };
        let bg_color = |c: Color| match classify(c) {
            Resolved::Default => None,
            Resolved::Palette(i) => Some(resolve_index(self.palette, self.overrides, i)),
            Resolved::True(rgb) => Some(rgb),
        };
        let (mut fg, fg_default) = fg_color(cell.fg);
        let mut bg = bg_color(cell.bg);
        if inverse {
            let old_fg = if fg_default { self.default_fg() } else { fg };
            fg = bg.unwrap_or_else(|| self.default_bg());
            bg = Some(old_fg);
        }
        if selected {
            let selection = if self.options.focused {
                self.palette.selection
            } else {
                self.palette.selection_inactive
            };
            // Over a coloured background the selection is blended at 50%.
            bg = Some(match bg {
                Some(cell_bg) => blend(cell_bg, selection, 128.0 / 255.0),
                None => selection,
            });
            if let Some(sel_fg) = self.palette.selection_foreground {
                fg = sel_fg;
            }
        }
        let mut fg_alpha = 1.0;
        let ratio = self.options.minimum_contrast_ratio as f64 / if dim { 2.0 } else { 1.0 };
        let adjusted =
            if self.options.minimum_contrast_ratio > 1.0 && !excluded_from_contrast(cell.c) {
                ensure_contrast_ratio(bg.unwrap_or_else(|| self.default_bg()), fg, ratio)
            } else {
                None
            };
        match adjusted {
            Some(c) => fg = c,
            None if dim => fg_alpha = 0.5,
            None => {}
        }
        let underline = if flags.contains(Flags::DOUBLE_UNDERLINE) {
            Underline::Double
        } else if flags.contains(Flags::UNDERCURL) {
            Underline::Curly
        } else if flags.contains(Flags::DOTTED_UNDERLINE) {
            Underline::Dotted
        } else if flags.contains(Flags::DASHED_UNDERLINE) {
            Underline::Dashed
        } else if flags.contains(Flags::UNDERLINE) {
            Underline::Single
        } else {
            Underline::None
        };
        let underline_color = cell.underline_color().map_or(fg, |c| fg_color(c).0);
        FrameCell {
            ch: cell.c,
            zerowidth: cell.zerowidth().map(<[char]>::to_vec).unwrap_or_default(),
            fg,
            fg_alpha,
            bg,
            bold,
            italic: flags.contains(Flags::ITALIC),
            underline,
            underline_color,
            strikeout: flags.contains(Flags::STRIKEOUT),
            wide: flags.contains(Flags::WIDE_CHAR),
            spacer: flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER),
            hidden: flags.contains(Flags::HIDDEN),
        }
    }
}

impl Terminal {
    /// The visible screen, coloured with the terminal's palette.
    pub fn frame(&self, options: FrameOptions) -> Frame {
        let palette = self.palette();
        self.with_term(|term| {
            let content = term.renderable_content();
            let cols = term.columns();
            let rows = term.screen_lines();
            let resolver = Resolver {
                palette,
                overrides: content.colors,
                options,
            };
            let blank = FrameCell {
                ch: ' ',
                zerowidth: Vec::new(),
                fg: resolver.default_fg(),
                fg_alpha: 1.0,
                bg: None,
                bold: false,
                italic: false,
                underline: Underline::None,
                underline_color: resolver.default_fg(),
                strikeout: false,
                wide: false,
                spacer: false,
                hidden: false,
            };
            let mut cells = vec![blank; cols * rows];
            let offset = content.display_offset as i32;
            let selection = content.selection;
            for indexed in content.display_iter {
                let row = indexed.point.line.0 + offset;
                let col = indexed.point.column.0;
                if row < 0 || row as usize >= rows || col >= cols {
                    continue;
                }
                let selected = selection.is_some_and(|s| s.contains(indexed.point));
                cells[row as usize * cols + col] = resolver.cell(indexed.cell, selected);
            }
            let cursor = cursor(
                &resolver,
                content.cursor.point,
                content.cursor.shape,
                term.cursor_style().blinking,
                offset,
                rows,
                cols,
                &cells,
            );
            Frame {
                cols,
                rows,
                cells,
                cursor,
                background: resolver.default_bg(),
                display_offset: content.display_offset,
                history_size: term.grid().history_size(),
                mode: content.mode,
            }
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn cursor(
    resolver: &Resolver<'_>,
    point: Point,
    shape: CursorShape,
    blinking: bool,
    offset: i32,
    rows: usize,
    cols: usize,
    cells: &[FrameCell],
) -> Option<FrameCursor> {
    let row = point.line.0 + offset;
    let col = point.column.0;
    if row < 0 || row as usize >= rows || col >= cols {
        return None;
    }
    let row = row as usize;
    let focused_shape = match shape {
        CursorShape::Hidden => return None,
        CursorShape::Block => FrameCursorShape::Block,
        CursorShape::HollowBlock => FrameCursorShape::Outline,
        CursorShape::Beam => FrameCursorShape::Line,
        CursorShape::Underline => FrameCursorShape::Underline,
    };
    let shape = if resolver.options.focused {
        focused_shape
    } else {
        match resolver.options.cursor_inactive {
            InactiveCursorStyle::None => return None,
            InactiveCursorStyle::Outline => FrameCursorShape::Outline,
            InactiveCursorStyle::Block => FrameCursorShape::Block,
            InactiveCursorStyle::Line => FrameCursorShape::Line,
            InactiveCursorStyle::Underline => FrameCursorShape::Underline,
        }
    };
    let color = resolve_index(
        resolver.palette,
        resolver.overrides,
        NamedColor::Cursor as usize,
    );
    Some(FrameCursor {
        row,
        col,
        shape,
        wide: cells.get(row * cols + col).is_some_and(|c| c.wide),
        color,
        text_color: resolver.palette.cursor_accent,
        blinking: blinking && resolver.options.focused,
    })
}
