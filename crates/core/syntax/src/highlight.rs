/// The fixed capture vocabulary. A `HighlightId` is an index into this table; the theme maps
/// each name to TextMate scopes (`nv_theme::scopes_for_capture`).
pub const HIGHLIGHT_NAMES: &[&str] = &[
    "attribute",
    "boolean",
    "comment",
    "comment.documentation",
    "constant",
    "constant.builtin",
    "constructor",
    "embedded",
    "escape",
    "function",
    "function.builtin",
    "function.macro",
    "function.method",
    "keyword",
    "keyword.control",
    "keyword.storage.modifier",
    "keyword.storage.type",
    "label",
    "number",
    "operator",
    "property",
    "punctuation",
    "punctuation.bracket",
    "punctuation.delimiter",
    "punctuation.special",
    "string",
    "string.escape",
    "string.special",
    "string.special.key",
    "tag",
    "text.literal",
    "text.reference",
    "text.title",
    "text.uri",
    "type",
    "type.builtin",
    "variable",
    "variable.builtin",
    "variable.parameter",
    "punctuation.tag",
    "selector.tag",
    "selector.class",
    "constant.value",
    "number.unit",
    "property.name",
    "constant.character",
    "selector.keyframe",
    "constant.option",
    "function.command",
    "module.import",
    "variable.local",
    "function.preprocessor",
    "string.regexp.escape",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HighlightId(pub u16);

impl HighlightId {
    /// The vocabulary name, or "" for an id outside the table.
    pub fn name(self) -> &'static str {
        HIGHLIGHT_NAMES.get(self.0 as usize).copied().unwrap_or("")
    }
}

/// Maps a query capture name onto the vocabulary by longest dot-prefix:
/// `function.method.call` → `function.method`, `keyword.coroutine` → `keyword`.
/// `none`, names starting with `_`, and names with no known prefix → `None`.
pub fn highlight_id_for_capture(name: &str) -> Option<HighlightId> {
    if name == "none" || name.starts_with('_') {
        return None;
    }
    let mut candidate = name;
    loop {
        if let Some(ix) = HIGHLIGHT_NAMES.iter().position(|n| *n == candidate) {
            return Some(HighlightId(ix as u16));
        }
        candidate = &candidate[..candidate.rfind('.')?];
    }
}
