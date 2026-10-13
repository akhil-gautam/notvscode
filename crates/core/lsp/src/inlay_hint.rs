//! Inlay hints (LSP `textDocument/inlayHint`): the ranges to ask for, a reply turned into
//! hints anchored at byte offsets, and the rules that decide what shows of them (VS Code's
//! `InlayHintsController`): the per-line length budget, the decoration cap and the render
//! mode. Everything here is computed once per reply or setting change, never per frame.
use crate::position::{to_byte_range, to_offset};
use lsp_types::{self as lsp, InlayHintLabel, InlayHintTooltip};
use nv_text::Rope;
use std::collections::HashMap;
use std::ops::Range;

/// `InlayHintsController._MAX_DECORATORS`: decorations kept (each part and spacer counts).
pub const MAX_DECORATORS: usize = 1500;
/// The lines asked for above and below the visible ones (`_getHintsRanges`).
pub const EXTRA_LINES: u32 = 30;
/// What replaces the cut end of a label.
pub const ELLIPSIS: &str = "\u{2026}";
/// A spacer is `fontSize / 3` wide: U+2004, the three-per-em space.
pub const SPACER: &str = "\u{2004}";
/// The thin space that fills a hint out to the width it replaces (`"\u200A"`).
pub const HAIR: &str = "\u{200a}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    Type,
    Parameter,
}

/// A tooltip: plain text, or markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tooltip {
    pub text: String,
    pub markdown: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub label: String,
    pub location: Option<lsp::Location>,
    pub command: Option<lsp::Command>,
    pub tooltip: Option<Tooltip>,
}

#[derive(Clone, Debug)]
pub struct Hint {
    /// Where the hint is: a byte offset, the hint shows before the character there.
    pub offset: usize,
    /// The line of `offset`.
    pub line: u32,
    /// The hint is at the end of (or inside) a word: it stays with the character before it
    /// when text is typed at its position, else with the one after (`$ht`'s `after`/`before`
    /// anchor direction).
    pub after: bool,
    pub parts: Vec<Part>,
    pub kind: Option<HintKind>,
    pub padding_left: bool,
    pub padding_right: bool,
    pub text_edits: Vec<(Range<usize>, String)>,
    pub tooltip: Option<Tooltip>,
    /// As the server sent it, for `inlayHint/resolve`.
    pub raw: lsp::InlayHint,
}

impl Hint {
    /// A double click applies these edits; a hint with none has nothing to do on one.
    pub fn is_editable(&self) -> bool {
        !self.text_edits.is_empty()
    }
}

/// The ranges to request for the `visible` line ranges (first and last line, inclusive): each
/// widened by 30 lines both ways and clamped to the document, sorted, those that share a
/// line merged (`_getHintsRanges`). A range ends at the end of its last line (`line_len`
/// counts UTF-16 units).
pub fn request_ranges(
    visible: &[Range<u32>],
    line_count: u32,
    line_len: impl Fn(u32) -> u32,
) -> Vec<lsp::Range> {
    if line_count == 0 {
        return Vec::new();
    }
    let last = line_count - 1;
    let mut lines: Vec<Range<u32>> = visible
        .iter()
        .map(|r| {
            r.start.saturating_sub(EXTRA_LINES).min(last)
                ..r.end.saturating_add(EXTRA_LINES).min(last)
        })
        .collect();
    lines.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<u32>> = Vec::with_capacity(lines.len());
    for r in lines {
        match merged.last_mut() {
            Some(m) if r.start <= m.end => m.end = m.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
        .into_iter()
        .map(|r| {
            lsp::Range::new(
                lsp::Position::new(r.start, 0),
                lsp::Position::new(r.end, line_len(r.end)),
            )
        })
        .collect()
}

fn contains(range: &lsp::Range, p: lsp::Position) -> bool {
    let key = |p: lsp::Position| (p.line, p.character);
    key(range.start) <= key(p) && key(p) <= key(range.end)
}

fn markup(m: lsp::MarkupContent) -> Tooltip {
    Tooltip {
        text: m.value,
        markdown: m.kind == lsp::MarkupKind::Markdown,
    }
}

fn plain(s: String) -> Tooltip {
    Tooltip {
        text: s,
        markdown: false,
    }
}

fn tooltip_text(t: Option<InlayHintTooltip>) -> Option<Tooltip> {
    match t? {
        InlayHintTooltip::String(s) => Some(plain(s)),
        InlayHintTooltip::MarkupContent(m) => Some(markup(m)),
    }
    .filter(|t| !t.text.is_empty())
}

fn part_tooltip(t: Option<lsp::InlayHintLabelPartTooltip>) -> Option<Tooltip> {
    match t? {
        lsp::InlayHintLabelPartTooltip::String(s) => Some(plain(s)),
        lsp::InlayHintLabelPartTooltip::MarkupContent(m) => Some(markup(m)),
    }
    .filter(|t| !t.text.is_empty())
}

/// The reply as hints, in position order. A hint whose label is empty (or whose parts are
/// all empty) is dropped; so is one outside the requested `range` and one on a line past the
/// document; a column past its line's end is the line's end (`validatePosition`).
pub fn hints_from_response(
    hints: Vec<lsp::InlayHint>,
    text: &Rope,
    range: Option<&lsp::Range>,
) -> Vec<Hint> {
    let mut out: Vec<Hint> = hints
        .into_iter()
        .filter(|h| range.is_none_or(|r| contains(r, h.position)))
        .filter(|h| (h.position.line as usize) < text.len_lines())
        .filter_map(|h| {
            let parts: Vec<Part> = match h.label.clone() {
                InlayHintLabel::String(s) => vec![Part {
                    label: s,
                    location: None,
                    command: None,
                    tooltip: None,
                }],
                InlayHintLabel::LabelParts(parts) => parts
                    .into_iter()
                    .map(|p| Part {
                        label: p.value,
                        location: p.location,
                        command: p.command,
                        tooltip: part_tooltip(p.tooltip),
                    })
                    .collect(),
            }
            .into_iter()
            .filter(|p| !p.label.is_empty())
            .collect();
            if parts.is_empty() {
                return None;
            }
            let offset = to_offset(text, h.position);
            let line = text.byte_to_line(offset);
            let line_start = text.line_range(line).start;
            let after = text.line_text(line)[..offset - line_start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            Some(Hint {
                offset,
                line: line as u32,
                after,
                kind: match h.kind {
                    Some(lsp::InlayHintKind::TYPE) => Some(HintKind::Type),
                    Some(lsp::InlayHintKind::PARAMETER) => Some(HintKind::Parameter),
                    _ => None,
                },
                padding_left: h.padding_left.unwrap_or(false),
                padding_right: h.padding_right.unwrap_or(false),
                text_edits: h
                    .text_edits
                    .iter()
                    .flatten()
                    .map(|e| (to_byte_range(text, &e.range), e.new_text.clone()))
                    .collect(),
                tooltip: tooltip_text(h.tooltip.clone()),
                parts,
                raw: h,
            })
        })
        .collect();
    out.sort_by_key(|h| h.offset);
    out
}

/// Fill in what `inlayHint/resolve` answered: the tooltips, the edits, and each label part's
/// tooltip, location and command (`resolveSupport`). An answer that is not a hint, or whose
/// parts do not line up with the hint's, changes only what lines up.
pub fn apply_resolved(hint: &mut Hint, resolved: lsp::InlayHint, text: &Rope) {
    let Some(resolved) = hints_from_response(vec![resolved], text, None).pop() else {
        return;
    };
    hint.tooltip = resolved.tooltip;
    hint.text_edits = resolved.text_edits;
    if resolved.parts.len() == hint.parts.len() {
        for (part, new) in hint.parts.iter_mut().zip(resolved.parts) {
            part.tooltip = new.tooltip;
            part.location = new.location;
            part.command = new.command;
        }
    }
}

/// A reply of any shape as the hints it holds: an array whose members that are not hints
/// are skipped, and anything else is no hints.
pub fn parse_reply(value: serde_json::Value) -> Vec<lsp::InlayHint> {
    let serde_json::Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

/// What a font size and family come to for the hints (`_getLayoutInfo`).
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutInfo {
    pub font_size: f32,
    /// `None`: the editor's.
    pub font_family: Option<String>,
    pub padding: bool,
}

/// The configured size counts from 5 up to the editor's; otherwise the editor's is used. An
/// empty family means the editor's.
pub fn layout_info(
    configured_size: u32,
    configured_family: &str,
    padding: bool,
    editor_font_size: f32,
) -> LayoutInfo {
    let size = configured_size as f32;
    LayoutInfo {
        font_size: if size < 5.0 || size > editor_font_size {
            editor_font_size
        } else {
            size
        },
        font_family: (!configured_family.is_empty()).then(|| configured_family.to_string()),
        padding,
    }
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// `s` cut to its first `keep` UTF-16 units (a pair is not split).
fn utf16_prefix(s: &str, keep: u32) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        units += c.len_utf16() as u32;
        if units > keep {
            break;
        }
        out.push(c);
    }
    out
}

/// One hint's labels against its line's budget (`_updateHintsDecorators`). `running_total`
/// is the length of what the line already shows. A line whose total went past `max_length`
/// shows no more hints (the result is empty). The part that crosses the limit is cut so it
/// ends with an ellipsis (`slice(0, -over) + "…"`), and ends the hint. 0 means unlimited.
pub fn truncate_parts(parts: &[String], max_length: u32, running_total: &mut u32) -> Vec<String> {
    if max_length > 0 && *running_total > max_length {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let len = utf16_len(part);
        *running_total = running_total.saturating_add(len);
        let over = running_total.saturating_sub(max_length);
        if max_length > 0 && over > 0 {
            out.push(utf16_prefix(part, len.saturating_sub(over)) + ELLIPSIS);
            break;
        }
        out.push(part.clone());
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    /// A label part; `first` and `last` decide which of its ends are rounded and padded.
    Label { first: bool, last: bool },
    /// `paddingLeft` and `paddingRight`: [`SPACER`] wide, no background.
    Spacer,
}

/// One decoration of a hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub hint: usize,
    /// The index in the hint's parts (0 for a spacer).
    pub part: usize,
    pub kind: PieceKind,
    pub text: String,
}

/// The decorations of `hints` (in position order), at most [`MAX_DECORATORS`] plus the
/// ones of the hint that crossed it. The label lengths are summed per line.
pub fn layout(hints: &[Hint], max_length: u32) -> Vec<Piece> {
    layout_keeping(hints, max_length, &HashMap::new())
}

/// [`layout`] where some hints keep the width (UTF-16 units) the hints they replace had
/// (`_cursorInfo.notEarlierThan`: text left of the cursor does not shift while the user types
/// after a hint): a hint whose parts reach its width is cut there and ends with an ellipsis,
/// one that falls short is followed by thin spaces (U+200A) for the difference. `keep` is
/// keyed by the hint's index in `hints`.
pub fn layout_keeping(hints: &[Hint], max_length: u32, keep: &HashMap<usize, u32>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut line = None;
    let mut total = 0;
    for (ix, hint) in hints.iter().enumerate() {
        if line != Some(hint.line) {
            line = Some(hint.line);
            total = 0;
        }
        let labels: Vec<String> = hint.parts.iter().map(|p| p.label.clone()).collect();
        let mut shown = truncate_parts(&labels, max_length, &mut total);
        if shown.is_empty() {
            continue;
        }
        let width = keep.get(&ix).copied();
        let mut k = 0u32;
        let mut filled = 0usize;
        for (n, text) in shown.iter_mut().enumerate() {
            let len = utf16_len(text);
            k += len;
            filled = n + 1;
            if let Some(width) = width
                && k >= width
            {
                // The width is reached: this part is cut so the hint is that wide.
                let le = k - width;
                k -= le;
                *text = utf16_prefix(text, len.saturating_sub(1 + le)) + ELLIPSIS;
                break;
            }
        }
        shown.truncate(filled);
        if hint.padding_left {
            out.push(spacer(ix));
        }
        // A cut part ends the hint, so it is the last whether or not parts follow it.
        let n = shown.len();
        for (part, text) in shown.into_iter().enumerate() {
            out.push(Piece {
                hint: ix,
                part,
                kind: PieceKind::Label {
                    first: part == 0,
                    last: part + 1 == n,
                },
                text,
            });
        }
        if let Some(width) = width
            && k < width
        {
            out.push(Piece {
                hint: ix,
                part: 0,
                kind: PieceKind::Spacer,
                text: HAIR.repeat((width - k) as usize),
            });
        }
        if hint.padding_right {
            out.push(spacer(ix));
        }
        if out.len() > MAX_DECORATORS {
            break;
        }
    }
    out
}

fn spacer(hint: usize) -> Piece {
    Piece {
        hint,
        part: 0,
        kind: PieceKind::Spacer,
        text: SPACER.to_string(),
    }
}

/// `editor.inlayHints.enabled` against the keys held: whether the hints show. `onUnlessPressed`
/// hides them while Ctrl+Alt is held, `offUnlessPressed` shows them only then.
pub fn render_mode(setting: &str, ctrl_alt_held: bool) -> bool {
    match setting {
        "off" => false,
        "onUnlessPressed" => !ctrl_alt_held,
        "offUnlessPressed" => ctrl_alt_held,
        _ => true,
    }
}

/// Whether the keys held are Ctrl+Alt and not Shift or Meta (the bundle's `altKey && ctrlKey
/// && !(shiftKey || metaKey)`).
pub fn ctrl_alt_held(ctrl: bool, alt: bool, shift: bool, meta: bool) -> bool {
    alt && ctrl && !(shift || meta)
}
