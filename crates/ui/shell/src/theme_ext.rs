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

/// The colour to draw for `key` ([`nv_theme::Theme::drawn_color`]).
pub fn color(theme: &nv_theme::Theme, key: &str) -> Hsla {
    hsla_of(theme.drawn_color(key))
}
