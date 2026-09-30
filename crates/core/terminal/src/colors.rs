//! The terminal's colours: the xterm theme VS Code builds from `terminal.*` theme colours
//! (`XtermTerminal.getXtermTheme`), the 256-colour palette, and xterm.js's
//! `minimumContrastRatio` adjustment.
use nv_theme::{Rgba, Theme};

/// Opaque 8-bit RGB, the precision xterm.js computes colours in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb8(pub u8, pub u8, pub u8);

impl Rgb8 {
    pub fn from_rgba(c: Rgba) -> Self {
        let ch = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        Self(ch(c.r), ch(c.g), ch(c.b))
    }

    pub fn to_rgba(self) -> Rgba {
        Rgba::rgb(self.0, self.1, self.2)
    }

    /// WCAG relative luminance (`rgb.relativeLuminance2`).
    pub fn luminance(self) -> f64 {
        let ch = |v: u8| {
            let s = v as f64 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        ch(self.0) * 0.2126 + ch(self.1) * 0.7152 + ch(self.2) * 0.0722
    }
}

/// `color.blend`: `fg` at `alpha` over opaque `bg`, rounded per channel.
pub fn blend(bg: Rgb8, fg: Rgb8, alpha: f32) -> Rgb8 {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |b: u8, f: u8| (b as f32 + ((f as f32 - b as f32) * a).round()) as u8;
    Rgb8(mix(bg.0, fg.0), mix(bg.1, fg.1), mix(bg.2, fg.2))
}

/// Composite a possibly translucent theme colour over `bg`.
pub fn opaque_over(bg: Rgb8, c: Rgba) -> Rgb8 {
    blend(bg, Rgb8::from_rgba(c), c.a)
}

fn ratio(l1: f64, l2: f64) -> f64 {
    if l1 < l2 {
        (l2 + 0.05) / (l1 + 0.05)
    } else {
        (l1 + 0.05) / (l2 + 0.05)
    }
}

/// WCAG contrast ratio between two colours (1 to 21).
pub fn contrast_ratio(a: Rgb8, b: Rgb8) -> f64 {
    ratio(a.luminance(), b.luminance())
}

fn reduce_luminance(bg: Rgb8, fg: Rgb8, target: f64) -> Rgb8 {
    let bg_l = bg.luminance();
    let (mut r, mut g, mut b) = (fg.0 as i32, fg.1 as i32, fg.2 as i32);
    let lum = |r: i32, g: i32, b: i32| Rgb8(r as u8, g as u8, b as u8).luminance();
    let mut cr = ratio(lum(r, g, b), bg_l);
    while cr < target && (r > 0 || g > 0 || b > 0) {
        r -= ((r as f64 * 0.1).ceil() as i32).max(0);
        g -= ((g as f64 * 0.1).ceil() as i32).max(0);
        b -= ((b as f64 * 0.1).ceil() as i32).max(0);
        cr = ratio(lum(r, g, b), bg_l);
    }
    Rgb8(r as u8, g as u8, b as u8)
}

fn increase_luminance(bg: Rgb8, fg: Rgb8, target: f64) -> Rgb8 {
    let bg_l = bg.luminance();
    let (mut r, mut g, mut b) = (fg.0 as i32, fg.1 as i32, fg.2 as i32);
    let lum = |r: i32, g: i32, b: i32| Rgb8(r as u8, g as u8, b as u8).luminance();
    let mut cr = ratio(lum(r, g, b), bg_l);
    while cr < target && (r < 255 || g < 255 || b < 255) {
        r = (r + ((255 - r) as f64 * 0.1).ceil() as i32).min(255);
        g = (g + ((255 - g) as f64 * 0.1).ceil() as i32).min(255);
        b = (b + ((255 - b) as f64 * 0.1).ceil() as i32).min(255);
        cr = ratio(lum(r, g, b), bg_l);
    }
    Rgb8(r as u8, g as u8, b as u8)
}

type Adjust = fn(Rgb8, Rgb8, f64) -> Rgb8;

/// xterm.js `color.ensureContrastRatio`: `fg` darkened or lightened in 10% steps until it
/// reaches `target` against `bg`, trying the other direction when the first one cannot.
/// `None` when `fg` already has enough contrast.
pub fn ensure_contrast_ratio(bg: Rgb8, fg: Rgb8, target: f64) -> Option<Rgb8> {
    let bg_l = bg.luminance();
    let fg_l = fg.luminance();
    if ratio(bg_l, fg_l) >= target {
        return None;
    }
    let (first, second): (Adjust, Adjust) = if fg_l < bg_l {
        (reduce_luminance, increase_luminance)
    } else {
        (increase_luminance, reduce_luminance)
    };
    let a = first(bg, fg, target);
    let a_ratio = ratio(bg_l, a.luminance());
    if a_ratio >= target {
        return Some(a);
    }
    let b = second(bg, fg, target);
    let b_ratio = ratio(bg_l, b.luminance());
    Some(if a_ratio > b_ratio { a } else { b })
}

/// Box drawing, block elements and powerline glyphs keep their colour
/// (`excludeFromContrastRatioDemands`).
pub fn excluded_from_contrast(c: char) -> bool {
    let c = c as u32;
    (0xE0A4..=0xE0D6).contains(&c) || (0x2500..=0x259F).contains(&c)
}

/// Where the terminal is shown; decides the background when the theme has no
/// `terminal.background`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalLocation {
    Panel,
    Sidebar,
    Editor,
}

/// The xterm theme.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalPalette {
    pub foreground: Rgb8,
    pub background: Rgb8,
    pub cursor: Rgb8,
    /// The character under a block cursor.
    pub cursor_accent: Rgb8,
    /// Selection over the default background, composited (`selectionBackgroundOpaque`).
    pub selection: Rgb8,
    pub selection_inactive: Rgb8,
    pub selection_foreground: Option<Rgb8>,
    pub ansi: [Rgb8; 16],
}

/// `terminal.ansi*` in xterm order.
pub const ANSI_COLOR_KEYS: [&str; 16] = [
    "terminal.ansiBlack",
    "terminal.ansiRed",
    "terminal.ansiGreen",
    "terminal.ansiYellow",
    "terminal.ansiBlue",
    "terminal.ansiMagenta",
    "terminal.ansiCyan",
    "terminal.ansiWhite",
    "terminal.ansiBrightBlack",
    "terminal.ansiBrightRed",
    "terminal.ansiBrightGreen",
    "terminal.ansiBrightYellow",
    "terminal.ansiBrightBlue",
    "terminal.ansiBrightMagenta",
    "terminal.ansiBrightCyan",
    "terminal.ansiBrightWhite",
];

/// xterm.js's default ANSI colours, for themes without `terminal.ansi*`.
const XTERM_ANSI: [Rgb8; 16] = [
    Rgb8(0x2e, 0x34, 0x36),
    Rgb8(0xcc, 0x00, 0x00),
    Rgb8(0x4e, 0x9a, 0x06),
    Rgb8(0xc4, 0xa0, 0x00),
    Rgb8(0x34, 0x65, 0xa4),
    Rgb8(0x75, 0x50, 0x7b),
    Rgb8(0x06, 0x98, 0x9a),
    Rgb8(0xd3, 0xd7, 0xcf),
    Rgb8(0x55, 0x57, 0x53),
    Rgb8(0xef, 0x29, 0x29),
    Rgb8(0x8a, 0xe2, 0x34),
    Rgb8(0xfc, 0xe9, 0x4f),
    Rgb8(0x72, 0x9f, 0xcf),
    Rgb8(0xad, 0x7f, 0xa8),
    Rgb8(0x34, 0xe2, 0xe2),
    Rgb8(0xee, 0xee, 0xec),
];

impl Default for TerminalPalette {
    /// xterm.js's default theme.
    fn default() -> Self {
        let white = Rgb8(0xff, 0xff, 0xff);
        let black = Rgb8(0, 0, 0);
        let selection = blend(black, white, 0.3);
        Self {
            foreground: white,
            background: black,
            cursor: white,
            cursor_accent: black,
            selection,
            selection_inactive: blend(black, white, 0.15),
            selection_foreground: None,
            ansi: XTERM_ANSI,
        }
    }
}

impl TerminalPalette {
    pub fn from_theme(theme: &Theme, location: TerminalLocation) -> Self {
        let background_rgba = theme.color("terminal.background").or_else(|| {
            theme.color(match location {
                TerminalLocation::Panel => "panel.background",
                TerminalLocation::Sidebar => "sideBar.background",
                TerminalLocation::Editor => "editor.background",
            })
        });
        // xterm.js's own defaults: black background, white text.
        let background = background_rgba.map_or(Rgb8(0, 0, 0), |c| opaque_over(Rgb8(0, 0, 0), c));
        let over_bg = |key: &str| theme.color(key).map(|c| opaque_over(background, c));
        let foreground = over_bg("terminal.foreground").unwrap_or(Rgb8(0xff, 0xff, 0xff));
        let cursor = over_bg("terminalCursor.foreground").unwrap_or(foreground);
        let cursor_accent = over_bg("terminalCursor.background").unwrap_or(background);
        // xterm.js: selection defaults to white at 30%, inactive to the active one at 50%.
        let selection_rgba = theme.color("terminal.selectionBackground").unwrap_or(Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.3,
        });
        let selection = opaque_over(background, selection_rgba);
        let inactive_rgba = theme
            .color("terminal.inactiveSelectionBackground")
            .unwrap_or(Rgba {
                a: selection_rgba.a * 0.5,
                ..selection_rgba
            });
        let selection_inactive = opaque_over(background, inactive_rgba);
        let selection_foreground = over_bg("terminal.selectionForeground");
        let mut ansi = XTERM_ANSI;
        for (slot, key) in ansi.iter_mut().zip(ANSI_COLOR_KEYS) {
            if let Some(c) = over_bg(key) {
                *slot = c;
            }
        }
        Self {
            foreground,
            background,
            cursor,
            cursor_accent,
            selection,
            selection_inactive,
            selection_foreground,
            ansi,
        }
    }

    /// Colour `i` of the 256-colour palette: the 16 ANSI colours, the 6×6×6 cube, then the
    /// 24-step grey ramp.
    pub fn indexed(&self, i: u8) -> Rgb8 {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                const V: [u8; 6] = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];
                let n = i - 16;
                Rgb8(
                    V[(n / 36) as usize],
                    V[(n / 6 % 6) as usize],
                    V[(n % 6) as usize],
                )
            }
            _ => {
                let v = 8 + (i - 232) * 10;
                Rgb8(v, v, v)
            }
        }
    }
}
