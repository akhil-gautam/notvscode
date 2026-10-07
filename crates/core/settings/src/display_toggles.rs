//! The View menu's setting toggles (`editor.action.renderWhitespace.*`,
//! `editor.action.toggleRenderWhitespace`, `editor.action.toggleRenderControlCharacter`): which
//! setting each writes, from the settings now in effect.
use crate::{MinimapSide, MinimapSize, RenderWhitespace, Settings};
use serde_json::{Value, json};

const RENDER_WHITESPACE: &str = "editor.renderWhitespace";
const RENDER_CONTROL: &str = "editor.renderControlCharacters";

/// The five set commands, the whitespace toggle and the control character toggle.
pub const IDS: [&str; 7] = [
    "editor.action.renderWhitespace.none",
    "editor.action.renderWhitespace.boundary",
    "editor.action.renderWhitespace.selection",
    "editor.action.renderWhitespace.trailing",
    "editor.action.renderWhitespace.all",
    "editor.action.toggleRenderWhitespace",
    "editor.action.toggleRenderControlCharacter",
];

/// `editor.action.toggleMinimap` and the eight commands of the scrollbar's context menu (the
/// eight are not VS Code commands).
pub const MINIMAP_IDS: [&str; 9] = [
    "editor.action.toggleMinimap",
    "nv.minimap.toggleRenderCharacters",
    "nv.minimap.size.proportional",
    "nv.minimap.size.fill",
    "nv.minimap.size.fit",
    "nv.minimap.slider.mouseover",
    "nv.minimap.slider.always",
    "nv.minimap.side.right",
    "nv.minimap.side.left",
];

/// The setting command `id` writes and the value, from `settings`. `None` for any other id.
pub fn change(id: &str, settings: &Settings) -> Option<(&'static str, Value)> {
    if let Some(value) = id.strip_prefix("editor.action.renderWhitespace.") {
        let known = ["none", "boundary", "selection", "trailing", "all"];
        return known
            .contains(&value)
            .then(|| (RENDER_WHITESPACE, json!(value)));
    }
    if let Some(value) = id.strip_prefix("nv.minimap.size.") {
        return ["proportional", "fill", "fit"]
            .contains(&value)
            .then(|| ("editor.minimap.size", json!(value)));
    }
    if let Some(value) = id.strip_prefix("nv.minimap.slider.") {
        return ["mouseover", "always"]
            .contains(&value)
            .then(|| ("editor.minimap.showSlider", json!(value)));
    }
    if let Some(value) = id.strip_prefix("nv.minimap.side.") {
        return ["right", "left"]
            .contains(&value)
            .then(|| ("editor.minimap.side", json!(value)));
    }
    match id {
        "editor.action.toggleMinimap" => Some((
            "editor.minimap.enabled",
            json!(!settings.editor.minimap.enabled),
        )),
        "nv.minimap.toggleRenderCharacters" => Some((
            "editor.minimap.renderCharacters",
            json!(!settings.editor.minimap.render_characters),
        )),
        "editor.action.toggleRenderWhitespace" => {
            // `none` goes to `all`; every other value goes to `none`.
            let next = if settings.editor.render_whitespace == RenderWhitespace::None {
                "all"
            } else {
                "none"
            };
            Some((RENDER_WHITESPACE, json!(next)))
        }
        "editor.action.toggleRenderControlCharacter" => Some((
            RENDER_CONTROL,
            json!(!settings.editor.display.render_control_characters),
        )),
        _ => None,
    }
}

/// The `config.*` context keys the minimap's menus and the Toggle Minimap command read:
/// the settings' current values, as VS Code's `config.<setting>` keys hold them.
pub fn config_keys(settings: &Settings) -> Vec<(&'static str, Value)> {
    let m = &settings.editor.minimap;
    let d = &settings.editor.display;
    vec![
        ("config.editor.minimap.enabled", json!(m.enabled)),
        (
            "config.editor.minimap.renderCharacters",
            json!(m.render_characters),
        ),
        (
            "config.editor.minimap.size",
            json!(match d.minimap_size {
                MinimapSize::Proportional => "proportional",
                MinimapSize::Fill => "fill",
                MinimapSize::Fit => "fit",
            }),
        ),
        (
            "config.editor.minimap.showSlider",
            json!(if m.show_slider_always {
                "always"
            } else {
                "mouseover"
            }),
        ),
        (
            "config.editor.minimap.side",
            json!(match d.minimap_side {
                MinimapSide::Left => "left",
                MinimapSide::Right => "right",
            }),
        ),
        (
            "config.editor.stickyScroll.enabled",
            json!(d.sticky_scroll.enabled),
        ),
    ]
}
