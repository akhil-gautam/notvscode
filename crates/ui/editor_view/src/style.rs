//! Editor colours and font from the theme. VS Code macOS defaults: Menlo 12px, line height
//! 18px (12 × 1.5), 2px cursor.
use gpui::{Hsla, Pixels, Rgba, SharedString, px};
use nv_syntax::HIGHLIGHT_NAMES;
use nv_theme::Theme;

/// `.mtkcontrol`: the colours of a control character's picture (`!important`).
pub const CONTROL_FOREGROUND: u32 = 0xffffff;
pub const CONTROL_BACKGROUND: u32 = 0x960000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TokenPaint {
    pub color: Option<Hsla>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// How a semantic token paints: each property it leaves unset keeps the syntax
/// highlight's (VS Code merges the semantic style over the TextMate one).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SemanticPaint {
    pub color: Option<Hsla>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
}

/// How a painted range looks ([`nv_editor::Painted`]), or text an extension puts in a line.
/// What is unset stays as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Paint {
    pub text: SemanticPaint,
    /// Of the text, over what it has.
    pub opacity: Option<f32>,
    pub background: Option<Hsla>,
    /// Around each row's piece: the colour, and the widths from the top clockwise.
    pub border: Option<(Hsla, [f32; 4])>,
    pub radius: f32,
    /// The background and border go over whole lines.
    pub whole_line: bool,
}

impl Paint {
    pub(crate) fn draws_a_box(&self) -> bool {
        self.background.is_some() || self.border.is_some()
    }

    pub(crate) fn styles_text(&self) -> bool {
        self.text != SemanticPaint::default() || self.opacity.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditorStyle {
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub cursor_width: Pixels,
    pub background: Hsla,
    pub foreground: Hsla,
    /// `editor.lineHighlightBackground`, in a focused editor.
    pub line_highlight: Option<Hsla>,
    /// `editor.inactiveLineHighlightBackground`: VS Code's `.current-line` rule without
    /// `.focused` (no highlight when the theme leaves it unset).
    pub inactive_line_highlight: Option<Hsla>,
    pub selection: Hsla,
    /// `editor.inactiveSelectionBackground` (`.monaco-editor .selected-text`).
    pub inactive_selection: Hsla,
    /// `editor.rangeHighlightBackground`.
    pub range_highlight: Hsla,
    pub cursor: Hsla,
    pub line_number: Hsla,
    pub active_line_number: Hsla,
    /// `editorLineNumber.dimmedForeground`, else `editorLineNumber.foreground` at alpha 0.4:
    /// the empty last line's number with `renderFinalNewline: dimmed`.
    pub line_number_dimmed: Hsla,
    /// `editorRuler.foreground`.
    pub ruler: Hsla,
    /// The grapheme under a block or wide line cursor: `editorCursor.background`, else the
    /// inverse of the cursor colour (`Color.opposite()`).
    pub cursor_text: Hsla,
    /// `.dnd-target` `border-right` colour and `color` (VS Code 1.143.0 `workbench.desktop.main.css`).
    pub dnd_target_border: Hsla,
    pub dnd_target_foreground: Hsla,
    /// `editor.lineHighlightBorder`, when the current line has a frame: the theme has no
    /// (or a transparent) `editor.lineHighlightBackground`, or sets the border itself.
    pub line_highlight_border: Option<Hsla>,
    /// 2px; 1px in the high-contrast themes.
    pub line_highlight_border_width: f32,
    /// `scrollbarSlider.background`, `.hoverBackground` and `.activeBackground`.
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,
    pub scrollbar_thumb_active: Hsla,
    /// Indexed by `HighlightId.0`.
    pub tokens: Vec<TokenPaint>,
    pub find: FindStyle,
    pub diff: DiffStyle,
    pub diagnostics: DiagnosticStyle,
    /// `None` with `editor.minimap.enabled: false`.
    pub minimap: Option<MinimapStyle>,
    /// `editor.folding` (a diff pane turns it off) and `editor.glyphMargin`.
    pub folding: bool,
    pub glyph_margin: bool,
    /// `editorLink.activeForeground`: the cmd+hover link.
    pub link: Hsla,
    /// The gutter's own background (a peek's `peekViewEditorGutter.background`); the
    /// editor's otherwise.
    pub gutter_background: Option<Hsla>,
    /// [`crate::plan::RectKind::MatchHighlight`]'s fill and 2px border (a peek's
    /// `peekViewEditor.matchHighlight*`).
    pub match_highlight: Hsla,
    pub match_highlight_border: Option<Hsla>,
    /// `editor.wordHighlightBackground`, `…StrongBackground` and `…TextBackground`.
    pub word_highlight: Hsla,
    pub word_highlight_strong: Hsla,
    pub word_highlight_text: Hsla,
    pub message: MessageStyle,
    /// `editor.snippetTabstopHighlightBackground` and its border, and
    /// `editor.snippetFinalTabstopHighlightBorder` (1px outlines).
    pub snippet_tabstop: Hsla,
    pub snippet_tabstop_border: Option<Hsla>,
    pub snippet_final_border: Option<Hsla>,
    pub brackets: BracketStyle,
    pub guides: GuideStyle,
    /// `editorInlayHint.*` and `editor.inlayHints.fontSize`.
    pub inlay: InlayStyle,
    /// `editor.foldPlaceholderForeground`: the folded range's `⋯`.
    pub fold_placeholder: Hsla,
    /// `editor.foldBackground`: a collapsed header's row (and its minimap tint).
    pub fold_background: Hsla,
    /// `editorGutter.foldingControlForeground`: the chevrons.
    pub fold_control: Hsla,
    /// The folding, wrapping, ruler, cursor and highlight settings the view reads.
    pub display: nv_settings::DisplaySettings,
    /// `editor.wordWrap` and `editor.wordWrapColumn`; Alt+Z overrides them per document.
    pub word_wrap: nv_settings::WordWrap,
    pub word_wrap_column: u32,
    /// `editorWordWrapIndicator.foreground`: the `↩` of `editor.wordWrapIndicator`.
    pub word_wrap_indicator_color: Hsla,
    /// The sticky scroll widget's colours.
    pub sticky: StickyStyle,
    pub overview: OverviewStyle,
    /// `editor.renderWhitespace`.
    pub render_whitespace: nv_settings::RenderWhitespace,
    /// `editorWhitespace.foreground`: the marks of render whitespace.
    pub whitespace: Hsla,
    /// The matching-bracket and selection highlight colours.
    pub highlights: HighlightStyle,
    /// `Some` for a simple widget (VS Code `isSimpleWidget`, such as the Source Control
    /// input): see [`SimpleWidget`]. `None` for a text editor.
    pub simple: Option<SimpleWidget>,
}

/// What a simple widget changes in the view (VS Code's SCM input: `isSimpleWidget: true` with
/// `getEditorConstructionOptions`, WB `lineDecorationsWidth:6`): its line decorations lane
/// is `line_decorations_width` wide; it draws no scrollbars and no overview ruler
/// (`scrollbar.vertical/horizontal: "hidden"`, `overviewRulerLanes: 0`) though its content
/// still scrolls, and a wheel at the end of its scroll goes on to what is under it
/// (`alwaysConsumeMouseWheel: false`); the editor zoom does not size its font
/// (`BareFontInfo._create(..., ignoreEditorZoom = isSimpleWidget)`), nor does the window
/// zoom here (it sits in the workbench chrome, which does not scale); and it has no find
/// widget (the find contribution is not among its contributions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimpleWidget {
    pub line_decorations_width: f32,
}

/// `editorBracketMatch.*`, `editor.selectionHighlight*` and `minimap.selectionOccurrenceHighlight`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightStyle {
    pub bracket_background: Hsla,
    pub bracket_border: Option<Hsla>,
    /// `editorBracketMatch.foreground`: no default; set, the matched brackets' characters
    /// take it (`.bracket-match-inline`).
    pub bracket_foreground: Option<Hsla>,
    /// `editor.selectionHighlightBackground` with its alpha halved (the theme participant's
    /// `.transparent(0.5)`).
    pub selection_background: Hsla,
    pub selection_border: Option<Hsla>,
    /// `minimap.selectionOccurrenceHighlight`.
    pub minimap_selection: Hsla,
}

impl HighlightStyle {
    pub fn from_theme(theme: &Theme) -> Self {
        let get = |key: &str| theme.color(key).map(hsla);
        let clear = gpui::transparent_black();
        let selection =
            theme
                .color("editor.selectionHighlightBackground")
                .map(|c| nv_theme::Rgba {
                    a: ((f64::from(c.a) * 0.5 * 255.0).round() / 255.0) as f32,
                    ..c
                });
        Self {
            bracket_background: get("editorBracketMatch.background").unwrap_or(clear),
            bracket_border: get("editorBracketMatch.border"),
            bracket_foreground: get("editorBracketMatch.foreground"),
            selection_background: selection.map(hsla).unwrap_or(clear),
            selection_border: get("editor.selectionHighlightBorder"),
            minimap_selection: get("minimap.selectionOccurrenceHighlight").unwrap_or(clear),
        }
    }
}

/// `editorStickyScroll.*`: the widget's text area, its line numbers panel, a hovered line, the
/// bottom border (none in the stock themes) and the shadow under it (`scrollbar.shadow`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StickyStyle {
    pub background: Hsla,
    pub gutter_background: Hsla,
    pub hover_background: Hsla,
    pub border: Option<Hsla>,
    pub shadow: Hsla,
}

impl StickyStyle {
    pub fn from_theme(theme: &Theme, editor_background: Hsla) -> Self {
        let get = |key: &str| theme.color(key).map(hsla);
        let background = get("editorStickyScroll.background").unwrap_or(editor_background);
        Self {
            background,
            gutter_background: get("editorStickyScrollGutter.background").unwrap_or(background),
            hover_background: get("editorStickyScrollHover.background")
                .unwrap_or_else(gpui::transparent_black),
            border: get("editorStickyScroll.border"),
            shadow: get("editorStickyScroll.shadow")
                .or_else(|| get("scrollbar.shadow"))
                .unwrap_or_else(gpui::transparent_black),
        }
    }
}

/// The overview ruler's colours as 0xRRGGBBAA (they are group keys of its collector); `None`:
/// the theme has no colour, and the decoration is not drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewStyle {
    pub find: Option<u32>,
    pub selection_highlight: Option<u32>,
    pub word_read: Option<u32>,
    pub word_write: Option<u32>,
    pub word_text: Option<u32>,
    pub range: Option<u32>,
    pub error: Option<u32>,
    pub warning: Option<u32>,
    pub info: Option<u32>,
    pub bracket: Option<u32>,
    pub modified: Option<u32>,
    pub added: Option<u32>,
    pub deleted: Option<u32>,
    pub border: Option<u32>,
    pub background: Option<u32>,
    /// The editor's background, the ruler's with the minimap on.
    pub editor_background: u32,
    /// The cursor colours at alpha x 0.7 (`transparent(.7)`).
    pub cursor: Option<u32>,
    pub cursor_primary: Option<u32>,
    pub cursor_secondary: Option<u32>,
}

/// A colour as 0xRRGGBBAA.
pub fn rgba_u32(c: nv_theme::Rgba) -> u32 {
    let byte = |v: f32| (f64::from(v) * 255.0).round().clamp(0.0, 255.0) as u32;
    byte(c.r) << 24 | byte(c.g) << 16 | byte(c.b) << 8 | byte(c.a)
}

impl OverviewStyle {
    pub fn from_theme(theme: &Theme, editor_background: nv_theme::Rgba) -> Self {
        let get = |key: &str| theme.color(key).map(rgba_u32);
        // `transparent(.7)`: the byte rounds in f64, where 0.7 x 255 is exactly half a byte.
        let fade = |key: &str| {
            theme.color(key).map(|c| {
                let a = (f64::from(c.a) * 0.7 * 255.0).round().clamp(0.0, 255.0) as u32;
                rgba_u32(c) & !0xff | a
            })
        };
        Self {
            find: get("editorOverviewRuler.findMatchForeground"),
            selection_highlight: get("editorOverviewRuler.selectionHighlightForeground"),
            word_read: get("editorOverviewRuler.wordHighlightForeground"),
            word_write: get("editorOverviewRuler.wordHighlightStrongForeground"),
            word_text: get("editorOverviewRuler.wordHighlightTextForeground"),
            range: get("editorOverviewRuler.rangeHighlightForeground"),
            error: get("editorOverviewRuler.errorForeground"),
            warning: get("editorOverviewRuler.warningForeground"),
            info: get("editorOverviewRuler.infoForeground"),
            bracket: get("editorOverviewRuler.bracketMatchForeground"),
            modified: get("editorOverviewRuler.modifiedForeground"),
            added: get("editorOverviewRuler.addedForeground"),
            deleted: get("editorOverviewRuler.deletedForeground"),
            border: get("editorOverviewRuler.border"),
            background: get("editorOverviewRuler.background"),
            editor_background: rgba_u32(editor_background),
            cursor: fade("editorCursor.foreground"),
            cursor_primary: fade("editorMultiCursor.primary.foreground"),
            cursor_secondary: fade("editorMultiCursor.secondary.foreground"),
        }
    }
}

/// The colours of inlay hints by kind, as (background, foreground), and
/// `editor.inlayHints.fontSize` (`None` or 0: the editor's).
#[derive(Clone, Debug, PartialEq)]
pub struct InlayStyle {
    pub base: (Option<Hsla>, Hsla),
    pub type_: (Option<Hsla>, Hsla),
    pub parameter: (Option<Hsla>, Hsla),
    /// `git.blame.editorDecorationForeground` (the base hint colour when the theme has none).
    pub blame: Hsla,
    pub font_size: Option<f32>,
    /// `editor.inlayHints.fontFamily` (`None`: the editor's).
    pub font_family: Option<SharedString>,
}

impl InlayStyle {
    pub fn from_theme(theme: &Theme, foreground: Hsla) -> Self {
        let pair = |bg: &str, fg: &str| {
            (
                theme.color(bg).map(hsla),
                theme.color(fg).map(hsla).unwrap_or(foreground),
            )
        };
        Self {
            base: pair("editorInlayHint.background", "editorInlayHint.foreground"),
            type_: pair(
                "editorInlayHint.typeBackground",
                "editorInlayHint.typeForeground",
            ),
            parameter: pair(
                "editorInlayHint.parameterBackground",
                "editorInlayHint.parameterForeground",
            ),
            blame: theme
                .color("git.blame.editorDecorationForeground")
                .map(hsla)
                .unwrap_or_else(|| {
                    theme
                        .color("editorInlayHint.foreground")
                        .map(hsla)
                        .unwrap_or(foreground)
                }),
            font_size: None,
            font_family: None,
        }
    }
}

/// Bracket pair colourization: `editor.bracketPairColorization.*` and the
/// `editorBracketHighlight.*` colours.
#[derive(Clone, Debug, PartialEq)]
pub struct BracketStyle {
    /// `editor.bracketPairColorization.enabled`.
    pub enabled: bool,
    /// `editor.bracketPairColorization.independentColorPoolPerBracketType`.
    pub independent_color_pool: bool,
    /// The theme's `editorBracketHighlight.foreground1..6` that are defined and not
    /// transparent, in order (VS Code cycles through only those).
    pub colors: Vec<Hsla>,
    /// `editorBracketHighlight.unexpectedBracket.foreground`.
    pub unexpected: Option<Hsla>,
}

impl BracketStyle {
    pub fn from_theme(theme: &Theme) -> Self {
        let colors = (1..=6)
            .filter_map(|n| theme.color(&format!("editorBracketHighlight.foreground{n}")))
            .filter(|c| c.a > 0.0)
            .map(hsla)
            .collect();
        Self {
            enabled: true,
            independent_color_pool: false,
            colors,
            unexpected: theme
                .color("editorBracketHighlight.unexpectedBracket.foreground")
                .map(hsla),
        }
    }

    /// The colour of `class`: `.bracket-highlighting-N` is the `N % 30`th of 30 rules that
    /// cycle through [`BracketStyle::colors`]. `None` (no rule) when there is none.
    pub fn color(&self, class: nv_editor::BracketClass) -> Option<Hsla> {
        match class {
            nv_editor::BracketClass::Level(n) => {
                (!self.colors.is_empty()).then(|| self.colors[n as usize % self.colors.len()])
            }
            nv_editor::BracketClass::Unexpected => self.unexpected,
        }
    }
}

/// Indent guides: `editor.guides.*` and the `editorIndentGuide.*` colours.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideStyle {
    /// `editor.guides.indentation`.
    pub indentation: bool,
    /// `editor.guides.highlightActiveIndentation`.
    pub highlight_active: bool,
    /// The theme's `editorIndentGuide.background1..6` and `activeBackground1..6`, as
    /// (guide, active guide) pairs of which both are defined and not transparent, in order:
    /// VS Code cycles through only those pairs.
    pub colors: Vec<(Hsla, Hsla)>,
}

impl GuideStyle {
    pub fn from_theme(theme: &Theme) -> Self {
        let opaque = |key: String| theme.color(&key).filter(|c| c.a > 0.0).map(hsla);
        let colors = (1..=6)
            .filter_map(|n| {
                Some((
                    opaque(format!("editorIndentGuide.background{n}"))?,
                    opaque(format!("editorIndentGuide.activeBackground{n}"))?,
                ))
            })
            .collect();
        Self {
            indentation: true,
            highlight_active: true,
            colors,
        }
    }

    /// The colour of the guide with `level` (`lvl-N`, N below 30, cycling through the pairs).
    /// `None` (no rule) when the theme defines no pair.
    pub fn color(&self, level: u8, active: bool) -> Option<Hsla> {
        let (guide, highlighted) = *self.colors.get(level as usize % self.colors.len().max(1))?;
        Some(if active { highlighted } else { guide })
    }
}

/// The overlay message (`.monaco-editor-overlaymessage .message`).
#[derive(Clone, Debug, PartialEq)]
pub struct MessageStyle {
    pub background: Hsla,
    pub foreground: Hsla,
    /// `inputValidation.infoBorder`: the border and the anchor.
    pub border: Hsla,
}

/// `editor.minimap.*` and the `minimapSlider.*` colours.
#[derive(Clone, Debug, PartialEq)]
pub struct MinimapStyle {
    pub max_column: u32,
    /// `editor.minimap.side`, `size` and `autohide`.
    pub side: nv_settings::MinimapSide,
    pub size: nv_settings::MinimapSize,
    pub autohide: nv_settings::MinimapAutohide,
    /// `editor.minimap.renderCharacters`, and `scale` (1, 2 or 3).
    pub render_characters: bool,
    pub scale: u32,
    /// `showSlider: always` (the default `mouseover` shows it while hovered).
    pub show_slider_always: bool,
    pub slider: Hsla,
    pub slider_hover: Hsla,
    pub slider_active: Hsla,
    /// `minimap.selectionHighlight`: the selected characters (and, at half alpha, their rows).
    pub selection: Hsla,
    /// `minimap.findMatchHighlight`.
    pub find: Hsla,
    /// `minimap.background`; unset, the editor's background fills the minimap.
    pub background: Option<Hsla>,
}

/// `Minimap._hideDelayedScheduler`: how long an `autohide: scroll` minimap stays after the
/// last scroll.
pub const MINIMAP_HIDE_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
/// The shadow left of the minimap (`.minimap-shadow-visible`: `left: -6px; width: 6px;
/// box-shadow: 0 0 6px rgba(0, 0, 0, .08)`).
pub const MINIMAP_SHADOW_WIDTH: f32 = 6.0;
pub const MINIMAP_SHADOW_ALPHA: f32 = 0.08;

impl MinimapStyle {
    /// What a decoration is painted with: the selection's own row highlight is its colour at
    /// half alpha (`transparent(.5)`).
    pub fn color(&self, kind: crate::minimap::MinimapDecoKind, style: &EditorStyle) -> Hsla {
        use crate::minimap::MinimapDecoKind::{Mark, Selection, SelectionLine};
        use crate::plan::MinimapMarkKind::{FindMatch, Fold, SelectionHighlight, WordHighlight};
        match kind {
            SelectionLine => Hsla {
                a: self.selection.a * 0.5,
                ..self.selection
            },
            Selection => self.selection,
            Mark(FindMatch) => self.find,
            Mark(Fold) => style.fold_background,
            Mark(SelectionHighlight | WordHighlight) => style.highlights.minimap_selection,
        }
    }

    pub fn from_theme(theme: &Theme) -> Self {
        let clear = nv_theme::Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        };
        let color = |key: &str| hsla(theme.color_or(key, clear));
        Self {
            max_column: 120,
            side: nv_settings::MinimapSide::Right,
            size: nv_settings::MinimapSize::Proportional,
            autohide: nv_settings::MinimapAutohide::None,
            render_characters: true,
            scale: 1,
            show_slider_always: false,
            slider: color("minimapSlider.background"),
            slider_hover: color("minimapSlider.hoverBackground"),
            slider_active: color("minimapSlider.activeBackground"),
            selection: color("minimap.selectionHighlight"),
            find: color("minimap.findMatchHighlight"),
            background: theme.color("minimap.background").map(hsla),
        }
    }

    /// What the minimap is filled with before its text (`_getMinimapBackground`).
    pub fn fill(&self, editor_background: Hsla) -> Hsla {
        self.background.unwrap_or(editor_background)
    }
}

/// Quick diff marks (`editorGutter.*`) and the diff editor's backgrounds (`diffEditor.*`).
#[derive(Clone, Debug, PartialEq)]
pub struct DiffStyle {
    pub added: Hsla,
    pub added_secondary: Hsla,
    pub modified: Hsla,
    pub modified_secondary: Hsla,
    pub deleted: Hsla,
    pub deleted_secondary: Hsla,
    /// `diffEditor.insertedLineBackground`, else `insertedTextBackground` (the
    /// `diffEditorGutter.*` colours default to these).
    pub inserted_line: Hsla,
    pub removed_line: Hsla,
    pub inserted_text: Hsla,
    pub removed_text: Hsla,
    /// `diffEditor.diagonalFill`.
    pub diagonal_fill: Hsla,
}

impl DiffStyle {
    pub fn from_theme(theme: &Theme) -> Self {
        let clear = nv_theme::Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        };
        let color = |key: &str| hsla(theme.color_or(key, clear));
        let line =
            |line: &str, text: &str| theme.color(line).map(hsla).unwrap_or_else(|| color(text));
        Self {
            added: color("editorGutter.addedBackground"),
            added_secondary: color("editorGutter.addedSecondaryBackground"),
            modified: color("editorGutter.modifiedBackground"),
            modified_secondary: color("editorGutter.modifiedSecondaryBackground"),
            deleted: color("editorGutter.deletedBackground"),
            deleted_secondary: color("editorGutter.deletedSecondaryBackground"),
            inserted_line: line(
                "diffEditor.insertedLineBackground",
                "diffEditor.insertedTextBackground",
            ),
            removed_line: line(
                "diffEditor.removedLineBackground",
                "diffEditor.removedTextBackground",
            ),
            inserted_text: color("diffEditor.insertedTextBackground"),
            removed_text: color("diffEditor.removedTextBackground"),
            diagonal_fill: color("diffEditor.diagonalFill"),
        }
    }

    /// A quick diff mark's colour.
    pub fn mark(&self, kind: crate::plan::QuickDiffKind, secondary: bool) -> Hsla {
        use crate::plan::QuickDiffKind::*;
        match (kind, secondary) {
            (Added, false) => self.added,
            (Added, true) => self.added_secondary,
            (Modified, false) => self.modified,
            (Modified, true) => self.modified_secondary,
            (Deleted, false) => self.deleted,
            (Deleted, true) => self.deleted_secondary,
        }
    }
}

/// Diagnostic decorations: the squiggles' `editorError/Warning/Info/Hint.foreground` (none
/// when the theme leaves one unset), the alpha of `editorUnnecessaryCode.opacity`, and the
/// strike-through colour of deprecated code (`editor.foreground`).
#[derive(Clone, Debug, PartialEq)]
pub struct DiagnosticStyle {
    pub error: Option<Hsla>,
    pub warning: Option<Hsla>,
    pub info: Option<Hsla>,
    pub hint: Option<Hsla>,
    /// `editorUnnecessaryCode.border`: a dashed 2px underline for unnecessary code.
    pub unnecessary_border: Option<Hsla>,
    pub unnecessary_opacity: f32,
    pub deprecated: Hsla,
}

impl DiagnosticStyle {
    pub fn from_theme(theme: &Theme, foreground: Hsla) -> Self {
        let color = |key: &str| theme.color(key).map(hsla);
        Self {
            error: color("editorError.foreground"),
            warning: color("editorWarning.foreground"),
            info: color("editorInfo.foreground"),
            hint: color("editorHint.foreground"),
            unnecessary_border: color("editorUnnecessaryCode.border"),
            unnecessary_opacity: theme
                .color("editorUnnecessaryCode.opacity")
                .map_or(1.0, |c| c.a),
            deprecated: foreground,
        }
    }

    pub fn squiggle(&self, kind: nv_editor::Squiggle) -> Option<Hsla> {
        use nv_editor::Squiggle::*;
        match kind {
            Error => self.error,
            Warning => self.warning,
            Info => self.info,
            Hint => self.hint,
            Unnecessary => self.unnecessary_border,
        }
    }
}

/// The find widget and the find decorations (`findWidget.css`, `editor.find*` colours).
#[derive(Clone, Debug, PartialEq)]
pub struct FindStyle {
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    /// `--vscode-shadow-lg`: `0 0 12px rgba(0, 0, 0, .14)`.
    pub shadow: Hsla,
    pub input_background: Hsla,
    pub input_border: Hsla,
    pub input_foreground: Hsla,
    pub placeholder: Hsla,
    pub focus_border: Hsla,
    pub option_active_background: Hsla,
    pub option_active_border: Hsla,
    pub option_active_foreground: Hsla,
    pub option_hover_background: Hsla,
    pub icon: Hsla,
    pub hover_background: Hsla,
    pub disabled: Hsla,
    pub error_foreground: Hsla,
    pub error_border: Hsla,
    /// `inputValidation.errorBackground` / `inputValidation.errorForeground`: the message
    /// under the find input.
    pub error_background: Hsla,
    pub error_message_foreground: Hsla,
    /// `inputValidation.warning*`: the message saying long lines were skipped.
    pub warning_border: Hsla,
    pub warning_background: Hsla,
    pub warning_message_foreground: Hsla,
    pub input_selection: Hsla,
    /// `editor.findMatchBackground`: the current match.
    pub match_background: Hsla,
    /// `editor.findMatchBorder`: the current match's 2px border (`None` when unset).
    pub match_border: Option<Hsla>,
    /// `editor.findMatchHighlightBackground`: the other matches.
    pub match_highlight: Hsla,
    /// `editor.findMatchForeground`: text colour of the current match (`None` when unset).
    pub match_foreground: Option<Hsla>,
    /// `editor.findMatchHighlightForeground`: text colour of the other matches (VS Code
    /// 1.151.1 `.findMatchInline`; `None` when unset).
    pub match_highlight_foreground: Option<Hsla>,
    /// `editor.findRangeHighlightBackground`: the Find in Selection scope.
    pub range_highlight: Hsla,
}

impl FindStyle {
    pub fn from_theme(theme: &Theme) -> Self {
        let clear = nv_theme::Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        };
        let color = |key: &str| hsla(theme.color_or(key, clear));
        Self {
            background: color("editorWidget.background"),
            foreground: color("editorWidget.foreground"),
            border: color("widget.border"),
            shadow: gpui::hsla(0., 0., 0., 0.14),
            input_background: color("input.background"),
            input_border: color("input.border"),
            input_foreground: color("input.foreground"),
            placeholder: color("input.placeholderForeground"),
            focus_border: color("focusBorder"),
            option_active_background: color("inputOption.activeBackground"),
            option_active_border: color("inputOption.activeBorder"),
            option_active_foreground: color("inputOption.activeForeground"),
            option_hover_background: color("inputOption.hoverBackground"),
            icon: color("icon.foreground"),
            hover_background: color("toolbar.hoverBackground"),
            disabled: color("disabledForeground"),
            error_foreground: color("errorForeground"),
            error_border: color("inputValidation.errorBorder"),
            error_background: color("inputValidation.errorBackground"),
            error_message_foreground: color("inputValidation.errorForeground"),
            warning_border: color("inputValidation.warningBorder"),
            warning_background: color("inputValidation.warningBackground"),
            warning_message_foreground: color("inputValidation.warningForeground"),
            input_selection: color("editor.selectionBackground"),
            match_background: color("editor.findMatchBackground"),
            match_border: theme.color("editor.findMatchBorder").map(hsla),
            match_highlight: color("editor.findMatchHighlightBackground"),
            match_foreground: theme.color("editor.findMatchForeground").map(hsla),
            match_highlight_foreground: theme
                .color("editor.findMatchHighlightForeground")
                .map(hsla),
            range_highlight: color("editor.findRangeHighlightBackground"),
        }
    }
}

/// `.dnd-target` colours: vs-dark `border-right: 2px dotted #AEAFAD; color: #51504f`,
/// vs and hc-light `2px dotted black; color: #fff`, hc-black `2px dotted #fff; color: #000`.
fn dnd_colours(kind: nv_theme::RegistryType) -> (nv_theme::Rgba, nv_theme::Rgba) {
    match kind {
        nv_theme::RegistryType::Dark => (
            nv_theme::Rgba::rgb(0xAE, 0xAF, 0xAD),
            nv_theme::Rgba::rgb(0x51, 0x50, 0x4f),
        ),
        nv_theme::RegistryType::HcDark => (
            nv_theme::Rgba::rgb(0xff, 0xff, 0xff),
            nv_theme::Rgba::rgb(0x00, 0x00, 0x00),
        ),
        nv_theme::RegistryType::Light | nv_theme::RegistryType::HcLight => (
            nv_theme::Rgba::rgb(0x00, 0x00, 0x00),
            nv_theme::Rgba::rgb(0xff, 0xff, 0xff),
        ),
    }
}

/// `border: 2px solid`, `1px` where `isHighContrast` (`Df(type)`).
pub fn line_highlight_border_width(kind: nv_theme::RegistryType) -> f32 {
    match kind {
        nv_theme::RegistryType::HcDark | nv_theme::RegistryType::HcLight => 1.0,
        _ => 2.0,
    }
}

pub fn hsla(c: nv_theme::Rgba) -> Hsla {
    Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

impl EditorStyle {
    pub fn from_theme(theme: &Theme) -> Self {
        let color = |key: &str| hsla(theme.drawn_color(key));
        let foreground = color("editor.foreground");
        let background = color("editor.background");
        Self {
            font_family: "Menlo".into(),
            font_size: px(12.),
            line_height: px(18.),
            cursor_width: px(2.),
            background,
            foreground,
            line_highlight: theme.color("editor.lineHighlightBackground").map(hsla),
            inactive_line_highlight: theme
                .color("editor.inactiveLineHighlightBackground")
                .map(hsla),
            selection: color("editor.selectionBackground"),
            inactive_selection: color("editor.inactiveSelectionBackground"),
            range_highlight: color("editor.rangeHighlightBackground"),
            cursor: theme
                .color("editorCursor.foreground")
                .map(hsla)
                .unwrap_or(foreground),
            line_number: color("editorLineNumber.foreground"),
            active_line_number: color("editorLineNumber.activeForeground"),
            line_number_dimmed: theme
                .color("editorLineNumber.dimmedForeground")
                .map(hsla)
                .unwrap_or_else(|| {
                    // `.transparent(.4)`: the alpha scaled and rounded to a byte.
                    let c = theme.drawn_color("editorLineNumber.foreground");
                    let a = (f64::from(c.a) * 0.4 * 255.0).round() / 255.0;
                    hsla(nv_theme::Rgba { a: a as f32, ..c })
                }),
            ruler: color("editorRuler.foreground"),
            cursor_text: {
                let c = theme.color("editorCursor.foreground");
                theme
                    .color("editorCursor.background")
                    .map(hsla)
                    .unwrap_or_else(|| match c {
                        Some(c) => hsla(nv_theme::Rgba {
                            r: 1.0 - c.r,
                            g: 1.0 - c.g,
                            b: 1.0 - c.b,
                            a: c.a,
                        }),
                        None => foreground,
                    })
            },
            line_highlight_border: {
                let background = theme.color("editor.lineHighlightBackground");
                (background.is_none_or(|c| c.a <= 0.0)
                    || theme.defines("editor.lineHighlightBorder"))
                .then(|| theme.color("editor.lineHighlightBorder").map(hsla))
                .flatten()
            },
            line_highlight_border_width: line_highlight_border_width(theme.registry_type()),
            dnd_target_border: hsla(dnd_colours(theme.registry_type()).0),
            dnd_target_foreground: hsla(dnd_colours(theme.registry_type()).1),
            scrollbar_thumb: color("scrollbarSlider.background"),
            scrollbar_thumb_hover: color("scrollbarSlider.hoverBackground"),
            scrollbar_thumb_active: color("scrollbarSlider.activeBackground"),
            tokens: HIGHLIGHT_NAMES
                .iter()
                .map(|name| {
                    let t = theme.style_for_capture(name);
                    TokenPaint {
                        color: t.foreground.map(hsla),
                        bold: t.bold,
                        italic: t.italic,
                        underline: t.underline,
                    }
                })
                .collect(),
            find: FindStyle::from_theme(theme),
            diff: DiffStyle::from_theme(theme),
            diagnostics: DiagnosticStyle::from_theme(theme, foreground),
            minimap: Some(MinimapStyle::from_theme(theme)),
            folding: true,
            glyph_margin: true,
            link: color("editorLink.activeForeground"),
            gutter_background: None,
            match_highlight: color("editor.rangeHighlightBackground"),
            match_highlight_border: theme.color("editor.rangeHighlightBorder").map(hsla),
            word_highlight: color("editor.wordHighlightBackground"),
            word_highlight_strong: color("editor.wordHighlightStrongBackground"),
            word_highlight_text: color("editor.wordHighlightTextBackground"),
            message: MessageStyle {
                background: color("editorHoverWidget.background"),
                foreground: color("editorHoverWidget.foreground"),
                border: color("inputValidation.infoBorder"),
            },
            snippet_tabstop: theme
                .color("editor.snippetTabstopHighlightBackground")
                .map(hsla)
                .unwrap_or(gpui::transparent_black()),
            snippet_tabstop_border: theme
                .color("editor.snippetTabstopHighlightBorder")
                .map(hsla),
            snippet_final_border: theme
                .color("editor.snippetFinalTabstopHighlightBorder")
                .map(hsla),
            brackets: BracketStyle::from_theme(theme),
            guides: GuideStyle::from_theme(theme),
            inlay: InlayStyle::from_theme(theme, foreground),
            fold_placeholder: theme
                .color("editor.foldPlaceholderForeground")
                .map(hsla)
                .unwrap_or(foreground),
            fold_background: color("editor.foldBackground"),
            fold_control: color("editorGutter.foldingControlForeground"),
            display: nv_settings::DisplaySettings::default(),
            word_wrap: nv_settings::WordWrap::Off,
            word_wrap_column: 80,
            simple: None,
            word_wrap_indicator_color: theme
                .color("editorWordWrapIndicator.foreground")
                .or_else(|| theme.color("editorWhitespace.foreground"))
                .map(hsla)
                .unwrap_or(foreground),
            sticky: StickyStyle::from_theme(theme, background),
            render_whitespace: nv_settings::RenderWhitespace::Selection,
            whitespace: color("editorWhitespace.foreground"),
            highlights: HighlightStyle::from_theme(theme),
            overview: OverviewStyle::from_theme(theme, theme.drawn_color("editor.background")),
        }
    }

    /// How an inlay hint of `kind` paints. VS Code `_fillInColors` picks the pair by kind;
    /// `_getLayoutInfo` takes `editor.inlayHints.fontSize` only from 5 up to the editor's size.
    pub fn inlay_paint(&self, kind: nv_display::InlayKind) -> crate::plan::InlayPaint {
        use nv_display::InlayKind::*;
        let (background, foreground) = match kind {
            Type => self.inlay.type_,
            Parameter => self.inlay.parameter,
            Other => self.inlay.base,
        };
        let editor = self.font_size.as_f32();
        let font_size = match self.inlay.font_size {
            Some(n) if n >= 5.0 && n <= editor => n,
            _ => editor,
        };
        crate::plan::InlayPaint {
            background,
            foreground,
            font_size,
        }
    }

    /// The colour of injected text of `style`.
    pub fn inject_color(&self, style: nv_display::InjectStyle) -> Hsla {
        use nv_display::InjectStyle::*;
        match style {
            FoldPlaceholder => self.fold_placeholder,
            Inlay { kind, .. } => self.inlay_paint(kind).foreground,
            Plain => self.foreground,
            Annotation => self.inlay.blame,
            // The paint may have a colour of its own over this.
            Painted(_) => self.foreground,
        }
    }

    /// The colour a plan rect of `kind` is painted with, in a focused editor or not.
    pub fn rect_color(&self, kind: crate::plan::RectKind, focused: bool) -> Option<Hsla> {
        use crate::plan::RectKind::*;
        match kind {
            CurrentLine if focused => self.line_highlight,
            CurrentLine => self.inactive_line_highlight,
            Selection if focused => Some(self.selection),
            Selection => Some(self.inactive_selection),
            SelectionCutout => Some(self.background),
            RangeHighlight => Some(self.range_highlight),
            FindScope => Some(self.find.range_highlight),
            FindMatch => Some(self.find.match_highlight),
            CurrentFindMatch => Some(self.find.match_background),
            MatchHighlight => Some(self.match_highlight),
            WordHighlight => Some(self.word_highlight),
            WordHighlightStrong => Some(self.word_highlight_strong),
            WordHighlightText => Some(self.word_highlight_text),
            SnippetTabstop | SnippetFinalTabstop => None,
            InlayBackground(kind) => self.inlay_paint(kind).background,
            FoldedBackground => Some(self.fold_background),
            IndentGuide { level, active } => self.guides.color(level, active),
            Ruler { color } => Some(color.map(|c| gpui::rgba(c).into()).unwrap_or(self.ruler)),
            BracketMatch => Some(self.highlights.bracket_background),
            SelectionHighlight => Some(self.highlights.selection_background),
            Cursor | CursorOutline => Some(self.cursor),
            DndTarget => Some(self.dnd_target_border),
            CurrentLineMargin if focused => self.line_highlight,
            CurrentLineMargin => self.inactive_line_highlight,
            CurrentLineBorder { .. } => self.line_highlight_border,
            StickyShadow => Some(self.sticky.shadow),
            StickyBorder => self.sticky.border,
            ScrollbarThumb | HorizontalScrollbarThumb => Some(self.scrollbar_thumb),
            Line(crate::plan::LineKind::Inserted) => Some(self.diff.inserted_line),
            Line(crate::plan::LineKind::Removed) => Some(self.diff.removed_line),
            Line(crate::plan::LineKind::Padding) => Some(self.diff.diagonal_fill),
            Text(crate::plan::TextKind::Inserted) => Some(self.diff.inserted_text),
            Text(crate::plan::TextKind::Removed) => Some(self.diff.removed_text),
            // Drawn with the view's paints.
            Painted(_) => None,
            QuickDiff { kind, secondary } => Some(self.diff.mark(kind, secondary)),
            Sign(_) => Some(self.foreground.opacity(crate::plan::SIGN_OPACITY)),
        }
    }

    /// A slider's colour in `state`, at the scrollbar's `opacity`.
    pub fn slider_color(&self, state: crate::scrollbars::SliderState, opacity: f32) -> Hsla {
        use crate::scrollbars::SliderState::*;
        let c = match state {
            Normal => self.scrollbar_thumb,
            Hovered => self.scrollbar_thumb_hover,
            Active => self.scrollbar_thumb_active,
        };
        c.opacity(opacity)
    }

    /// The colour of a line number: the dimmed one wins over the active one (its rule is
    /// registered after it), then the active one, then the plain one.
    pub fn number_color(&self, active: bool, dimmed: bool) -> Hsla {
        if dimmed {
            self.line_number_dimmed
        } else if active {
            self.active_line_number
        } else {
            self.line_number
        }
    }

    pub fn token(&self, id: Option<nv_syntax::HighlightId>) -> TokenPaint {
        id.and_then(|h| self.tokens.get(h.0 as usize).copied())
            .unwrap_or(TokenPaint {
                color: None,
                bold: false,
                italic: false,
                underline: false,
            })
    }
}

#[cfg(test)]
mod minimap_colour_tests {
    use super::*;
    use crate::minimap::MinimapDecoKind::{Mark, Selection, SelectionLine};
    use crate::plan::MinimapMarkKind::{FindMatch, Fold, SelectionHighlight, WordHighlight};

    fn rgba(hex: u32) -> Hsla {
        let c = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
        gpui::Rgba {
            r: c(24),
            g: c(16),
            b: c(8),
            a: c(0),
        }
        .into()
    }

    /// The theme rounds alpha to three decimals.
    fn same(a: Hsla, b: Hsla) -> bool {
        [(a.h, b.h), (a.s, b.s), (a.l, b.l), (a.a, b.a)]
            .iter()
            .all(|(x, y)| (x - y).abs() < 0.002)
    }

    #[test]
    fn minimap_colours_come_from_the_theme() {
        let style = EditorStyle::from_theme(&Theme::dark_2026());
        let ms = style.minimap.clone().expect("minimap");
        assert!(same(ms.selection, rgba(0x276782dd)));
        // VS Code 1.151.1 `minimap.findMatchHighlight`: `editorOverviewRuler.findMatchForeground`
        // (#3a94bc in Dark 2026) with its alpha set to 0.8.
        assert!(same(ms.find, rgba(0x3a94bccc)));
        let line = ms.color(SelectionLine, &style);
        assert_eq!(
            (line.h, line.s, line.l),
            (ms.selection.h, ms.selection.s, ms.selection.l)
        );
        assert_eq!(line.a, ms.selection.a * 0.5);
        assert_eq!(ms.color(Selection, &style), ms.selection);
        assert_eq!(ms.color(Mark(FindMatch), &style), ms.find);
        let occurrence = style.highlights.minimap_selection;
        assert!(same(occurrence, rgba(0x27678260)));
        assert_eq!(ms.color(Mark(SelectionHighlight), &style), occurrence);
        assert_eq!(ms.color(Mark(WordHighlight), &style), occurrence);
        assert_eq!(ms.color(Mark(Fold), &style), style.fold_background);
    }
}

#[cfg(test)]
mod dnd_colour_tests {
    use super::*;

    fn rgba(hex: u32) -> Hsla {
        let c = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
        gpui::Rgba {
            r: c(24),
            g: c(16),
            b: c(8),
            a: c(0),
        }
        .into()
    }

    #[test]
    fn dnd_target_colours_match_bundle_css_per_theme() {
        let dark = EditorStyle::from_theme(&Theme::dark_2026());
        assert_eq!(dark.dnd_target_border, rgba(0xaeafadff));
        assert_eq!(dark.dnd_target_foreground, rgba(0x51504fff));
        let light = EditorStyle::from_theme(&Theme::light_2026());
        assert_eq!(light.dnd_target_border, rgba(0x000000ff));
        assert_eq!(light.dnd_target_foreground, rgba(0xffffffff));
        let hc = EditorStyle::from_theme(&Theme::builtin("Default High Contrast").unwrap());
        assert_eq!(hc.dnd_target_border, rgba(0xffffffff));
        assert_eq!(hc.dnd_target_foreground, rgba(0x000000ff));
        let hcl = EditorStyle::from_theme(&Theme::builtin("Default High Contrast Light").unwrap());
        assert_eq!(hcl.dnd_target_border, rgba(0x000000ff));
        assert_eq!(hcl.dnd_target_foreground, rgba(0xffffffff));
    }
}
