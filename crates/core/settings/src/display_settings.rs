//! How the editor displays text: folding, wrapping, sticky scroll, rulers, cursor and
//! highlight options. VS Code 1.140.0's editor-option table (option numbers in the comments
//! are its `EditorOption` ids), with its validation: a value of the wrong type or outside an
//! enum falls back to the default, numbers are clamped.
use crate::typed::Reader;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowFoldingControls {
    Always,
    Never,
    #[default]
    Mouseover,
}

/// `editor.indentSize`: the string "tabSize" (follow `editor.tabSize`) or a number of columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentSize {
    TabSize,
    Columns(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldingStrategy {
    Auto,
    Indentation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrappingIndent {
    None,
    Same,
    Indent,
    DeepIndent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrappingStrategy {
    Simple,
    Advanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordBreak {
    Normal,
    KeepAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickyModel {
    Outline,
    FoldingProvider,
    Indentation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineNumbers {
    Off,
    #[default]
    On,
    Relative,
    Interval,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorStyle {
    #[default]
    Line,
    Block,
    Underline,
    LineThin,
    BlockOutline,
    UnderlineThin,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderLineHighlight {
    None,
    Gutter,
    #[default]
    Line,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchBrackets {
    Always,
    Near,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapSize {
    Proportional,
    Fill,
    Fit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapAutohide {
    None,
    Mouseover,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectedTextMatchMode {
    FindOptions,
    CaseSensitive,
    CaseInsensitive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderFinalNewline {
    Off,
    On,
    /// The default on macOS (`isMacintosh ? "dimmed" : "on"`).
    #[default]
    Dimmed,
}

/// One entry of `editor.rulers`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruler {
    pub column: u32,
    pub color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickyScrollSettings {
    pub enabled: bool,
    pub max_line_count: u32,
    pub default_model: StickyModel,
    pub scroll_with_editor: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplaySettings {
    pub folding: bool,
    pub folding_strategy: FoldingStrategy,
    pub folding_highlight: bool,
    pub folding_imports_by_default: bool,
    pub folding_maximum_regions: u32,
    pub unfold_on_click_after_end_of_line: bool,
    pub show_folding_controls: ShowFoldingControls,
    pub wrapping_indent: WrappingIndent,
    pub wrapping_strategy: WrappingStrategy,
    pub word_break: WordBreak,
    pub sticky_scroll: StickyScrollSettings,
    pub line_numbers: LineNumbers,
    pub rulers: Vec<Ruler>,
    pub cursor_style: CursorStyle,
    pub cursor_width: u32,
    pub render_line_highlight: RenderLineHighlight,
    pub render_line_highlight_only_when_focus: bool,
    pub render_control_characters: bool,
    pub match_brackets: MatchBrackets,
    pub selection_highlight: bool,
    pub selection_highlight_max_length: u32,
    pub selection_highlight_multiline: bool,
    pub large_file_optimizations: bool,
    pub mouse_wheel_zoom: bool,
    pub minimap_side: MinimapSide,
    pub minimap_size: MinimapSize,
    pub minimap_autohide: MinimapAutohide,
    pub word_wrap_indicator: bool,
    pub selected_text_match_mode: SelectedTextMatchMode,
    pub render_final_newline: RenderFinalNewline,
    pub overview_ruler_border: bool,
    pub hide_cursor_in_overview_ruler: bool,
    pub indent_size: IndentSize,
    pub scroll_beyond_last_line: bool,
}

impl Default for DisplaySettings {
    /// VS Code's defaults.
    fn default() -> Self {
        static DEFAULT: std::sync::OnceLock<DisplaySettings> = std::sync::OnceLock::new();
        DEFAULT
            .get_or_init(|| crate::Settings::default().editor.display)
            .clone()
    }
}

const MAX_INT: i64 = 1 << 30;

/// VS Code `clampedInt`: `parseInt`, so the fraction is cut off toward zero.
fn clamped(r: &mut Reader, key: &str, min: i64, max: i64) -> u32 {
    (r.num(key).trunc() as i64).clamp(min, max) as u32
}

pub(crate) fn read(r: &mut Reader) -> DisplaySettings {
    DisplaySettings {
        folding: r.bool("editor.folding"),
        folding_strategy: r.one_of(
            "editor.foldingStrategy",
            &[
                ("auto", FoldingStrategy::Auto),
                ("indentation", FoldingStrategy::Indentation),
            ],
        ),
        folding_highlight: r.bool("editor.foldingHighlight"),
        folding_imports_by_default: r.bool("editor.foldingImportsByDefault"),
        folding_maximum_regions: clamped(r, "editor.foldingMaximumRegions", 10, 65_000),
        unfold_on_click_after_end_of_line: r.bool("editor.unfoldOnClickAfterEndOfLine"),
        show_folding_controls: r.one_of(
            "editor.showFoldingControls",
            &[
                ("always", ShowFoldingControls::Always),
                ("never", ShowFoldingControls::Never),
                ("mouseover", ShowFoldingControls::Mouseover),
            ],
        ),
        wrapping_indent: r.one_of(
            "editor.wrappingIndent",
            &[
                ("none", WrappingIndent::None),
                ("same", WrappingIndent::Same),
                ("indent", WrappingIndent::Indent),
                ("deepIndent", WrappingIndent::DeepIndent),
            ],
        ),
        wrapping_strategy: r.one_of(
            "editor.wrappingStrategy",
            &[
                ("simple", WrappingStrategy::Simple),
                ("advanced", WrappingStrategy::Advanced),
            ],
        ),
        word_break: r.one_of(
            "editor.wordBreak",
            &[
                ("normal", WordBreak::Normal),
                ("keepAll", WordBreak::KeepAll),
            ],
        ),
        sticky_scroll: StickyScrollSettings {
            enabled: r.bool("editor.stickyScroll.enabled"),
            max_line_count: clamped(r, "editor.stickyScroll.maxLineCount", 1, 20),
            default_model: r.one_of(
                "editor.stickyScroll.defaultModel",
                &[
                    ("outlineModel", StickyModel::Outline),
                    ("foldingProviderModel", StickyModel::FoldingProvider),
                    ("indentationModel", StickyModel::Indentation),
                ],
            ),
            scroll_with_editor: r.bool("editor.stickyScroll.scrollWithEditor"),
        },
        // `BOi.validate`: anything that is not "on", "relative" or "interval" is off.
        line_numbers: r.get("editor.lineNumbers", |v| {
            Some(match v.as_str() {
                Some("on") => LineNumbers::On,
                Some("relative") => LineNumbers::Relative,
                Some("interval") => LineNumbers::Interval,
                _ => LineNumbers::Off,
            })
        }),
        rulers: r.get("editor.rulers", rulers),
        cursor_style: r.one_of(
            "editor.cursorStyle",
            &[
                ("line", CursorStyle::Line),
                ("block", CursorStyle::Block),
                ("underline", CursorStyle::Underline),
                ("line-thin", CursorStyle::LineThin),
                ("block-outline", CursorStyle::BlockOutline),
                ("underline-thin", CursorStyle::UnderlineThin),
            ],
        ),
        cursor_width: clamped(r, "editor.cursorWidth", 0, MAX_INT),
        render_line_highlight: r.one_of(
            "editor.renderLineHighlight",
            &[
                ("none", RenderLineHighlight::None),
                ("gutter", RenderLineHighlight::Gutter),
                ("line", RenderLineHighlight::Line),
                ("all", RenderLineHighlight::All),
            ],
        ),
        render_line_highlight_only_when_focus: r.bool("editor.renderLineHighlightOnlyWhenFocus"),
        render_control_characters: r.bool("editor.renderControlCharacters"),
        match_brackets: r.one_of(
            "editor.matchBrackets",
            &[
                ("always", MatchBrackets::Always),
                ("near", MatchBrackets::Near),
                ("never", MatchBrackets::Never),
            ],
        ),
        selection_highlight: r.bool("editor.selectionHighlight"),
        selection_highlight_max_length: clamped(
            r,
            "editor.selectionHighlightMaxLength",
            0,
            MAX_INT,
        ),
        selection_highlight_multiline: r.bool("editor.selectionHighlightMultiline"),
        large_file_optimizations: r.bool("editor.largeFileOptimizations"),
        mouse_wheel_zoom: r.bool("editor.mouseWheelZoom"),
        minimap_side: r.one_of(
            "editor.minimap.side",
            &[("left", MinimapSide::Left), ("right", MinimapSide::Right)],
        ),
        minimap_size: r.one_of(
            "editor.minimap.size",
            &[
                ("proportional", MinimapSize::Proportional),
                ("fill", MinimapSize::Fill),
                ("fit", MinimapSize::Fit),
            ],
        ),
        minimap_autohide: r.one_of(
            "editor.minimap.autohide",
            &[
                ("none", MinimapAutohide::None),
                ("mouseover", MinimapAutohide::Mouseover),
                ("scroll", MinimapAutohide::Scroll),
            ],
        ),
        word_wrap_indicator: r.bool("editor.wordWrapIndicator"),
        selected_text_match_mode: r.one_of(
            "editor.selectedTextMatchMode",
            &[
                ("findOptions", SelectedTextMatchMode::FindOptions),
                ("caseSensitive", SelectedTextMatchMode::CaseSensitive),
                ("caseInsensitive", SelectedTextMatchMode::CaseInsensitive),
            ],
        ),
        render_final_newline: r.one_of(
            "editor.renderFinalNewline",
            &[
                ("off", RenderFinalNewline::Off),
                ("on", RenderFinalNewline::On),
                ("dimmed", RenderFinalNewline::Dimmed),
            ],
        ),
        overview_ruler_border: r.bool("editor.overviewRulerBorder"),
        hide_cursor_in_overview_ruler: r.bool("editor.hideCursorInOverviewRuler"),
        // The schema is `"tabSize" | number >= 1`; a number is cut to an integer.
        indent_size: r.get("editor.indentSize", |v| match v {
            Value::String(s) if s == "tabSize" => Some(IndentSize::TabSize),
            Value::Number(n) => n
                .as_f64()
                .filter(|n| *n >= 1.0)
                .map(|n| IndentSize::Columns((n.trunc() as i64).min(MAX_INT) as u32)),
            _ => None,
        }),
        scroll_beyond_last_line: r.bool("editor.scrollBeyondLastLine"),
    }
}

/// `VOi.validate`: numbers and `{column, color}` objects, columns clamped to `0..=10000`,
/// sorted by column; anything else in the array is skipped. Not an array: the default.
fn rulers(v: &Value) -> Option<Vec<Ruler>> {
    let column = |v: Option<&Value>| {
        v.and_then(Value::as_f64)
            .map_or(0, |n| (n.trunc() as i64).clamp(0, 10_000) as u32)
    };
    let mut out: Vec<Ruler> = v
        .as_array()?
        .iter()
        .filter_map(|item| match item {
            Value::Number(_) => Some(Ruler {
                column: column(Some(item)),
                color: None,
            }),
            Value::Object(o) => Some(Ruler {
                column: column(o.get("column")),
                color: o.get("color").and_then(Value::as_str).map(str::to_string),
            }),
            _ => None,
        })
        .collect();
    out.sort_by_key(|r| r.column);
    Some(out)
}

/// VS Code 1.140.0's defaults for these keys on macOS.
pub(crate) fn defaults() -> Map<String, Value> {
    let Value::Object(map) = json!({
        "editor.folding": true,
        "editor.indentSize": "tabSize",
        "editor.scrollBeyondLastLine": true,
        "editor.foldingStrategy": "auto",
        "editor.foldingHighlight": true,
        "editor.foldingImportsByDefault": false,
        "editor.foldingMaximumRegions": 5000,
        "editor.unfoldOnClickAfterEndOfLine": false,
        "editor.showFoldingControls": "mouseover",
        "editor.wrappingIndent": "same",
        "editor.wrappingStrategy": "simple",
        "editor.wordBreak": "normal",
        "editor.stickyScroll.enabled": true,
        "editor.stickyScroll.maxLineCount": 5,
        "editor.stickyScroll.defaultModel": "outlineModel",
        "editor.stickyScroll.scrollWithEditor": true,
        "editor.lineNumbers": "on",
        "editor.rulers": [],
        "editor.cursorStyle": "line",
        "editor.cursorWidth": 0,
        "editor.renderLineHighlight": "line",
        "editor.renderLineHighlightOnlyWhenFocus": false,
        "editor.renderControlCharacters": true,
        "editor.matchBrackets": "always",
        "editor.selectionHighlight": true,
        "editor.selectionHighlightMaxLength": 200,
        "editor.selectionHighlightMultiline": false,
        "editor.largeFileOptimizations": true,
        "editor.mouseWheelZoom": false,
        "editor.minimap.side": "right",
        "editor.minimap.size": "proportional",
        "editor.minimap.autohide": "none",
        "editor.wordWrapIndicator": false,
        "editor.selectedTextMatchMode": "findOptions",
        "editor.renderFinalNewline": "dimmed",
        "editor.overviewRulerBorder": true,
        "editor.hideCursorInOverviewRuler": false
    }) else {
        unreachable!("an object literal")
    };
    map
}
