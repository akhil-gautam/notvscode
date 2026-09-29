use gpui::{Hsla, Rgba};

pub fn to_rgba(c: nv_theme::Rgba) -> Rgba {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

pub fn hsla_of(c: nv_theme::Rgba) -> Hsla {
    to_rgba(c).into()
}

/// Convenience: theme color by key with an opaque magenta fallback so a missing key is visible, not invisible.
pub fn color(theme: &nv_theme::Theme, key: &str) -> Hsla {
    hsla_of(theme.color_or(key, nv_theme::Rgba::rgb(0xff, 0x00, 0xff)))
}
