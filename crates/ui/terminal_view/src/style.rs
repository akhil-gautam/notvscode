//! The terminal's font and colours, from `terminal.integrated.*` settings and the theme.
use gpui::{FontWeight, Hsla, Pixels, Rgba, SharedString, px};
use nv_settings::TerminalSettings;
use nv_terminal::{
    colors::{Rgb8, TerminalLocation, TerminalPalette},
    frame::FrameOptions,
};
use nv_theme::Theme;

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalStyle {
    pub font_family: SharedString,
    pub font_size: Pixels,
    /// `terminal.integrated.lineHeight` (a multiple of the character height).
    pub line_height: f32,
    pub letter_spacing: f32,
    pub font_weight: FontWeight,
    pub font_weight_bold: FontWeight,
    /// `terminal.integrated.fontLigatures.enabled`.
    pub font_ligatures: bool,
    /// `terminal.integrated.cursorWidth`, for the `line` cursor.
    pub cursor_width: Pixels,
    pub palette: TerminalPalette,
    /// Frame options apart from focus.
    pub frame: FrameOptions,
    /// `scrollbarSlider.background` / `.hoverBackground` / `.activeBackground`.
    pub slider: Hsla,
    pub slider_hover: Hsla,
    pub slider_active: Hsla,
    pub behavior: TerminalBehavior,
    pub find: FindColors,
}

/// The colours of the find matches: `terminal.findMatchBackground` / `Border` (the current
/// match), `terminal.findMatchHighlightBackground` / `Border` (the others) and
/// `terminalOverviewRuler.findMatchForeground` (the ticks beside the scrollbar).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FindColors {
    pub current: Hsla,
    pub current_border: Hsla,
    pub other: Hsla,
    pub other_border: Hsla,
    pub ruler: Hsla,
}

/// Input settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalBehavior {
    /// `terminal.integrated.macOptionIsMeta`.
    pub option_is_meta: bool,
    /// `terminal.integrated.copyOnSelection`.
    pub copy_on_selection: bool,
    /// `terminal.integrated.mouseWheelScrollSensitivity` / `fastScrollSensitivity` (alt).
    pub wheel_sensitivity: f32,
    pub fast_wheel_sensitivity: f32,
    /// `terminal.integrated.ignoreBracketedPasteMode`.
    pub ignore_bracketed_paste: bool,
}

impl TerminalBehavior {
    pub fn from_settings(t: &TerminalSettings) -> Self {
        Self {
            option_is_meta: t.mac_option_is_meta,
            copy_on_selection: t.copy_on_selection,
            wheel_sensitivity: t.mouse_wheel_scroll_sensitivity,
            fast_wheel_sensitivity: t.fast_scroll_sensitivity,
            ignore_bracketed_paste: t.ignore_bracketed_paste_mode,
        }
    }
}

pub fn hsla(c: Rgb8) -> Hsla {
    Rgba {
        r: c.0 as f32 / 255.0,
        g: c.1 as f32 / 255.0,
        b: c.2 as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

fn theme_hsla(c: nv_theme::Rgba) -> Hsla {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

impl TerminalStyle {
    /// `font_family` is `terminal.integrated.fontFamily` already resolved (it falls back to
    /// the editor's font).
    pub fn new(
        theme: &Theme,
        settings: &TerminalSettings,
        font_family: SharedString,
        location: TerminalLocation,
    ) -> Self {
        let clear = nv_theme::Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        };
        let color = |key: &str| theme_hsla(theme.color_or(key, clear));
        Self {
            font_family,
            font_size: px(settings.font_size),
            line_height: settings.line_height,
            letter_spacing: settings.letter_spacing,
            font_weight: FontWeight(settings.font_weight as f32),
            font_weight_bold: FontWeight(settings.font_weight_bold as f32),
            font_ligatures: settings.font_ligatures,
            cursor_width: px(settings.cursor_width),
            palette: TerminalPalette::from_theme(theme, location),
            frame: FrameOptions::from_settings(settings, true),
            slider: color("scrollbarSlider.background"),
            slider_hover: color("scrollbarSlider.hoverBackground"),
            slider_active: color("scrollbarSlider.activeBackground"),
            behavior: TerminalBehavior::from_settings(settings),
            find: FindColors {
                current: color("terminal.findMatchBackground"),
                current_border: color("terminal.findMatchBorder"),
                other: color("terminal.findMatchHighlightBackground"),
                other_border: color("terminal.findMatchHighlightBorder"),
                ruler: color("terminalOverviewRuler.findMatchForeground"),
            },
        }
    }

    pub fn from_theme(theme: &Theme) -> Self {
        Self::new(
            theme,
            &nv_settings::Settings::default().terminal,
            "Menlo".into(),
            TerminalLocation::Panel,
        )
    }

    pub fn background(&self) -> Hsla {
        hsla(self.palette.background)
    }
}
