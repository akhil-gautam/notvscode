//! The settings notvscode reads, typed, with VS Code's validation: a value of the wrong type
//! or outside an enum falls back to the default (and is counted in `problems`), numbers are
//! clamped to VS Code's ranges.
use crate::layer::{Layer, merged_value_for};
use serde_json::Value;

/// VS Code `EDITOR_FONT_DEFAULTS` / `fontInfo.ts` on macOS.
const GOLDEN_LINE_HEIGHT_RATIO: f32 = 1.5;
const MINIMUM_LINE_HEIGHT: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordWrap {
    Off,
    On,
    WordWrapColumn,
    Bounded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderWhitespace {
    None,
    Boundary,
    Selection,
    Trailing,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorBlinking {
    Blink,
    Smooth,
    Phase,
    Expand,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSave {
    Off,
    AfterDelay,
    OnFocusChange,
    OnWindowChange,
}

/// `git.promptToSaveFilesBeforeCommit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptToSave {
    /// Any unsaved file in the repository.
    Always,
    /// Only unsaved files that are staged.
    Staged,
    Never,
}

/// `explorer.autoReveal`: `true`, `false` or `"focusNoScroll"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoReveal {
    On,
    Off,
    /// Select the active editor's file without scrolling the tree to it.
    FocusNoScroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
    Auto,
}

/// One entry of `files.exclude` / `search.exclude`: `true`/`false`, or a sibling condition
/// (`{"when": "$(basename).ts"}`: exclude only when a sibling with that name exists).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExcludeValue {
    Enabled(bool),
    When(String),
}

impl ExcludeValue {
    pub fn is_active(&self) -> bool {
        !matches!(self, ExcludeValue::Enabled(false))
    }
    pub fn when(&self) -> Option<&str> {
        match self {
            ExcludeValue::When(w) => Some(w),
            ExcludeValue::Enabled(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MinimapSettings {
    pub enabled: bool,
    pub render_characters: bool,
    pub max_column: u32,
    /// 1, 2 or 3.
    pub scale: u32,
    /// `"always"` or `"mouseover"`.
    pub show_slider_always: bool,
}

/// `editor.bracketPairColorization.*`.
#[derive(Clone, Debug, PartialEq)]
pub struct BracketPairColorization {
    pub enabled: bool,
    /// `independentColorPoolPerBracketType`: each bracket type counts its own depth.
    pub independent_color_pool_per_bracket_type: bool,
}

/// `editor.guides.*` (bracket pair guides, `editor.guides.bracketPairs`, are not drawn).
#[derive(Clone, Debug, PartialEq)]
pub struct GuideSettings {
    /// `editor.guides.indentation`.
    pub indentation: bool,
    /// `editor.guides.highlightActiveIndentation` is `true` or `"always"` (they differ only
    /// where bracket pair guides are drawn too).
    pub highlight_active_indentation: bool,
}

/// `editor.comments.*`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentsSettings {
    pub insert_space: bool,
    pub ignore_empty_lines: bool,
}

/// `editor.smartSelect.*`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartSelectSettings {
    pub select_leading_and_trailing_whitespace: bool,
    pub select_subwords: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditorSettings {
    pub font_family: String,
    pub font_size: f32,
    /// Resolved line height in pixels (VS Code `FontInfo.lineHeight`).
    pub line_height: f32,
    pub tab_size: u32,
    pub insert_spaces: bool,
    pub detect_indentation: bool,
    pub word_wrap: WordWrap,
    pub word_wrap_column: u32,
    pub minimap: MinimapSettings,
    pub bracket_pair_colorization: BracketPairColorization,
    pub guides: GuideSettings,
    pub render_whitespace: RenderWhitespace,
    pub cursor_blinking: CursorBlinking,
    /// `editor.formatOnSave`.
    pub format_on_save: bool,
    /// `editor.formatOnType` and `editor.formatOnPaste`.
    pub format_on_type: bool,
    pub format_on_paste: bool,
    pub suggest: SuggestSettings,
    pub hover: HoverSettings,
    pub parameter_hints: ParameterHintsSettings,
    /// `editor.lightbulb.enabled`.
    pub lightbulb: Lightbulb,
    /// `editor.codeActionWidget.showHeaders`.
    pub code_action_headers: bool,
    /// `editor.occurrencesHighlight` is not `off` (`multiFile` highlights only the
    /// focused file).
    pub occurrences_highlight: bool,
    /// `editor.occurrencesHighlightDelay`, in ms.
    pub occurrences_highlight_delay: u64,
    /// `editor.semanticHighlighting.enabled`.
    pub semantic_highlighting: SemanticHighlighting,
    /// `editor.inlayHints.*`.
    pub inlay_hints: InlayHintsSettings,
    /// `editor.codeLens*`.
    pub code_lens: CodeLensSettings,
    /// `editor.links`.
    pub links: bool,
    /// `editor.comments.*`.
    pub comments: CommentsSettings,
    /// `editor.columnSelection`.
    pub column_selection: bool,
    /// `editor.dragAndDrop`.
    pub drag_and_drop: bool,
    /// `editor.smartSelect.*`.
    pub smart_select: SmartSelectSettings,
    /// `editor.multiCursorLimit`.
    pub multi_cursor_limit: usize,
    /// `editor.autoIndent`.
    pub auto_indent: AutoIndentMode,
    /// `editor.autoIndentOnPaste`.
    pub auto_indent_on_paste: bool,
    /// `editor.autoIndentOnPasteWithinString`.
    pub auto_indent_on_paste_within_string: bool,
    /// `editor.trimAutoWhitespace`.
    pub trim_auto_whitespace: bool,
    /// Folding, wrapping, sticky scroll, rulers, cursor and highlight settings.
    pub display: crate::display_settings::DisplaySettings,
}

/// `editor.autoIndent` (WB 1.143.0 option 16 at 459952).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoIndentMode {
    None,
    Keep,
    Brackets,
    Advanced,
    Full,
}

/// `editor.semanticHighlighting.enabled`: `true`, `false`, or `"configuredByTheme"` (the
/// color theme's own `semanticHighlighting` flag decides).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticHighlighting {
    On,
    Off,
    ConfiguredByTheme,
}

impl SemanticHighlighting {
    /// Whether semantic tokens are asked for and painted, given the theme's flag.
    pub fn enabled(self, theme_default: bool) -> bool {
        match self {
            SemanticHighlighting::On => true,
            SemanticHighlighting::Off => false,
            SemanticHighlighting::ConfiguredByTheme => theme_default,
        }
    }
}

/// `editor.inlayHints.enabled`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlayHintsMode {
    On,
    OnUnlessPressed,
    OffUnlessPressed,
    Off,
}

/// `editor.inlayHints.*` (VS Code's `validate`: a boolean `enabled` is `on` or `off`, the
/// font size is clamped to 0..100 and the maximum length to 0 and up).
#[derive(Clone, Debug, PartialEq)]
pub struct InlayHintsSettings {
    pub enabled: InlayHintsMode,
    pub font_size: u32,
    pub font_family: String,
    pub padding: bool,
    pub maximum_length: u32,
}

/// `editor.codeLens`, `editor.codeLensFontFamily` and `editor.codeLensFontSize` (clamped to
/// 0..100; under 5 the lens font is 90% of the editor's).
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLensSettings {
    pub enabled: bool,
    pub font_family: String,
    pub font_size: u32,
}

/// `editor.lightbulb.enabled`: never, with the cursor on code (not between spaces), or
/// wherever code actions are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lightbulb {
    Off,
    OnCode,
    On,
}

/// `editor.parameterHints.*`.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterHintsSettings {
    /// `editor.parameterHints.enabled`: typing asks for them.
    pub enabled: bool,
    /// `editor.parameterHints.cycle`: going past the last signature wraps to the first.
    pub cycle: bool,
}

/// `editor.hover.*`.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverSettings {
    /// `editor.hover.enabled` is `on` (or `true`); `onKeyboardModifier` counts as off.
    pub enabled: bool,
    /// `editor.hover.delay`, in milliseconds.
    pub delay: u64,
    /// `editor.hover.sticky`: the pointer can move onto the hover.
    pub sticky: bool,
    /// `editor.hover.hidingDelay`, in milliseconds (with `sticky`).
    pub hiding_delay: u64,
    /// `editor.hover.above`: above the line when it fits.
    pub above: bool,
}

/// `editor.acceptSuggestionOnEnter`: Enter accepts the suggestion, never, or (`Smart`) only
/// when that changes the text of an automatic suggestion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcceptOnEnter {
    On,
    Smart,
    Off,
}

/// `editor.snippetSuggestions` (1.143.0 option 130).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnippetSuggestions {
    Top,
    Bottom,
    #[default]
    Inline,
    None,
}

/// IntelliSense: `editor.quickSuggestions` and the settings around the suggest widget.
#[derive(Clone, Debug, PartialEq)]
pub struct SuggestSettings {
    /// `editor.quickSuggestions` for code, comments and strings: suggestions show while
    /// typing there (`"on"` or `true`; `"inline"`, ghost text, counts as off).
    pub quick_other: bool,
    pub quick_comments: bool,
    pub quick_strings: bool,
    /// `editor.quickSuggestionsDelay`, in milliseconds.
    pub quick_delay: u64,
    /// `editor.suggestOnTriggerCharacters`.
    pub on_trigger_characters: bool,
    /// `editor.acceptSuggestionOnCommitCharacter`.
    pub accept_on_commit_character: bool,
    /// `editor.acceptSuggestionOnEnter`.
    pub accept_on_enter: AcceptOnEnter,
    /// `editor.suggest.insertMode` is `replace`.
    pub replace: bool,
    /// `editor.suggest.filterGraceful`.
    pub filter_graceful: bool,
    /// `editor.suggest.matchOnWordStartOnly`.
    pub match_on_word_start_only: bool,
    /// `editor.snippetSuggestions`.
    pub snippet_suggestions: SnippetSuggestions,
    /// `editor.suggest.showSnippets`.
    pub show_snippets: bool,
    /// `editor.suggest.snippetsPreventQuickSuggestions` (T17-03).
    pub snippets_prevent_quick_suggestions: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkbenchSettings {
    /// A theme id (`"Dark 2026"`, `"Default Dark Modern"`…).
    pub color_theme: String,
    /// `None` when the setting is `null` (no file icons).
    pub icon_theme: Option<String>,
    /// `workbench.editor.enablePreview`: a single click opens a replaceable preview tab.
    pub enable_preview: bool,
    /// `workbench.editor.restoreEditors`: a window's editors come back at launch.
    pub restore_editors: bool,
    /// `workbench.editor.restoreViewState` (scope 6: a language can turn it off): a file
    /// reopens with its cursor and scroll position.
    pub restore_view_state: bool,
    /// `workbench.commandPalette.history`: recently used commands kept (0 keeps none).
    pub command_palette_history: usize,
    /// `workbench.commandPalette.preserveInput`: the palette reopens with its last input.
    pub command_palette_preserve_input: bool,
    /// `workbench.tips.enabled`: the empty editor group shows its watermark.
    pub tips_enabled: bool,
}

/// `files.eol`.
pub type EolSetting = Eol;

/// `files.saveConflictResolution`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveConflictResolution {
    AskUser,
    OverwriteFileOnDisk,
}

/// `files.hotExit` (application scope).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotExit {
    Off,
    OnExit,
    OnExitAndWindowClose,
}

/// `editor.formatOnSaveMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatOnSaveMode {
    File,
    Modifications,
    ModificationsIfAvailable,
}

/// `workbench.startupEditor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupEditor {
    None,
    WelcomePage,
    Readme,
    NewUntitledFile,
    WelcomePageInEmptyWorkbench,
    Terminal,
    AgentSessionsWelcomePage,
}

/// `window.newWindowDimensions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewWindowDimensions {
    Default,
    Inherit,
    Offset,
    Maximized,
    Fullscreen,
}

/// `window.openFoldersInNewWindow` and `window.openFilesInNewWindow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnOffDefault {
    On,
    Off,
    Default,
}

/// `window.confirmBeforeClose`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmBeforeClose {
    Always,
    KeyboardOnly,
    Never,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FilesSettings {
    pub auto_save: AutoSave,
    pub auto_save_delay: u64,
    /// `files.autoSaveWorkspaceFilesOnly`: files outside the open folder are not auto saved.
    pub auto_save_workspace_files_only: bool,
    /// `files.autoSaveWhenNoErrors`: a file with error markers is not auto saved.
    pub auto_save_when_no_errors: bool,
    /// `files.refactoring.autoSave`: a rename or code action that changes several files
    /// saves them.
    pub refactoring_auto_save: bool,
    pub eol: Eol,
    /// Patterns, in no meaningful order.
    pub exclude: Vec<(String, ExcludeValue)>,
    /// `files.watcherExclude`: changes under these are not reported by the watcher.
    pub watcher_exclude: Vec<(String, ExcludeValue)>,
    /// `files.trimTrailingWhitespace` (scope 6).
    pub trim_trailing_whitespace: bool,
    /// `files.trimTrailingWhitespaceInRegexAndStrings` (scope 6).
    pub trim_trailing_whitespace_in_regex_and_strings: bool,
    /// `files.insertFinalNewline` (scope 6).
    pub insert_final_newline: bool,
    /// `files.trimFinalNewlines` (scope 6).
    pub trim_final_newlines: bool,
    /// `files.encoding` (scope 6): a key of `SUPPORTED_ENCODINGS`.
    pub encoding: String,
    /// `files.autoGuessEncoding` (scope 6).
    pub auto_guess_encoding: bool,
    /// `files.candidateGuessEncodings` (scope 6).
    pub candidate_guess_encodings: Vec<String>,
    /// `files.saveConflictResolution` (scope 6).
    pub save_conflict_resolution: SaveConflictResolution,
    /// `files.restoreUndoStack` (window scope: no language override).
    pub restore_undo_stack: bool,
    /// `files.participants.timeout`, ms (window scope).
    pub participants_timeout_ms: u64,
    /// `files.hotExit` (application scope: user and default layers only).
    pub hot_exit: HotExit,
    /// `files.defaultLanguage` (window scope); "" for none.
    pub default_language: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchSettings {
    pub exclude: Vec<(String, ExcludeValue)>,
    pub use_ignore_files: bool,
    /// `search.searchOnTypeDebouncePeriod`, milliseconds.
    pub search_on_type_debounce_period: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExplorerSettings {
    pub exclude_git_ignore: bool,
    pub auto_reveal: AutoReveal,
    /// `explorer.compactFolders`.
    pub compact_folders: bool,
    /// `explorer.sortOrder` (`default`, `mixed`, `filesFirst`, `type`, `modified`,
    /// `foldersNestsFiles`).
    pub sort_order: &'static str,
    /// `explorer.sortOrderLexicographicOptions` (`default`, `upper`, `lower`, `unicode`).
    pub sort_order_lexicographic_options: &'static str,
    pub sort_order_reverse: bool,
    pub confirm_delete: bool,
    pub confirm_drag_and_drop: bool,
    /// `explorer.copyPathSeparator` and `explorer.copyRelativePathSeparator`: `/`, `\` or
    /// `auto` (the platform's, `/` on macOS).
    pub copy_path_separator: &'static str,
    pub copy_relative_path_separator: &'static str,
    /// `explorer.decorations.colors` and `.badges`.
    pub decorations_colors: bool,
    pub decorations_badges: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiffEditorSettings {
    pub render_side_by_side: bool,
    pub ignore_trim_whitespace: bool,
}

/// The Git extension's commit settings.
#[derive(Clone, Debug, PartialEq)]
pub struct GitSettings {
    /// `git.enableSmartCommit`: with nothing staged, commit every change without asking.
    pub enable_smart_commit: bool,
    /// `git.suggestSmartCommit`: with nothing staged, ask; off, do nothing.
    pub suggest_smart_commit: bool,
    /// `git.promptToSaveFilesBeforeCommit`.
    pub prompt_to_save_files_before_commit: PromptToSave,
    /// `git.showReferenceDetails`: ref pickers show each commit's date, author and subject,
    /// and a branch's upstream counts.
    pub show_reference_details: bool,
}

/// `security.workspace.trust.startupPrompt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupPrompt {
    Always,
    Once,
    Never,
}

/// `security.workspace.trust.banner`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerMode {
    Always,
    UntilDismissed,
    Never,
}

/// `security.workspace.trust.untrustedFiles`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UntrustedFiles {
    Prompt,
    Open,
    NewWindow,
}

/// `window.restoreWindows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreWindows {
    Preserve,
    All,
    Folders,
    One,
    None,
}

impl RestoreWindows {
    /// The setting's enum member.
    pub fn as_str(self) -> &'static str {
        match self {
            RestoreWindows::Preserve => "preserve",
            RestoreWindows::All => "all",
            RestoreWindows::Folders => "folders",
            RestoreWindows::One => "one",
            RestoreWindows::None => "none",
        }
    }
}

/// `window.*` that notvscode reads: application scope, read from the default and user layers
/// only.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowSettings {
    pub restore_windows: RestoreWindows,
    pub restore_fullscreen: bool,
    pub new_window_dimensions: NewWindowDimensions,
    pub open_folders_in_new_window: OnOffDefault,
    pub open_files_in_new_window: OnOffDefault,
    pub confirm_before_close: ConfirmBeforeClose,
    /// `window.openWithoutArgumentsInNewWindow` is `on`.
    pub open_without_arguments_in_new_window: bool,
}

/// `security.workspace.trust.*`: application scope, so they are read from the default and
/// user layers only (see [`Settings::from_layers_scoped`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SecuritySettings {
    pub trust_enabled: bool,
    pub startup_prompt: StartupPrompt,
    pub banner: BannerMode,
    pub untrusted_files: UntrustedFiles,
    pub empty_window: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub editor: EditorSettings,
    pub workbench: WorkbenchSettings,
    pub files: FilesSettings,
    pub search: SearchSettings,
    pub explorer: ExplorerSettings,
    pub terminal: crate::terminal::TerminalSettings,
    pub diff_editor: DiffEditorSettings,
    pub git: GitSettings,
    pub security: SecuritySettings,
    pub window: WindowSettings,
    /// `editor.formatOnSaveMode` (scope 6).
    pub format_on_save_mode: FormatOnSaveMode,
    /// `workbench.startupEditor` (resource scope: no language override).
    pub startup_editor: StartupEditor,
    /// Values that had the wrong type or an unknown enum member and were replaced by the
    /// default.
    pub problems: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::from_layers(&[&Layer::defaults()], None)
    }
}

pub(crate) struct Reader<'a> {
    layers: &'a [&'a Layer],
    language: Option<&'a str>,
    problems: usize,
}

impl Reader<'_> {
    pub(crate) fn raw(&self, key: &str) -> Option<Value> {
        merged_value_for(self.layers, key, self.language)
    }

    /// The default, with the default `[language]` block applied.
    fn default_raw(&self, key: &str) -> Option<Value> {
        merged_value_for(&[Layer::defaults_static()], key, self.language)
    }

    fn default_num(&self, key: &str) -> f64 {
        self.default_raw(key)
            .and_then(|v| v.as_f64())
            .unwrap_or_default()
    }

    /// The merged value converted by `f`; on failure the default's, counted as a problem.
    pub(crate) fn get<T>(&mut self, key: &str, f: impl Fn(&Value) -> Option<T>) -> T {
        if let Some(v) = self.raw(key)
            && let Some(t) = f(&v)
        {
            return t;
        }
        if self.raw(key) != self.default_raw(key) {
            tracing::warn!(key, "setting has an invalid value; using the default");
            self.problems += 1;
        }
        self.default_raw(key)
            .as_ref()
            .and_then(f)
            .expect("every typed setting has a valid default")
    }

    pub(crate) fn bool(&mut self, key: &str) -> bool {
        self.get(key, Value::as_bool)
    }
    pub(crate) fn num(&mut self, key: &str) -> f64 {
        self.get(key, Value::as_f64)
    }
    /// VS Code `clampedInt` (`QG`, WB 403766): accepts numbers or numeric strings (`parseInt(v, 10)`),
    /// truncates floats, and clamps to `min..=max`; other values fall back to default and count a problem.
    pub(crate) fn clamped_int(&mut self, key: &str, min: i64, max: i64) -> i64 {
        let v = self.get(key, |v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => js_parse_int_10(s),
            _ => None,
        });
        (v.clamp(min as f64, max as f64) as i64).clamp(min, max)
    }
    pub(crate) fn string(&mut self, key: &str) -> String {
        self.get(key, |v| v.as_str().map(str::to_string))
    }
    pub(crate) fn one_of<T: Copy>(&mut self, key: &str, table: &[(&str, T)]) -> T {
        self.get(key, |v| {
            let s = v.as_str()?;
            table.iter().find(|(n, _)| *n == s).map(|(_, t)| *t)
        })
    }

    /// Run `f` with the `[language]` overrides off: for settings whose scope is not
    /// language-overridable.
    pub(crate) fn without_language<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.language.take();
        let value = f(self);
        self.language = saved;
        value
    }

    /// An array of strings: members of other types are dropped, counted as one problem.
    pub(crate) fn strings(&mut self, key: &str) -> Vec<String> {
        if let Some(Value::Array(items)) = self.raw(key) {
            let strings: Vec<String> = items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            if strings.len() != items.len() {
                tracing::warn!(key, "setting has non-string members; they are dropped");
                self.problems += 1;
            }
            return strings;
        }
        self.get(key, |v| {
            v.as_array().map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
        })
    }

    /// `files.encoding`: one of the bundle's `SUPPORTED_ENCODINGS` keys (the schema's enum).
    pub(crate) fn encoding(&mut self, key: &str) -> String {
        self.get(key, |v| {
            let s = v.as_str()?;
            // The default needs no look at the schema.
            (s == "utf8"
                || crate::schema::get(key)
                    .is_some_and(|spec| spec.enum_values.iter().any(|e| e == s)))
            .then(|| s.to_string())
        })
    }

    fn excludes(&mut self, key: &str) -> Vec<(String, ExcludeValue)> {
        self.get(key, |v| {
            let obj = v.as_object()?;
            Some(
                obj.iter()
                    .filter_map(|(glob, v)| {
                        let value = match v {
                            Value::Bool(b) => ExcludeValue::Enabled(*b),
                            Value::Object(o) => {
                                ExcludeValue::When(o.get("when")?.as_str()?.to_string())
                            }
                            _ => return None,
                        };
                        Some((glob.clone(), value))
                    })
                    .collect(),
            )
        })
    }
}

/// JS `parseInt(s, 10)`: skips leading whitespace, reads optional sign + maximal ASCII digits.
fn js_parse_int_10(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    let val: f64 = rest[..digits_len].parse().ok()?;
    Some(if neg { -val } else { val })
}

/// `editor.quickSuggestions` takes `true`/`false` for all three, or an object whose missing
/// members keep their defaults.
fn suggest_settings(r: &mut Reader) -> SuggestSettings {
    let quick = r.get("editor.quickSuggestions", |v| {
        let on = |v: &Value| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => match s.as_str() {
                "on" => Some(true),
                "inline" | "off" => Some(false),
                _ => None,
            },
            _ => None,
        };
        match v {
            Value::Bool(b) => Some([*b; 3]),
            Value::Object(o) => {
                let member = |k: &str, default: bool| o.get(k).map_or(Some(default), on);
                Some([
                    member("other", true)?,
                    member("comments", false)?,
                    member("strings", false)?,
                ])
            }
            _ => None,
        }
    });
    SuggestSettings {
        quick_other: quick[0],
        quick_comments: quick[1],
        quick_strings: quick[2],
        quick_delay: r
            .num("editor.quickSuggestionsDelay")
            .clamp(0.0, 1_073_741_824.0) as u64,
        on_trigger_characters: r.bool("editor.suggestOnTriggerCharacters"),
        accept_on_commit_character: r.bool("editor.acceptSuggestionOnCommitCharacter"),
        accept_on_enter: r.one_of(
            "editor.acceptSuggestionOnEnter",
            &[
                ("on", AcceptOnEnter::On),
                ("smart", AcceptOnEnter::Smart),
                ("off", AcceptOnEnter::Off),
            ],
        ),
        replace: r.one_of(
            "editor.suggest.insertMode",
            &[("insert", false), ("replace", true)],
        ),
        filter_graceful: r.bool("editor.suggest.filterGraceful"),
        match_on_word_start_only: r.bool("editor.suggest.matchOnWordStartOnly"),
        snippet_suggestions: r.one_of(
            "editor.snippetSuggestions",
            &[
                ("top", SnippetSuggestions::Top),
                ("bottom", SnippetSuggestions::Bottom),
                ("inline", SnippetSuggestions::Inline),
                ("none", SnippetSuggestions::None),
            ],
        ),
        show_snippets: r.bool("editor.suggest.showSnippets"),
        // T17-03 bundle quirk (`s2i`, WB 447267): a non-boolean value falls back to
        // `defaultValue.filterGraceful` (`true`), while the default itself is `false`.
        snippets_prevent_quick_suggestions: match r
            .raw("editor.suggest.snippetsPreventQuickSuggestions")
        {
            Some(Value::Bool(b)) => b,
            other => {
                if other != r.default_raw("editor.suggest.snippetsPreventQuickSuggestions") {
                    tracing::warn!(
                        key = "editor.suggest.snippetsPreventQuickSuggestions",
                        "setting has an invalid value; using filterGraceful default (true)"
                    );
                    r.problems += 1;
                    true
                } else {
                    false
                }
            }
        },
    }
}

fn security_settings(r: &mut Reader) -> SecuritySettings {
    SecuritySettings {
        trust_enabled: r.bool("security.workspace.trust.enabled"),
        startup_prompt: r.one_of(
            "security.workspace.trust.startupPrompt",
            &[
                ("always", StartupPrompt::Always),
                ("once", StartupPrompt::Once),
                ("never", StartupPrompt::Never),
            ],
        ),
        banner: r.one_of(
            "security.workspace.trust.banner",
            &[
                ("always", BannerMode::Always),
                ("untilDismissed", BannerMode::UntilDismissed),
                ("never", BannerMode::Never),
            ],
        ),
        untrusted_files: r.one_of(
            "security.workspace.trust.untrustedFiles",
            &[
                ("prompt", UntrustedFiles::Prompt),
                ("open", UntrustedFiles::Open),
                ("newWindow", UntrustedFiles::NewWindow),
            ],
        ),
        empty_window: r.bool("security.workspace.trust.emptyWindow"),
    }
}

fn window_settings(r: &mut Reader) -> WindowSettings {
    WindowSettings {
        restore_windows: r.one_of(
            "window.restoreWindows",
            &[
                ("preserve", RestoreWindows::Preserve),
                ("all", RestoreWindows::All),
                ("folders", RestoreWindows::Folders),
                ("one", RestoreWindows::One),
                ("none", RestoreWindows::None),
            ],
        ),
        restore_fullscreen: r.bool("window.restoreFullscreen"),
        new_window_dimensions: r.one_of(
            "window.newWindowDimensions",
            &[
                ("default", NewWindowDimensions::Default),
                ("inherit", NewWindowDimensions::Inherit),
                ("offset", NewWindowDimensions::Offset),
                ("maximized", NewWindowDimensions::Maximized),
                ("fullscreen", NewWindowDimensions::Fullscreen),
            ],
        ),
        open_folders_in_new_window: r.one_of("window.openFoldersInNewWindow", ON_OFF_DEFAULT),
        open_files_in_new_window: r.one_of("window.openFilesInNewWindow", ON_OFF_DEFAULT),
        confirm_before_close: r.one_of(
            "window.confirmBeforeClose",
            &[
                ("always", ConfirmBeforeClose::Always),
                ("keyboardOnly", ConfirmBeforeClose::KeyboardOnly),
                ("never", ConfirmBeforeClose::Never),
            ],
        ),
        open_without_arguments_in_new_window: r.one_of(
            "window.openWithoutArgumentsInNewWindow",
            &[("on", true), ("off", false)],
        ),
    }
}

const ON_OFF_DEFAULT: &[(&str, OnOffDefault)] = &[
    ("on", OnOffDefault::On),
    ("off", OnOffDefault::Off),
    ("default", OnOffDefault::Default),
];

fn hover_settings(r: &mut Reader) -> HoverSettings {
    let millis = |r: &mut Reader, key: &str| r.num(key).clamp(0.0, 1_073_741_824.0) as u64;
    HoverSettings {
        enabled: r.get("editor.hover.enabled", |v| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => match s.as_str() {
                "on" => Some(true),
                "off" | "onKeyboardModifier" => Some(false),
                _ => None,
            },
            _ => None,
        }),
        delay: millis(r, "editor.hover.delay"),
        sticky: r.bool("editor.hover.sticky"),
        hiding_delay: millis(r, "editor.hover.hidingDelay"),
        above: r.bool("editor.hover.above"),
    }
}

thread_local! {
    static SCOPED_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many typed [`Settings`] this thread has built from layers (each reads every key). For
/// tests that bound the work of an interaction.
#[doc(hidden)]
pub fn scoped_builds() -> u64 {
    SCOPED_BUILDS.with(|n| n.get())
}

impl Settings {
    /// Typed settings from `layers` (lowest precedence first), with every layer's
    /// `[language]` overrides on top when `language` is given.
    pub fn from_layers(layers: &[&Layer], language: Option<&str>) -> Settings {
        Self::from_layers_scoped(layers, language, layers)
    }

    /// As [`Settings::from_layers`], but the application-scope settings
    /// (`security.workspace.trust.*`) come from `application_layers` only, so a workspace layer
    /// can never widen its own permissions even if its filter were bypassed.
    pub(crate) fn from_layers_scoped(
        layers: &[&Layer],
        language: Option<&str>,
        application_layers: &[&Layer],
    ) -> Settings {
        SCOPED_BUILDS.with(|n| n.set(n.get() + 1));
        let mut app = Reader {
            layers: application_layers,
            language: None,
            problems: 0,
        };
        let security = security_settings(&mut app);
        let window = window_settings(&mut app);
        let hot_exit = app.one_of(
            "files.hotExit",
            &[
                ("off", HotExit::Off),
                ("onExit", HotExit::OnExit),
                ("onExitAndWindowClose", HotExit::OnExitAndWindowClose),
            ],
        );
        let mut r = Reader {
            layers,
            language,
            problems: 0,
        };
        // VS Code `EditorFontSize.validate`: 0 means the default size.
        let font_size = match r.num("editor.fontSize") as f32 {
            0.0 => r.default_num("editor.fontSize") as f32,
            size => size.clamp(6.0, 100.0),
        };
        let raw_line_height = (r.num("editor.lineHeight") as f32).clamp(0.0, 150.0);
        let line_height = if raw_line_height == 0.0 {
            GOLDEN_LINE_HEIGHT_RATIO * font_size
        } else if raw_line_height < MINIMUM_LINE_HEIGHT {
            raw_line_height * font_size
        } else {
            raw_line_height
        }
        .round()
        .max(MINIMUM_LINE_HEIGHT);
        let editor = EditorSettings {
            font_family: r.string("editor.fontFamily"),
            font_size,
            line_height,
            tab_size: (r.num("editor.tabSize").floor() as i64).clamp(1, 100) as u32,
            insert_spaces: r.bool("editor.insertSpaces"),
            detect_indentation: r.bool("editor.detectIndentation"),
            word_wrap: r.one_of(
                "editor.wordWrap",
                &[
                    ("off", WordWrap::Off),
                    ("on", WordWrap::On),
                    ("wordWrapColumn", WordWrap::WordWrapColumn),
                    ("bounded", WordWrap::Bounded),
                ],
            ),
            word_wrap_column: (r.num("editor.wordWrapColumn").floor() as i64).clamp(1, 1 << 30)
                as u32,
            minimap: MinimapSettings {
                enabled: r.bool("editor.minimap.enabled"),
                render_characters: r.bool("editor.minimap.renderCharacters"),
                max_column: (r.num("editor.minimap.maxColumn").floor() as i64).clamp(1, 10_000)
                    as u32,
                scale: (r.num("editor.minimap.scale").round() as i64).clamp(1, 3) as u32,
                show_slider_always: r.one_of(
                    "editor.minimap.showSlider",
                    &[("always", true), ("mouseover", false)],
                ),
            },
            bracket_pair_colorization: BracketPairColorization {
                enabled: r.bool("editor.bracketPairColorization.enabled"),
                independent_color_pool_per_bracket_type: r
                    .bool("editor.bracketPairColorization.independentColorPoolPerBracketType"),
            },
            guides: GuideSettings {
                indentation: r.bool("editor.guides.indentation"),
                highlight_active_indentation: r.get(
                    "editor.guides.highlightActiveIndentation",
                    |v| match v {
                        Value::Bool(b) => Some(*b),
                        Value::String(s) if s == "always" => Some(true),
                        _ => None,
                    },
                ),
            },
            render_whitespace: r.one_of(
                "editor.renderWhitespace",
                &[
                    ("none", RenderWhitespace::None),
                    ("boundary", RenderWhitespace::Boundary),
                    ("selection", RenderWhitespace::Selection),
                    ("trailing", RenderWhitespace::Trailing),
                    ("all", RenderWhitespace::All),
                ],
            ),
            cursor_blinking: r.one_of(
                "editor.cursorBlinking",
                &[
                    ("blink", CursorBlinking::Blink),
                    ("smooth", CursorBlinking::Smooth),
                    ("phase", CursorBlinking::Phase),
                    ("expand", CursorBlinking::Expand),
                    ("solid", CursorBlinking::Solid),
                ],
            ),
            format_on_save: r.bool("editor.formatOnSave"),
            format_on_type: r.bool("editor.formatOnType"),
            format_on_paste: r.bool("editor.formatOnPaste"),
            suggest: suggest_settings(&mut r),
            hover: hover_settings(&mut r),
            parameter_hints: ParameterHintsSettings {
                enabled: r.bool("editor.parameterHints.enabled"),
                cycle: r.bool("editor.parameterHints.cycle"),
            },
            lightbulb: r.one_of(
                "editor.lightbulb.enabled",
                &[
                    ("off", Lightbulb::Off),
                    ("onCode", Lightbulb::OnCode),
                    ("on", Lightbulb::On),
                ],
            ),
            code_action_headers: r.bool("editor.codeActionWidget.showHeaders"),
            occurrences_highlight: r.one_of(
                "editor.occurrencesHighlight",
                &[("off", false), ("singleFile", true), ("multiFile", true)],
            ),
            // Its schema's range.
            occurrences_highlight_delay: r
                .num("editor.occurrencesHighlightDelay")
                .clamp(0.0, 2000.0) as u64,
            semantic_highlighting: r.get("editor.semanticHighlighting.enabled", |v| match v {
                Value::Bool(true) => Some(SemanticHighlighting::On),
                Value::Bool(false) => Some(SemanticHighlighting::Off),
                Value::String(s) if s == "configuredByTheme" => {
                    Some(SemanticHighlighting::ConfiguredByTheme)
                }
                _ => None,
            }),
            inlay_hints: InlayHintsSettings {
                enabled: r.get("editor.inlayHints.enabled", |v| match v {
                    Value::Bool(true) => Some(InlayHintsMode::On),
                    Value::Bool(false) => Some(InlayHintsMode::Off),
                    Value::String(s) => match s.as_str() {
                        "on" => Some(InlayHintsMode::On),
                        "onUnlessPressed" => Some(InlayHintsMode::OnUnlessPressed),
                        "offUnlessPressed" => Some(InlayHintsMode::OffUnlessPressed),
                        "off" => Some(InlayHintsMode::Off),
                        _ => None,
                    },
                    _ => None,
                }),
                font_size: r.num("editor.inlayHints.fontSize").clamp(0.0, 100.0) as u32,
                font_family: r.string("editor.inlayHints.fontFamily"),
                padding: r.bool("editor.inlayHints.padding"),
                maximum_length: r.num("editor.inlayHints.maximumLength").max(0.0) as u32,
            },
            code_lens: CodeLensSettings {
                enabled: r.bool("editor.codeLens"),
                font_family: r.string("editor.codeLensFontFamily"),
                font_size: r.num("editor.codeLensFontSize").clamp(0.0, 100.0) as u32,
            },
            links: r.bool("editor.links"),
            comments: CommentsSettings {
                insert_space: r.bool("editor.comments.insertSpace"),
                ignore_empty_lines: r.bool("editor.comments.ignoreEmptyLines"),
            },
            column_selection: r.bool("editor.columnSelection"),
            drag_and_drop: r.bool("editor.dragAndDrop"),
            smart_select: SmartSelectSettings {
                select_leading_and_trailing_whitespace: r
                    .bool("editor.smartSelect.selectLeadingAndTrailingWhitespace"),
                select_subwords: r.bool("editor.smartSelect.selectSubwords"),
            },
            multi_cursor_limit: r.clamped_int("editor.multiCursorLimit", 1, 100_000) as usize,
            auto_indent: r.one_of(
                "editor.autoIndent",
                &[
                    ("none", AutoIndentMode::None),
                    ("keep", AutoIndentMode::Keep),
                    ("brackets", AutoIndentMode::Brackets),
                    ("advanced", AutoIndentMode::Advanced),
                    ("full", AutoIndentMode::Full),
                ],
            ),
            auto_indent_on_paste: r.bool("editor.autoIndentOnPaste"),
            auto_indent_on_paste_within_string: r.bool("editor.autoIndentOnPasteWithinString"),
            trim_auto_whitespace: r.bool("editor.trimAutoWhitespace"),
            display: crate::display_settings::read(&mut r),
        };
        let workbench = WorkbenchSettings {
            color_theme: r.string("workbench.colorTheme"),
            icon_theme: match r.raw("workbench.iconTheme") {
                Some(Value::Null) => None,
                _ => Some(r.string("workbench.iconTheme")),
            },
            enable_preview: r.bool("workbench.editor.enablePreview"),
            restore_editors: r.bool("workbench.editor.restoreEditors"),
            restore_view_state: r.bool("workbench.editor.restoreViewState"),
            // VS Code: a number, whatever it is (`minimum: 0` only flags the value).
            command_palette_history: r.num("workbench.commandPalette.history").max(0.0) as usize,
            command_palette_preserve_input: r.bool("workbench.commandPalette.preserveInput"),
            tips_enabled: r.bool("workbench.tips.enabled"),
        };
        let files = FilesSettings {
            auto_save: r.one_of(
                "files.autoSave",
                &[
                    ("off", AutoSave::Off),
                    ("afterDelay", AutoSave::AfterDelay),
                    ("onFocusChange", AutoSave::OnFocusChange),
                    ("onWindowChange", AutoSave::OnWindowChange),
                ],
            ),
            auto_save_delay: r.num("files.autoSaveDelay").max(0.0) as u64,
            auto_save_workspace_files_only: r.bool("files.autoSaveWorkspaceFilesOnly"),
            auto_save_when_no_errors: r.bool("files.autoSaveWhenNoErrors"),
            refactoring_auto_save: r.bool("files.refactoring.autoSave"),
            eol: r.one_of(
                "files.eol",
                &[("\n", Eol::Lf), ("\r\n", Eol::CrLf), ("auto", Eol::Auto)],
            ),
            exclude: r.excludes("files.exclude"),
            watcher_exclude: r.excludes("files.watcherExclude"),
            trim_trailing_whitespace: r.bool("files.trimTrailingWhitespace"),
            trim_trailing_whitespace_in_regex_and_strings: r
                .bool("files.trimTrailingWhitespaceInRegexAndStrings"),
            insert_final_newline: r.bool("files.insertFinalNewline"),
            trim_final_newlines: r.bool("files.trimFinalNewlines"),
            encoding: r.encoding("files.encoding"),
            auto_guess_encoding: r.bool("files.autoGuessEncoding"),
            candidate_guess_encodings: r.strings("files.candidateGuessEncodings"),
            save_conflict_resolution: r.one_of(
                "files.saveConflictResolution",
                &[
                    ("askUser", SaveConflictResolution::AskUser),
                    (
                        "overwriteFileOnDisk",
                        SaveConflictResolution::OverwriteFileOnDisk,
                    ),
                ],
            ),
            // The window-scope keys are not language-overridable (their bundle scope is 4).
            restore_undo_stack: r.without_language(|r| r.bool("files.restoreUndoStack")),
            participants_timeout_ms: r
                .without_language(|r| r.num("files.participants.timeout"))
                .max(0.0) as u64,
            hot_exit,
            default_language: r.without_language(|r| r.string("files.defaultLanguage")),
        };
        let format_on_save_mode = r.one_of(
            "editor.formatOnSaveMode",
            &[
                ("file", FormatOnSaveMode::File),
                ("modifications", FormatOnSaveMode::Modifications),
                (
                    "modificationsIfAvailable",
                    FormatOnSaveMode::ModificationsIfAvailable,
                ),
            ],
        );
        let startup_editor = r.without_language(|r| {
            r.one_of(
                "workbench.startupEditor",
                &[
                    ("none", StartupEditor::None),
                    ("welcomePage", StartupEditor::WelcomePage),
                    ("readme", StartupEditor::Readme),
                    ("newUntitledFile", StartupEditor::NewUntitledFile),
                    (
                        "welcomePageInEmptyWorkbench",
                        StartupEditor::WelcomePageInEmptyWorkbench,
                    ),
                    ("terminal", StartupEditor::Terminal),
                    (
                        "agentSessionsWelcomePage",
                        StartupEditor::AgentSessionsWelcomePage,
                    ),
                ],
            )
        });
        let search = SearchSettings {
            exclude: r.excludes("search.exclude"),
            use_ignore_files: r.bool("search.useIgnoreFiles"),
            search_on_type_debounce_period: r.num("search.searchOnTypeDebouncePeriod").max(0.0)
                as u64,
        };
        let explorer = ExplorerSettings {
            exclude_git_ignore: r.bool("explorer.excludeGitIgnore"),
            auto_reveal: r.get("explorer.autoReveal", |v| match v {
                Value::Bool(true) => Some(AutoReveal::On),
                Value::Bool(false) => Some(AutoReveal::Off),
                Value::String(s) if s == "focusNoScroll" => Some(AutoReveal::FocusNoScroll),
                _ => None,
            }),
            compact_folders: r.bool("explorer.compactFolders"),
            sort_order: r.one_of(
                "explorer.sortOrder",
                &[
                    ("default", "default"),
                    ("mixed", "mixed"),
                    ("filesFirst", "filesFirst"),
                    ("type", "type"),
                    ("modified", "modified"),
                    ("foldersNestsFiles", "foldersNestsFiles"),
                ],
            ),
            sort_order_lexicographic_options: r.one_of(
                "explorer.sortOrderLexicographicOptions",
                &[
                    ("default", "default"),
                    ("upper", "upper"),
                    ("lower", "lower"),
                    ("unicode", "unicode"),
                ],
            ),
            sort_order_reverse: r.bool("explorer.sortOrderReverse"),
            confirm_delete: r.bool("explorer.confirmDelete"),
            confirm_drag_and_drop: r.bool("explorer.confirmDragAndDrop"),
            copy_path_separator: r.one_of(
                "explorer.copyPathSeparator",
                &[("/", "/"), ("\\", "\\"), ("auto", "auto")],
            ),
            copy_relative_path_separator: r.one_of(
                "explorer.copyRelativePathSeparator",
                &[("/", "/"), ("\\", "\\"), ("auto", "auto")],
            ),
            decorations_colors: r.bool("explorer.decorations.colors"),
            decorations_badges: r.bool("explorer.decorations.badges"),
        };
        let terminal = crate::terminal::read(&mut r);
        let diff_editor = DiffEditorSettings {
            render_side_by_side: r.bool("diffEditor.renderSideBySide"),
            ignore_trim_whitespace: r.bool("diffEditor.ignoreTrimWhitespace"),
        };
        let git = GitSettings {
            enable_smart_commit: r.bool("git.enableSmartCommit"),
            suggest_smart_commit: r.bool("git.suggestSmartCommit"),
            prompt_to_save_files_before_commit: r.one_of(
                "git.promptToSaveFilesBeforeCommit",
                &[
                    ("always", PromptToSave::Always),
                    ("staged", PromptToSave::Staged),
                    ("never", PromptToSave::Never),
                ],
            ),
            show_reference_details: r.bool("git.showReferenceDetails"),
        };
        Settings {
            editor,
            workbench,
            files,
            search,
            explorer,
            terminal,
            diff_editor,
            git,
            security,
            window,
            format_on_save_mode,
            startup_editor,
            problems: r.problems + app.problems,
        }
    }
}
