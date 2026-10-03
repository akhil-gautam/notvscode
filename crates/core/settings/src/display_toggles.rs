//! The View menu's setting toggles (`editor.action.renderWhitespace.*`,
//! `editor.action.toggleRenderWhitespace`, `editor.action.toggleRenderControlCharacter`): which
//! setting each writes, from the settings now in effect.
use crate::{RenderWhitespace, Settings};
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

/// The setting command `id` writes and the value, from `settings`. `None` for any other id.
pub fn change(id: &str, settings: &Settings) -> Option<(&'static str, Value)> {
    if let Some(value) = id.strip_prefix("editor.action.renderWhitespace.") {
        let known = ["none", "boundary", "selection", "trailing", "all"];
        return known
            .contains(&value)
            .then(|| (RENDER_WHITESPACE, json!(value)));
    }
    match id {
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
