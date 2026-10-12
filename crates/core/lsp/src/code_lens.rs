//! CodeLens (LSP `textDocument/codeLens`): a reply turned into lenses grouped by line, and
//! the text a line of lenses shows (VS Code's `CodeLensContribution` widget). Everything
//! here is computed once per reply or resolve, never per frame.
use lsp_types::{self as lsp, CodeLens, Command};
use serde_json::Value;
use std::collections::BTreeMap;

/// The separator between the titles of one line (`"\xA0|\xA0"`).
pub const SEPARATOR: &str = "\u{a0}|\u{a0}";
/// What a line says when every lens of it was resolved and none has a command.
pub const NO_COMMANDS: &str = "no commands";
/// Lenses kept per document (`Mut`'s cache holds 20 documents).
pub const CACHE_DOCUMENTS: usize = 20;

#[derive(Clone, Debug)]
pub struct Lens {
    pub line: u32,
    pub range: lsp::Range,
    pub command: Option<Command>,
    pub data: Option<Value>,
    pub raw: CodeLens,
}

impl Lens {
    fn new(raw: CodeLens) -> Lens {
        Lens {
            line: raw.range.start.line,
            range: raw.range,
            command: raw.command.clone(),
            data: raw.data.clone(),
            raw,
        }
    }
}

/// The lenses of a reply, by line, then column, then the order the server gave them
/// (`Iqi`); a lens on a line the document does not have is dropped.
pub fn lenses_from_response(v: Vec<CodeLens>, line_count: u32) -> Vec<Lens> {
    let mut out: Vec<Lens> = v
        .into_iter()
        .filter(|l| l.range.start.line < line_count)
        .map(Lens::new)
        .collect();
    out.sort_by_key(|l| (l.line, l.range.start.character));
    out
}

/// A reply of any shape: the items that are code lenses, none for anything else.
pub fn parse_reply(v: Value) -> Vec<CodeLens> {
    match v {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|i| serde_json::from_value(i).ok())
            .collect(),
        _ => Vec::new(),
    }
}

/// One zone per line: the lenses (as indices) on each line that has any.
pub fn group_by_line(lenses: &[Lens]) -> BTreeMap<u32, Vec<usize>> {
    let mut out: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, l) in lenses.iter().enumerate() {
        out.entry(l.line).or_default().push(i);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LensPart {
    /// A command with an id: a button. `lens` indexes the entries given to [`line_text`].
    Link {
        title: String,
        lens: usize,
    },
    /// A command without an id: plain text.
    Text {
        title: String,
    },
    Separator,
}

/// What a line of lenses shows (`jUi.withCommands`): each title trimmed, a link when its
/// command has an id; a separator follows every entry that has a command and is not the
/// last (so one can trail when the entries after it have none). `resolved` is true after a
/// resolve: only then does a line without any command say "no commands"; before it the
/// line is empty.
pub fn line_text(cmds: &[Option<&Command>], resolved: bool) -> Vec<LensPart> {
    let mut out = Vec::new();
    let mut any = false;
    for (i, c) in cmds.iter().enumerate() {
        let Some(c) = c else { continue };
        any = true;
        let title = c.title.trim().to_string();
        out.push(if c.command.is_empty() {
            LensPart::Text { title }
        } else {
            LensPart::Link { title, lens: i }
        });
        if i + 1 < cmds.len() {
            out.push(LensPart::Separator);
        }
    }
    if !any && resolved && !cmds.is_empty() {
        out.push(LensPart::Text {
            title: NO_COMMANDS.to_string(),
        });
    }
    out
}

/// The lens font size (`editor.codeLensFontSize`, option 25): a setting under 5 (0 is
/// "not set") is 90% of the editor's, cut to a whole number.
pub fn font_size(configured: u32, editor_font_size: f32) -> f32 {
    if configured < 5 {
        (editor_font_size * 0.9).trunc()
    } else {
        configured as f32
    }
}

/// The height of a lens zone in pixels (`_getLayoutInfo`):
/// `fontSize * max(1.3, lineHeight / editorFontSize) | 0`.
pub fn zone_height(font_size: f32, line_height: f32, editor_font_size: f32) -> f32 {
    (font_size * (line_height / editor_font_size).max(1.3)).trunc()
}

/// A piece of a title: text, or a codicon (`$(name)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TitlePiece {
    Text(String),
    Icon { name: String, spin: bool },
}

/// A title split into text and `$(icon)` references (`renderLabelWithIcons`); `\$(` is
/// the text `$(`.
pub fn title_pieces(title: &str) -> Vec<TitlePiece> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut rest = title;
    while let Some(c) = rest.chars().next() {
        if c == '\\' && rest[1..].starts_with("$(") {
            text.push_str("$(");
            rest = &rest[3..];
        } else if rest.starts_with("$(")
            && let Some(end) = rest.find(')')
            && let name = &rest[2..end]
            && let (base, spin) = name
                .strip_suffix("~spin")
                .map_or((name, false), |b| (b, true))
            && !base.is_empty()
            && base.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            if !text.is_empty() {
                out.push(TitlePiece::Text(std::mem::take(&mut text)));
            }
            out.push(TitlePiece::Icon {
                name: base.to_string(),
                spin,
            });
            rest = &rest[end + 1..];
        } else {
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !text.is_empty() {
        out.push(TitlePiece::Text(text));
    }
    out
}
