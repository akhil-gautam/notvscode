use crate::globals::ThemeGlobal;
use gpui::{App, AppContext, Entity, Hsla, Rgba};
use nv_widgets::text_input::{TextInput, TextInputStyle};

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

/// A text box that keeps to `style` when the theme changes.
pub fn themed_input(
    placeholder: impl Into<gpui::SharedString>,
    style: impl Fn(&App) -> TextInputStyle + 'static,
    cx: &mut App,
) -> Entity<TextInput> {
    let now = style(cx);
    cx.new(|cx| {
        cx.observe_global::<ThemeGlobal>(move |input: &mut TextInput, cx| {
            let style = style(cx);
            input.set_style(style, cx);
        })
        .detach();
        TextInput::new(placeholder, now, cx)
    })
}
