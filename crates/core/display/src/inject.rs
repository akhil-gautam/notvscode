//! Inline injections: text that is painted in a row but is not in the buffer (inlay hints, the
//! fold placeholder). VS Code's `viewLineRenderer` takes them as decorations with `before` or
//! `after` content.
use std::ops::Range;

/// Drawn before the char at `offset`, or after the char before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InjectSide {
    Before,
    After,
}

/// LSP `InlayHintKind` 1, 2 and anything else (bundle `_fillInColors`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InlayKind {
    Type,
    Parameter,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InjectStyle {
    FoldPlaceholder,
    /// One part of a hint. With `padding` the first part is padded and rounded on its left
    /// and the last on its right (a part that is both, on both); one in the middle only has
    /// the vertical padding.
    Inlay {
        kind: InlayKind,
        padding: bool,
        first: bool,
        last: bool,
    },
    /// Editor foreground at the editor font size.
    Plain,
    /// The git blame annotation after a line: `git.blame.editorDecorationForeground` at the
    /// editor font size.
    Annotation,
    /// Looks as the view's paint of this number says.
    Painted(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Injection {
    /// Buffer byte offset; clamped to a char boundary and the text.
    pub offset: usize,
    /// Shared: the editor's store and the fold placeholders hold one allocation each.
    pub text: std::sync::Arc<str>,
    pub side: InjectSide,
    pub style: InjectStyle,
    /// The owner's token; it comes back on the span (VS Code `attachedData`).
    pub id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InjectedSpan {
    /// In `DisplayLine::text`.
    pub text_range: Range<usize>,
    /// Byte column in the buffer line where it is attached.
    pub buffer_col: usize,
    pub side: InjectSide,
    pub style: InjectStyle,
    pub id: u64,
}
