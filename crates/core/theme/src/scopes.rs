/// Syntax capture name (the `nv_syntax` vocabulary) → the TextMate scopes VS Code's grammars
/// give the same tokens, most specific first (the leaf scope, then a parent scope the grammar
/// also puts on the token), so VS Code themes colour tree-sitter highlights the way they
/// colour TextMate tokens. Selector matching is by dot-prefix, so one specific scope per
/// level is enough (`constant.language.boolean` still matches a `constant.language` rule).
const TABLE: &[(&str, &[&str]); CAPTURE_COUNT] = &[
    ("attribute", &["entity.other.attribute-name"]),
    ("boolean", &["constant.language.boolean"]),
    ("comment", &["comment"]),
    ("comment.documentation", &["comment.block.documentation"]),
    ("constant", &["variable.other.constant"]),
    ("constant.builtin", &["constant.language"]),
    ("constructor", &["entity.name.type.class"]),
    ("embedded", &["meta.embedded"]),
    ("escape", &["constant.character.escape"]),
    ("function", &["entity.name.function"]),
    ("function.builtin", &["support.function"]),
    ("function.macro", &["entity.name.function.macro"]),
    ("function.method", &["entity.name.function.member"]),
    ("keyword", &["keyword"]),
    ("keyword.control", &["keyword.control"]),
    // Rust `const`/`static`/`pub`/`mut`: `storage.modifier[.visibility|.mut].rust`.
    ("keyword.storage.modifier", &["storage.modifier"]),
    // Rust `let`/`mod`/`extern`: `keyword.other.rust storage.type.rust`.
    ("keyword.storage.type", &["storage.type", "keyword.other"]),
    ("label", &["entity.name.label"]),
    ("number", &["constant.numeric"]),
    ("operator", &["keyword.operator"]),
    ("property", &["variable.other.property"]),
    ("punctuation", &["punctuation"]),
    ("punctuation.bracket", &["punctuation.bracket"]),
    ("punctuation.delimiter", &["punctuation.separator"]),
    ("punctuation.special", &["punctuation.definition"]),
    ("string", &["string"]),
    ("string.escape", &["constant.character.escape"]),
    ("string.special", &["string.regexp"]),
    ("string.special.key", &["support.type.property-name.json"]),
    ("tag", &["entity.name.tag"]),
    ("text.literal", &["markup.inline.raw"]),
    ("text.reference", &["markup.underline.link"]),
    ("text.title", &["markup.heading"]),
    ("text.uri", &["markup.underline.link"]),
    ("type", &["entity.name.type"]),
    ("type.builtin", &["support.type.primitive"]),
    // Ordinary identifiers: `variable.other.readwrite.*` (Dark 2026 colours `variable`
    // orange and `variable.other` grey).
    ("variable", &["variable.other.readwrite", "variable"]),
    ("variable.builtin", &["variable.language"]),
    ("variable.parameter", &["variable.parameter"]),
    // HTML/XML `<` `>` `</` `/>`: `punctuation.definition.tag`.
    ("punctuation.tag", &["punctuation.definition.tag"]),
    // CSS selectors: `entity.name.tag.css`, `entity.other.attribute-name.class.css`.
    ("selector.tag", &["entity.name.tag.css"]),
    ("selector.class", &["entity.other.attribute-name.class.css"]),
    // CSS values (`red`, `block`) and units (`px`).
    ("constant.value", &["support.constant.property-value"]),
    ("number.unit", &["keyword.other.unit"]),
    // CSS property names: `support.type.property-name.css` (#9CDCFE in Dark 2026, where
    // `property` is #C9D1D9; #E50000 in Light 2026).
    ("property.name", &["support.type.property-name.css"]),
    // HTML and XML character references (`&amp;`): `constant.character.entity`.
    ("constant.character", &["constant.character.entity"]),
    // CSS `from` / `to` in @keyframes: `entity.other.keyframe-offset.css`.
    ("selector.keyframe", &["entity.other.keyframe-offset.css"]),
    // Shell options (`-n`, `--all`): `constant.other.option`.
    ("constant.option", &["constant.other.option"]),
    // Shell commands that are not builtins: `entity.name.command.shell` inside
    // `entity.name.function.call.shell` (orange in Dark 2026, a function in Dark Modern).
    (
        "function.command",
        &["entity.name.command", "entity.name.function.call"],
    ),
    // Java package and import paths: `storage.modifier.import.java` (#D4D4D4 in both dark
    // themes).
    ("module.import", &["storage.modifier.import.java"]),
    // An assigned local (Ruby `variable.ruby`): the plain `variable` rule (#FFA657 in Dark
    // 2026), not `variable.other` (#C9D1D9).
    ("variable.local", &["variable"]),
    // A C/C++ macro name (`#define N`, `#define F(x)`): `entity.name.function.preprocessor`.
    (
        "function.preprocessor",
        &["entity.name.function.preprocessor"],
    ),
    // Regex escape `\}` inside `string.regexp` (Dark 2026's #7ee787 rule needs the parent).
    (
        "string.regexp.escape",
        &["constant.character.escape", "string.regexp"],
    ),
];

/// Number of capture names in the table (the `nv_syntax` vocabulary size).
pub const CAPTURE_COUNT: usize = 53;

/// TextMate scopes for a capture name; empty for an unknown name.
pub fn scopes_for_capture(capture: &str) -> &'static [&'static str] {
    TABLE
        .iter()
        .find(|(name, _)| *name == capture)
        .map(|(_, scopes)| *scopes)
        .unwrap_or(&[])
}

/// Every capture name the table knows, in table order.
pub fn known_captures() -> impl Iterator<Item = &'static str> {
    TABLE.iter().map(|(name, _)| *name)
}
