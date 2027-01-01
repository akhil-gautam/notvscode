use crate::syntax_slot::SyntaxSlot;
use crate::{
    commands::{CommandKind, find_command},
    language_config::{BracketConfig, PLAIN_TEXT_BRACKETS, bracket_config},
};
use nv_command::Args;
use nv_display::{DisplayMap, DisplayPoint, MAX_TAB_SIZE};
use nv_syntax::{HighlightId, Language, SyntaxState};
use nv_text::{
    Assoc, Bias, Buffer, Change, ChangeSet, LineEnding, Op, ReaderId, Rope, SelRange, Selections,
    SharedBuffer, TextEdit, TextError, UndoGroup,
};
use std::{
    cell::{Ref, RefMut},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// VS Code's `editor.wordSeparators` default.
pub const DEFAULT_WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";
/// VS Code keeps this many cursor states for `cursorUndo`.
const CURSOR_HISTORY_LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorOptions {
    pub tab_size: u32,
    /// `editor.indentSize`: the columns one indent moves by (Tab, indent and outdent lines,
    /// indent guides). `None` follows `tab_size`.
    pub indent_size: Option<u32>,
    pub insert_spaces: bool,
    pub auto_closing_brackets: bool,
    pub word_separators: String,
    pub read_only: bool,
    /// `editor.scrollBeyondLastLine`: the last line can scroll up to the top of the viewport.
    pub scroll_beyond_last_line: bool,
    /// `editor.largeFileOptimizations`: a file over 20 MiB or 300 000 lines turns the display
    /// features off (see [`crate::large_file`]).
    pub large_file_optimizations: bool,
    /// UTF-16 units above which the text is too large for a heap operation (the bundle's
    /// 256 MiB; only tests change it).
    #[doc(hidden)]
    pub heap_operation_threshold: usize,
    /// `editor.comments.insertSpace`: a space follows an inserted comment token.
    pub comments_insert_space: bool,
    /// `editor.comments.ignoreEmptyLines`: toggling line comments skips blank lines.
    pub comments_ignore_empty_lines: bool,
    /// `files.trimTrailingWhitespaceInRegexAndStrings` (language-overridden): Trim Trailing
    /// Whitespace also trims whitespace that ends a line inside a string or regex.
    pub trim_in_regex_and_strings: bool,
    /// `editor.columnSelection`.
    pub column_selection: bool,
    /// `editor.multiCursorLimit`.
    pub multi_cursor_limit: usize,
    /// `editor.dragAndDrop`.
    pub drag_and_drop: bool,
    /// `editor.autoIndent`.
    pub auto_indent: crate::AutoIndent,
    /// `editor.autoIndentOnPaste`.
    pub auto_indent_on_paste: bool,
    /// `editor.autoIndentOnPasteWithinString`.
    pub auto_indent_on_paste_within_string: bool,
    /// `editor.trimAutoWhitespace`.
    pub trim_auto_whitespace: bool,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            tab_size: 4,
            indent_size: None,
            insert_spaces: true,
            auto_closing_brackets: true,
            word_separators: DEFAULT_WORD_SEPARATORS.to_string(),
            read_only: false,
            scroll_beyond_last_line: true,
            large_file_optimizations: true,
            heap_operation_threshold: crate::large_file::LARGE_FILE_HEAP_OPERATION_THRESHOLD,
            comments_insert_space: true,
            comments_ignore_empty_lines: true,
            trim_in_regex_and_strings: true,
            column_selection: false,
            multi_cursor_limit: 10_000,
            drag_and_drop: true,
            auto_indent: crate::AutoIndent::Full,
            auto_indent_on_paste: false,
            auto_indent_on_paste_within_string: true,
            trim_auto_whitespace: true,
        }
    }
}

/// What the editor needs to know about its language (status bar, `editorLangId`, comments,
/// auto-closing pairs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub line_comment: Option<&'static str>,
    pub brackets: &'static BracketConfig,
    /// The language's `blockComment` tokens.
    pub block_comment: Option<(&'static str, &'static str)>,
}

pub const PLAIN_TEXT: LanguageInfo = LanguageInfo {
    id: "plaintext",
    name: "Plain Text",
    line_comment: None,
    brackets: &PLAIN_TEXT_BRACKETS,
    block_comment: None,
};

/// Token class at an offset, mirroring VS Code `StandardTokenType` (Other=0, Comment=1,
/// String=2, RegEx=3) for electric characters (T22-04) and paste-within-string (`vwr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Other,
    Comment,
    String,
    Regex,
}

/// Whether an offset sits inside a string or a comment (VS Code's `notIn` token types).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TokenContext {
    pub in_string: bool,
    pub in_comment: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum EditorError {
    #[error(transparent)]
    Text(#[from] TextError),
    #[error("bad arguments for {command}: {reason}")]
    BadArgs {
        command: &'static str,
        reason: &'static str,
    },
}

/// Cmd+D session (VS Code `MultiCursorSession`): what is searched and how. It ends when the
/// selections change any other way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindSession {
    pub search: String,
    pub whole_word: bool,
    pub match_case: bool,
    /// The word under a lone cursor, which the first Cmd+D selects.
    pub current_match: Option<Range<usize>>,
    /// The match added last; the next search starts at its end.
    pub last: Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Drag {
    pub kind: crate::ClickKind,
    /// The unit the selection grows from (VS Code's `selectionStart`).
    pub origin: Range<usize>,
    /// The selection being dragged: the primary, or the cursor an alt-click added.
    pub dragged: Range<usize>,
}

/// What `cursorUndo` / `cursorRedo` restore (VS Code keeps the scroll position too).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CursorState {
    pub selections: Selections,
    pub scroll_row: f32,
}

fn language_info(language: Option<&Language>) -> LanguageInfo {
    language
        .map(|l| LanguageInfo {
            id: l.config.id,
            name: l.config.name,
            line_comment: l.config.line_comment,
            brackets: bracket_config(l.config.id),
            block_comment: l.config.block_comment,
        })
        .unwrap_or(PLAIN_TEXT)
}

/// An outline [`Editor::document_symbols`] built.
struct BuiltSymbols {
    /// The buffer version it was built for.
    version: u64,
    /// False once a newer tree arrived.
    current: bool,
    /// There was a tree to build it from: a big file has none until its first parse is done.
    parsed: bool,
    build: u64,
    list: Vec<nv_syntax::Symbol>,
}

/// A number no other outline of any editor has: a reloaded file gets a new editor, whose outline
/// must not pass for the last one's. Starts at 1.
fn next_symbols_build() -> u64 {
    static BUILDS: AtomicU64 = AtomicU64::new(1);
    BUILDS.fetch_add(1, Ordering::Relaxed)
}

/// An outline being built on another thread, and what it is built from.
struct PendingSymbols {
    version: u64,
    generation: u64,
    job: nv_syntax::OutlineJob,
}

pub struct Editor {
    /// The text, shared with the sibling editors of the same file (one per group).
    shared: SharedBuffer,
    /// This editor's cursor in the shared buffer's change log.
    reader: ReaderId,
    pub(crate) selections: Selections,
    pub options: EditorOptions,
    pub(crate) display_map: DisplayMap,
    pub(crate) syntax: SyntaxSlot,
    /// The syntax state's [`SyntaxState::generation`] this editor last reacted to.
    pub(crate) syntax_seen: u64,
    /// The language syntax is built from (kept while a large file holds `syntax` back).
    pub(crate) grammar: Option<Arc<Language>>,
    /// Too large for tokenization: decided when the editor is made (see [`crate::large_file`]).
    pub(crate) large_file: bool,
    /// Too large for a heap operation: fixed with `large_file` (`_isTooLargeForHeapOperation`).
    pub(crate) heap_large: bool,
    /// The wrapping the view asked for while the file is large, applied if it stops being.
    pub(crate) wrap_request: Option<nv_display::WrapSpec>,
    pub(crate) language: LanguageInfo,
    scroll_row: f32,
    /// A reveal made before the first layout wrapped the text: redone when the wrap arrives
    /// (the offset, and whether it centres even if it is on screen). Any scroll cancels it.
    pub(crate) pending_reveal: Option<(usize, bool)>,
    /// A top set before the first layout wrapped the text: placed exactly when the wrap
    /// arrives (a row start that is not the line's start does not exist before it).
    pub(crate) pending_top: Option<crate::ViewTop>,
    viewport_rows: u32,
    /// The viewport's height in rows, fractional (`viewport_rows` is its floor).
    pub(crate) viewport_extent: f32,
    pub(crate) cursor_history: Vec<CursorState>,
    pub(crate) cursor_redo: Vec<CursorState>,
    /// Offsets of closing chars the editor auto-inserted (for overtype and pair delete).
    pub(crate) autoclosed: Vec<usize>,
    /// Rows carrying auto-inserted whitespace from the last Enter / insertLine* edit, trimmed
    /// on the next edit that leaves them untouched (`_trimAutoWhitespaceLines`, WB 1627743).
    pub(crate) auto_whitespace_lines: Vec<usize>,
    pub(crate) find_session: Option<FindSession>,
    pub(crate) drag: Option<Drag>,
    /// The unit of the last plain click and the selections it (and its drag) produced; a
    /// shift-click extends from that unit while the selections are unchanged.
    pub(crate) selection_start: Option<(Range<usize>, Selections)>,
    /// An IME composition is in progress: its updates and its commit join one undo step.
    pub(crate) composing: bool,
    /// Whole-text scans for unmatched closing brackets (tests check they stay bounded).
    pub(crate) bracket_scans: usize,
    /// Bracket pair colourization: the language's brackets and the stacks at checkpoints.
    pub(crate) brackets: crate::brackets::BracketCache,
    /// The last matching-bracket and selection highlight lists.
    pub(crate) highlight_cache: crate::highlights::HighlightCache,
    pub(crate) find: crate::find::FindModel,
    /// Document symbols and what they were computed for.
    symbols: Option<BuiltSymbols>,
    outline_job: Option<PendingSymbols>,
    /// The edits since the last [`Editor::take_changes`], when someone keeps a copy of the
    /// text in step (a language server).
    tracked: Option<Vec<ChangeSet>>,
    /// Where the last paste put its text (see [`Editor::take_pasted`]).
    pub(crate) pasted: Option<Range<usize>>,
    /// Semantic tokens and diagnostic decorations of the document, shared with its
    /// splits and mapped once per edit.
    pub(crate) marks: crate::marks_slot::MarksSlot,
    pub(crate) diagnostic_checks: std::cell::Cell<u64>,
    pub(crate) decoration_checks: std::cell::Cell<u64>,
    pub(crate) overview_cursor_sorts: std::cell::Cell<u64>,
    pub(crate) local_marks_maps: u64,
    pub(crate) zones: Vec<crate::zones::Zone>,
    pub(crate) next_zone: u64,
    /// Bumped by every change to the zones or what moves them (an edit).
    pub(crate) zone_rev: u64,
    pub(crate) zone_index: std::cell::RefCell<Option<crate::zones::ZoneIndex>>,
    pub(crate) zone_index_builds: std::cell::Cell<u64>,
    /// Injected text, ordered by (offset, side, owner), and the same without owners for the
    /// display layer.
    /// Every injection, ordered by (offset, side, owner, insertion order): the one store the
    /// display reads.
    pub(crate) injections: Vec<nv_display::Injection>,
    /// The owner of each item of `injections`.
    pub(crate) injection_owners: Vec<crate::InjectOwner>,
    /// The fold placeholder's text, one allocation for every collapsed region.
    pub(crate) fold_placeholder: std::sync::Arc<str>,
    /// How many times a display change went through `rewrap_keeping_top` (tests count it).
    pub(crate) rewraps: std::cell::Cell<u64>,
    /// How many times [`Editor::zones`] built the zone layout (tests count it).
    pub(crate) zone_layouts: std::cell::Cell<u64>,
    /// How many `ZoneLayout`s were made, whole layouts and ranges alike (tests count it).
    pub(crate) zones_laid: std::cell::Cell<u64>,
    /// How many times the fold placeholders were rebuilt from the regions (tests count it).
    pub(crate) placeholder_builds: u64,
    pub(crate) injection_generation: u64,
    /// Code folding: the regions, the settings that shape them, the language server's
    /// ranges when there are any, the buffer rows before the last change and how often the
    /// provider has run.
    pub(crate) folding: crate::folding::FoldingModel,
    pub(crate) fold_options: crate::folding::FoldingOptions,
    pub(crate) provider_ranges: Option<(u64, Vec<crate::folding::FoldRange>)>,
    pub(crate) known_rows: u32,
    /// Sticky scroll's scope trees, one per model kind, and how often one was built.
    pub(crate) sticky_models: Vec<(
        nv_settings::StickyModel,
        u64,
        std::sync::Arc<Vec<crate::sticky::StickyNode>>,
    )>,
    pub(crate) sticky_builds: u64,
    /// Bumped whenever the scope trees are dropped (a new syntax tree, a fold change).
    pub(crate) sticky_epoch: u64,
    /// Rows a newline inserted after a visible row put inside a collapsed region: they show
    /// until the next refresh or fold operation sets the hidden rows from the model.
    pub(crate) fold_exposed: Vec<std::ops::Range<u32>>,
    pub(crate) folding_refreshes: u64,
    /// `editor.action.toggleWordWrap`: this document's own wrap state, over the setting.
    pub(crate) word_wrap_override: Option<bool>,
    /// Whether `editor.wordWrap` asks for wrapping (the view keeps it current), the state
    /// the toggle flips when there is no override.
    pub(crate) word_wrap_setting: bool,
    /// Snippet mode, while a snippet's placeholders are being filled in.
    pub(crate) snippet: Option<crate::snippet_session::SnippetSession>,
    /// Column selection state (kept while version and selections still match).
    pub(crate) column_select: Option<crate::column_select::ColumnSelectState>,
    /// Selection anchor byte offset (7A-2 Task 18), mapped through edits via `Assoc::After` (T18-07).
    pub(crate) selection_anchor: Option<usize>,
}

impl Editor {
    pub fn new(buffer: Buffer, language: Option<Arc<Language>>, options: EditorOptions) -> Self {
        Self::from_shared(SharedBuffer::new(buffer), language, options)
    }

    /// An editor on text other editors may share: a cursor at 0, no history of its own.
    pub fn from_shared(
        shared: SharedBuffer,
        language: Option<Arc<Language>>,
        options: EditorOptions,
    ) -> Self {
        Self::build(shared, language, options, None, None, None)
    }

    /// For a streamed open's head: `large_file` and `heap_large` are decided from the
    /// FILE's size before any syntax tree is built, and stay fixed for the model.
    pub fn new_streamed_large(
        buffer: Buffer,
        language: Option<Arc<Language>>,
        options: EditorOptions,
        large_file: bool,
        heap_large: bool,
    ) -> Self {
        Self::build(
            SharedBuffer::new(buffer),
            language,
            options,
            None,
            None,
            Some((large_file, heap_large)),
        )
    }

    /// `syntax` and `marks` are the document's state when an editor of it exists: they are
    /// shared, not rebuilt.
    fn build(
        shared: SharedBuffer,
        language: Option<Arc<Language>>,
        options: EditorOptions,
        syntax: Option<SyntaxSlot>,
        marks: Option<crate::marks_slot::MarksSlot>,
        large_override: Option<(bool, bool)>,
    ) -> Self {
        let info = language_info(language.as_deref());
        // VS Code's `editor.tabSize` schema: minimum 1, maximum 100.
        let options = EditorOptions {
            tab_size: options.tab_size.clamp(1, MAX_TAB_SIZE),
            ..options
        };
        let (large_file, heap_large) = match large_override {
            Some(decided) => decided,
            None => {
                let buffer = shared.borrow();
                (
                    crate::large_file::too_large_for_tokenization(
                        options.large_file_optimizations,
                        buffer.rope().len_utf16(),
                        buffer.rope().len_lines(),
                    ),
                    options.large_file_optimizations
                        && buffer.rope().len_utf16() > options.heap_operation_threshold,
                )
            }
        };
        let syntax = syntax.unwrap_or_else(|| {
            let version = shared.borrow().version();
            SyntaxSlot::new(
                match (&language, large_file) {
                    (Some(l), false) => Some(SyntaxState::new(l.clone(), shared.borrow().rope())),
                    _ => None,
                },
                version,
            )
        });
        let known_rows = shared.borrow().rope().len_lines() as u32;
        let marks =
            marks.unwrap_or_else(|| crate::marks_slot::MarksSlot::new(shared.borrow().version()));
        let reader = shared.borrow_mut().open_reader();
        Self {
            shared,
            reader,
            selections: Selections::single(SelRange::cursor(0)),
            display_map: DisplayMap::new(options.tab_size),
            options,
            syntax_seen: syntax.generation(),
            syntax,
            grammar: language,
            large_file,
            heap_large,
            wrap_request: None,
            language: info,
            scroll_row: 0.0,
            pending_reveal: None,
            pending_top: None,
            viewport_rows: 40,
            viewport_extent: 40.0,
            cursor_history: Vec::new(),
            cursor_redo: Vec::new(),
            autoclosed: Vec::new(),
            auto_whitespace_lines: Vec::new(),
            find_session: None,
            composing: false,
            bracket_scans: 0,
            brackets: Default::default(),
            highlight_cache: Default::default(),
            drag: None,
            selection_start: None,
            find: Default::default(),
            symbols: None,
            outline_job: None,
            tracked: None,
            pasted: None,
            marks,
            diagnostic_checks: std::cell::Cell::new(0),
            decoration_checks: std::cell::Cell::new(0),
            overview_cursor_sorts: std::cell::Cell::new(0),
            local_marks_maps: 0,
            zones: Vec::new(),
            next_zone: 0,
            zone_rev: 0,
            zone_index: std::cell::RefCell::new(None),
            zone_index_builds: std::cell::Cell::new(0),
            injections: Vec::new(),
            injection_owners: Vec::new(),
            fold_placeholder: crate::folding::PLACEHOLDER.into(),
            placeholder_builds: 0,
            zone_layouts: std::cell::Cell::new(0),
            zones_laid: std::cell::Cell::new(0),
            rewraps: std::cell::Cell::new(0),
            injection_generation: 0,
            folding: Default::default(),
            fold_options: Default::default(),
            provider_ranges: None,
            known_rows,
            sticky_models: Vec::new(),
            sticky_builds: 0,
            sticky_epoch: 0,
            fold_exposed: Vec::new(),
            folding_refreshes: 0,
            word_wrap_override: None,
            word_wrap_setting: false,
            snippet: None,
            column_select: None,
            selection_anchor: None,
        }
    }

    /// The file's language changed (it was renamed): highlighting, comments and brackets
    /// follow, the text, selections and history stay. `None` is plain text.
    pub fn set_language(&mut self, language: Option<Arc<Language>>) {
        let info = language_info(language.as_deref());
        if info.id == self.language.id {
            return;
        }
        self.language = info;
        // The state is the document's: a sibling that renamed it first already built it.
        let shared_already = match (&language, self.large_file) {
            (Some(l), false) => self.syntax.has_language(l),
            (None, _) | (_, true) => !self.syntax.is_some(),
        };
        if !shared_already {
            let state = match (&language, self.large_file) {
                (Some(l), false) => Some(SyntaxState::new(l.clone(), &self.rope())),
                _ => None,
            };
            self.syntax.set(state, self.version());
        }
        self.grammar = language;
        self.syntax_followed();
        self.refresh_folding();
    }

    /// A plain-text editor with default options (tests, scratch buffers).
    pub fn from_text(text: &str) -> Self {
        Self::new(Buffer::new(text), None, EditorOptions::default())
    }

    /// Read access to the shared text for the length of the call. The borrow is released at
    /// once, so `f` must not edit any editor of this file.
    pub(crate) fn buf(&self) -> Ref<'_, Buffer> {
        self.shared.borrow()
    }
    pub(crate) fn buf_mut(&self) -> RefMut<'_, Buffer> {
        self.shared.borrow_mut()
    }

    /// Read the buffer without keeping a borrow: `f` must not edit any editor.
    pub fn with_buffer<R>(&self, f: impl FnOnce(&Buffer) -> R) -> R {
        f(&self.buf())
    }
    /// An owned rope (an O(1) clone): a borrow of the shared buffer never outlives a call.
    pub fn rope(&self) -> Rope {
        self.buf().rope().clone()
    }
    pub fn line_ending(&self) -> LineEnding {
        self.buf().line_ending()
    }
    pub fn text(&self) -> String {
        self.buf().text()
    }
    pub fn version(&self) -> u64 {
        self.buf().version()
    }
    pub fn shares_buffer_with(&self, other: &Editor) -> bool {
        self.shared.ptr_eq(&other.shared)
    }
    /// Diagnostic decorations examined by inline and squiggle queries (tests count it).
    pub fn diagnostic_checks(&self) -> u64 {
        self.diagnostic_checks.get()
    }

    /// Quick-diff marks and line ranges examined when building a frame (tests count it).
    pub fn decoration_checks(&self) -> u64 {
        self.decoration_checks.get()
    }

    /// Times a frame's overview cursor list was sorted (tests count it).
    pub fn overview_cursor_sorts(&self) -> u64 {
        self.overview_cursor_sorts.get()
    }

    #[doc(hidden)]
    pub fn diagnostic_checks_counter(&self) -> &std::cell::Cell<u64> {
        &self.diagnostic_checks
    }

    #[doc(hidden)]
    pub fn decoration_checks_counter(&self) -> &std::cell::Cell<u64> {
        &self.decoration_checks
    }

    #[doc(hidden)]
    pub fn overview_cursor_sorts_counter(&self) -> &std::cell::Cell<u64> {
        &self.overview_cursor_sorts
    }

    /// How many edits this editor itself mapped diagnostics and semantic tokens through
    /// (tests count it).
    pub fn local_marks_maps(&self) -> u64 {
        self.local_marks_maps
    }

    #[doc(hidden)]
    pub fn diagnostics_storage_ptr(&self) -> *const crate::diagnostics::DiagnosticDecoration {
        self.marks.diagnostics().as_ptr()
    }

    #[doc(hidden)]
    pub fn semantic_tokens_storage_ptr(&self) -> *const crate::semantic::SemanticToken {
        self.marks.semantic().as_ptr()
    }

    pub fn selections(&self) -> &Selections {
        &self.selections
    }
    pub fn display_map(&self) -> &DisplayMap {
        &self.display_map
    }
    pub fn language(&self) -> &LanguageInfo {
        &self.language
    }

    /// Whether the document's syntax grammar declares any language injections.
    pub(crate) fn has_injections(&self) -> bool {
        self.syntax
            .borrow_mut()
            .as_ref()
            .is_some_and(|s| s.language().config.injections.is_some())
    }

    /// The language id at `offset` (innermost injected layer if any, else the document
    /// language; `"plaintext"` when the document has no language).
    pub fn language_id_at(&mut self, offset: usize) -> &'static str {
        let mut guard = self.syntax.borrow_mut();
        if let Some(s) = guard.as_mut()
            && s.language().config.injections.is_some()
        {
            return s.language_at(offset).config.id;
        }
        self.language.id
    }

    /// Language metadata at `offset` (innermost injected layer if any, else the document).
    pub(crate) fn language_info_at(&mut self, offset: usize) -> LanguageInfo {
        let mut guard = self.syntax.borrow_mut();
        if let Some(s) = guard.as_mut()
            && s.language().config.injections.is_some()
        {
            let lang = s.language_at(offset);
            return language_info(Some(&lang));
        }
        self.language
    }
    /// The text state's id, which undo and redo return to (VS Code `alternativeVersionId`);
    /// compare with the id at save time to know whether the document is dirty.
    pub fn alternative_version(&self) -> u64 {
        self.buf().alternative_version()
    }
    /// End the current undo step, so the next edit starts a new one (VS Code pushes a stack
    /// element on save).
    pub fn push_undo_stop(&mut self) {
        self.buf_mut().break_undo_group();
    }
    pub fn is_dirty_since(&self, version: u64) -> bool {
        self.buf().version() != version
    }

    pub fn set_tab_size(&mut self, tab_size: u32) {
        self.options.tab_size = tab_size.clamp(1, MAX_TAB_SIZE);
        let tab_size = self.options.tab_size;
        self.rewrap_keeping_top(|map, rope| map.set_tab_size(rope, tab_size));
        self.refresh_folding();
    }

    /// Replace the selections as a cursor change: recorded for `cursorUndo`, ends the current
    /// undo group, and forgets auto-closed pairs. Offsets are clipped to the text.
    pub fn set_selections(&mut self, selections: Selections) {
        let selections = clip_selections(&self.rope(), &selections);
        if selections == self.selections {
            return;
        }
        self.push_cursor_history();
        self.selections = selections;
        self.buf_mut().break_undo_group();
        self.autoclosed.clear();
        self.find_session = None;
        self.composing = false;
        self.find.start = self.selections.primary().head;
        self.check_snippet();
    }

    pub(crate) fn push_cursor_history(&mut self) {
        if self.cursor_history.last().map(|s| &s.selections) != Some(&self.selections) {
            self.cursor_history.push(self.cursor_state());
            self.cursor_redo.clear();
            if self.cursor_history.len() > CURSOR_HISTORY_LIMIT {
                self.cursor_history.remove(0);
            }
        }
    }

    pub(crate) fn cursor_state(&self) -> CursorState {
        CursorState {
            selections: self.selections.clone(),
            scroll_row: self.scroll_row,
        }
    }

    /// Syntax highlights inside `range` (empty for plain text or disabled syntax).
    pub fn highlights(&mut self, range: Range<usize>) -> Vec<(Range<usize>, HighlightId)> {
        match self.syntax.borrow_mut().as_mut() {
            Some(s) => s.highlights(range),
            None => Vec::new(),
        }
    }

    /// The highlights of each of `ranges` (ascending, apart), as one sorted list: a query per
    /// run of visible rows, so text a fold hides is neither read nor counted against the
    /// query's size cap.
    pub fn highlights_in(&mut self, ranges: Vec<Range<usize>>) -> Vec<(Range<usize>, HighlightId)> {
        ranges
            .into_iter()
            .flat_map(|range| self.highlights(range))
            .collect()
    }

    /// The brackets of `range` (whole lines are read) with the class each is coloured by,
    /// sorted. `independent` is `editor.bracketPairColorization.independentColorPoolPerBracketType`.
    /// Empty for a text over [`crate::brackets::MAX_BRACKET_UTF16`].
    pub fn bracket_marks(
        &mut self,
        range: Range<usize>,
        independent: bool,
    ) -> Vec<crate::BracketMark> {
        let rope = self.rope();
        crate::brackets::marks(
            &mut self.brackets,
            &rope,
            self.syntax.borrow_mut().as_mut(),
            self.language.brackets,
            range,
            independent,
        )
    }

    /// A background parse is running, or edits wait for one (a big text), or injection
    /// layers were deferred by the per-frame budget (R2): the view polls [`Editor::poll_syntax`]
    /// until this is false.
    pub fn syntax_parsing(&self) -> bool {
        self.syntax.borrow_mut().as_ref().is_some_and(|s| {
            s.is_parsing()
                || (s.is_stale() && s.parses_in_background())
                || s.generation() != self.syntax_seen
                || s.layers_pending()
        }) || self.outline_job.is_some()
    }

    /// Takes in the tree a finished background parse produced and starts the next one if
    /// edits arrived meanwhile. True when the tree changed or deferred injection layers need
    /// another frame: the bracket colours and highlights derived from the old one are dropped,
    /// its outline and sticky scopes are kept as out of date ([`Editor::last_document_symbols`],
    /// [`Editor::sticky_state_stale`]: building either walks the file), and the view repaints.
    pub fn poll_syntax(&mut self) -> bool {
        let seen = self.syntax_seen;
        let mut generation = seen;
        let mut layers_pending = false;
        if let Some(s) = self.syntax.borrow_mut().as_mut() {
            s.poll();
            generation = s.generation();
            layers_pending = s.take_layers_pending();
        }
        // A result taken in by a row build or a highlight query counts too.
        let changed = generation != seen || layers_pending;
        if changed {
            let symbols = self.symbols.take().filter(|s| s.parsed);
            let scopes = std::mem::take(&mut self.sticky_models);
            self.syntax_followed();
            self.symbols = symbols.map(|s| BuiltSymbols {
                current: false,
                ..s
            });
            self.keep_old_sticky_models(scopes);
        }
        changed
    }

    /// This editor now follows the state's current generation: what was derived from the
    /// tree it had (outline, bracket colours, sticky lines, highlights) is dropped.
    pub(crate) fn syntax_followed(&mut self) {
        self.syntax_seen = self.syntax.generation();
        self.symbols = None;
        // An outline of the tree before is out of date before it is done.
        let seen = self.syntax_seen;
        self.outline_job = self.outline_job.take().filter(|j| j.generation == seen);
        self.brackets.reset();
        self.invalidate_sticky_models();
        self.highlight_cache = Default::default();
    }

    /// A view of this document is painting in the window whose frame clock is `slot`: it is
    /// visible for the memory budget this frame and the next, and its parse goes first. Cheap, call it every frame. True when its
    /// tree had been dropped and is wanted again, so the view must poll and repaint.
    pub fn mark_painted(&mut self, slot: u8) -> bool {
        self.syntax
            .borrow_mut()
            .as_mut()
            .is_some_and(|s| s.mark_painted(slot))
    }

    /// The memory budget dropped this document's syntax tree (it parses again when shown).
    pub fn syntax_evicted(&self) -> bool {
        self.syntax
            .borrow_mut()
            .as_ref()
            .is_some_and(SyntaxState::is_evicted)
    }

    /// The document's syntax state, shared with every view of it. Hold it briefly.
    pub fn syntax(&mut self) -> Option<std::cell::RefMut<'_, SyntaxState>> {
        std::cell::RefMut::filter_map(self.syntax.borrow_mut(), Option::as_mut).ok()
    }

    /// True when both editors show the same syntax state (one tree for a document and its
    /// splits).
    pub fn shares_syntax_with(&self, other: &Editor) -> bool {
        self.syntax.same(&other.syntax)
    }

    /// Is the token at `offset` a string or comment? Like VS Code's
    /// `AutoClosingPair.shouldAutoClose` (`findTokenIndexAtOffset(e-2)`), the token is the one
    /// holding the char before `offset` (so just after a closing quote or `*/` is still
    /// inside), or at a line start the one holding the char at `offset`. Plain text and
    /// disabled syntax are neither.
    pub(crate) fn token_context(&mut self, offset: usize) -> TokenContext {
        let at_line_start = offset == self.line_start(self.row_of(offset));
        let probe = if at_line_start { offset } else { offset - 1 };
        let mut syntax = self.syntax.borrow_mut();
        let Some(tree) = syntax.as_mut().and_then(|s| s.tree()) else {
            return TokenContext::default();
        };
        let mut ctx = TokenContext::default();
        let mut node = tree.root_node().descendant_for_byte_range(probe, probe + 1);
        while let Some(n) = node {
            if n.start_byte() <= probe && probe < n.end_byte() {
                let kind = n.kind();
                if kind.contains("comment") {
                    ctx.in_comment = true;
                } else if kind.contains("string") || kind == "char_literal" {
                    ctx.in_string = true;
                }
            }
            node = n.parent();
        }
        ctx
    }

    /// Whether every line has accurate tokens (VS Code's `hasAccurateTokensForLine(lineCount)`):
    /// plain text always does (a TextMate model without a tokenizer answers `true`); a
    /// language only while its syntax tree exists (not after a timeout or when too large).
    pub(crate) fn has_accurate_tokens(&mut self) -> bool {
        match self.syntax.borrow_mut().as_mut() {
            Some(s) => s.tree().is_some(),
            None => true,
        }
    }

    /// Token class at `offset`, matching VS Code's `findTokenIndexAtOffset(col - 1)`
    /// (pre-audit T22-04): probes the char AT `offset`, or the last char of the line when
    /// `offset` is at the end of a non-empty line.
    pub(crate) fn token_kind_at(&mut self, offset: usize) -> TokenKind {
        let row = self.row_of(offset);
        let lr = self.line_range(row);
        let probe = if offset < lr.end {
            offset
        } else if offset > lr.start {
            offset - 1
        } else {
            offset
        };
        let len = self.rope().len_bytes();
        let mut syntax = self.syntax.borrow_mut();
        let Some(tree) = syntax.as_mut().and_then(|s| s.tree()) else {
            return TokenKind::Other;
        };
        let end = (probe + 1).min(len);
        let mut node = tree.root_node().descendant_for_byte_range(probe, end);
        while let Some(n) = node {
            let covers = if probe < len {
                n.start_byte() <= probe && probe < n.end_byte()
            } else {
                n.start_byte() <= probe && probe <= n.end_byte()
            };
            if covers {
                let kind = n.kind();
                if nv_syntax::is_literal_kind(kind) {
                    if kind.to_ascii_lowercase().contains("comment") {
                        return TokenKind::Comment;
                    }
                    if kind.to_ascii_lowercase().contains("regex") {
                        return TokenKind::Regex;
                    }
                    return TokenKind::String;
                }
            }
            node = n.parent();
        }
        TokenKind::Other
    }

    /// Byte ranges of literal nodes (strings, comments, regexes, char literals, XML
    /// comments/attributes) overlapping `range`, via a localized tree walk (R4).
    pub(crate) fn string_and_comment_ranges_in(
        &mut self,
        range: Range<usize>,
    ) -> Vec<Range<usize>> {
        let mut syntax = self.syntax.borrow_mut();
        match syntax.as_mut() {
            Some(s) => s.literal_ranges_in(range),
            None => Vec::new(),
        }
    }

    /// Byte ranges of the strings and comments in the syntax tree, in order (VS Code's
    /// bracket pair tree ignores brackets in them). Empty without a tree.
    pub(crate) fn string_and_comment_ranges(&mut self) -> Vec<Range<usize>> {
        let mut syntax = self.syntax.borrow_mut();
        let Some(tree) = syntax.as_mut().and_then(|s| s.tree()) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        let mut cursor = tree.walk();
        loop {
            let node = cursor.node();
            let kind = node.kind();
            let skip =
                kind.contains("comment") || kind.contains("string") || kind == "char_literal";
            if skip {
                ranges.push(node.start_byte()..node.end_byte());
            }
            if !skip && cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return ranges;
                }
            }
        }
    }

    /// Byte ranges of the string, template and regex tokens in the syntax tree, in order (the
    /// token types VS Code's Trim Trailing Whitespace leaves alone when
    /// `files.trimTrailingWhitespaceInRegexAndStrings` is off). Empty without a tree.
    pub fn string_or_regex_ranges(&mut self) -> Vec<Range<usize>> {
        let mut syntax = self.syntax.borrow_mut();
        let Some(tree) = syntax.as_mut().and_then(|s| s.tree()) else {
            return Vec::new();
        };
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut cursor = tree.walk();
        loop {
            let node = cursor.node();
            let kind = node.kind();
            let hit = ["string", "template", "regex", "raw_string"]
                .iter()
                .any(|k| kind.contains(k))
                && !kind.contains("comment");
            if hit {
                ranges.push(node.start_byte()..node.end_byte());
            }
            if !hit && cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return ranges;
                }
            }
        }
    }

    /// The rows a snippet session spans, from its first placeholder to its last (its enclosing
    /// range): the lines Trim Trailing Whitespace keeps on an auto save. `None` outside
    /// snippet mode.
    pub fn snippet_rows(&self) -> Option<std::ops::RangeInclusive<usize>> {
        let placeholders = self.snippet_placeholders();
        let start = placeholders.iter().map(|p| p.range.start).min()?;
        let end = placeholders.iter().map(|p| p.range.end).max()?;
        let rope = self.rope();
        Some(rope.offset_to_point(start).row..=rope.offset_to_point(end).row)
    }

    /// Outline symbols (breadcrumbs, Go to Symbol), recomputed once per buffer version.
    pub fn document_symbols(&mut self) -> &[nv_syntax::Symbol] {
        let version = self.version();
        if !self.last_document_symbols().is_some_and(|(_, fresh)| fresh) {
            let list = self
                .syntax
                .borrow_mut()
                .as_mut()
                .map(nv_syntax::document_symbols)
                .unwrap_or_default();
            self.symbols = Some(BuiltSymbols {
                version,
                current: true,
                parsed: self
                    .syntax
                    .borrow_mut()
                    .as_mut()
                    .is_some_and(|s| s.tree().is_some()),
                build: next_symbols_build(),
                list,
            });
        }
        self.symbols.as_ref().map_or(&[], |s| &s.list)
    }

    /// Brings [`Editor::last_document_symbols`] up to date: at once for a text that parses in
    /// place. A bigger one is walked on another thread and false is returned: the last outline
    /// stands until [`Editor::poll_outline`] takes the new one in.
    pub fn refresh_document_symbols(&mut self) -> bool {
        if self.last_document_symbols().is_some_and(|(_, fresh)| fresh) {
            return true;
        }
        if self.outline_job.is_some() {
            return false;
        }
        let job = self
            .syntax
            .borrow_mut()
            .as_mut()
            .and_then(|s| s.outline_in_background());
        let Some((generation, job)) = job else {
            self.document_symbols();
            return true;
        };
        self.outline_job = Some(PendingSymbols {
            version: self.version(),
            generation,
            job,
        });
        false
    }

    /// Takes in the outline [`Editor::refresh_document_symbols`] left to the other thread. True
    /// when there is a new one; it is out of date already if the text or its tree changed.
    pub fn poll_outline(&mut self) -> bool {
        let Some(list) = self.outline_job.as_ref().and_then(|j| j.job.take()) else {
            return false;
        };
        let Some(pending) = self.outline_job.take() else {
            return false;
        };
        // Somebody could not wait and built it in place.
        if self.last_document_symbols().is_some_and(|(_, fresh)| fresh) {
            return false;
        }
        self.symbols = Some(BuiltSymbols {
            version: pending.version,
            current: pending.generation == self.syntax_seen,
            parsed: true,
            build: next_symbols_build(),
            list,
        });
        self.sticky_epoch += 1;
        true
    }

    /// The last outline [`Editor::document_symbols`] built, and whether it is for the
    /// current text: callers that must not walk the tree on every keystroke (the
    /// breadcrumbs) use it while the text changes and refresh after a pause.
    pub fn last_document_symbols(&self) -> Option<(&[nv_syntax::Symbol], bool)> {
        let s = self.symbols.as_ref()?;
        Some((&s.list, s.current && s.version == self.version()))
    }

    /// Which build [`Editor::last_document_symbols`] is: another number, another list. The text's
    /// version does not say it, as a background parse changes the outline of the same text.
    pub fn last_document_symbols_build(&self) -> Option<u64> {
        self.symbols.as_ref().map(|s| s.build)
    }

    // ---- viewport -------------------------------------------------------------------------

    /// The layout row at the viewport's top (display rows plus the zones above them;
    /// without zones, the top display row); fractional while pixel-scrolling.
    pub fn scroll_row(&self) -> f32 {
        self.scroll_row
    }

    /// Clamped to `0..=` the last row's layout row (VS Code lets the last line scroll to the
    /// top), or, with `editor.scrollBeyondLastLine` off, to where the last row is at the
    /// bottom of the viewport.
    pub fn set_scroll_row(&mut self, row: f32) {
        self.pending_reveal = None;
        self.pending_top = None;
        self.scroll_row_internal(row);
    }

    /// [`Editor::set_scroll_row`] for a scroll the editor makes itself: a reveal waiting for
    /// the wrap stays.
    pub(crate) fn scroll_row_internal(&mut self, row: f32) {
        let last = self.display_map.row_count(&self.rope()).saturating_sub(1);
        let mut max = self.layout_row(last);
        if !self.options.scroll_beyond_last_line {
            max = (max + 1.0 - self.viewport_extent).max(0.0);
        }
        self.scroll_row = row.clamp(0.0, max);
    }

    pub fn viewport_rows(&self) -> u32 {
        self.viewport_rows
    }

    /// The viewport's height in rows, fractional.
    pub fn viewport_extent(&self) -> f32 {
        self.viewport_extent
    }

    /// Fully visible rows; set by the view every layout. Drives page moves and reveal.
    pub fn set_viewport_rows(&mut self, rows: u32) {
        self.set_viewport_extent(rows as f32);
    }

    /// The viewport's height in rows, fractional: `viewport_rows` is its floor, and with
    /// `editor.scrollBeyondLastLine` off the scroll stops where the last row meets its bottom.
    /// A change re-clamps the scroll (a taller window pulls it back).
    pub fn set_viewport_extent(&mut self, rows: f32) {
        let extent = rows.max(1.0);
        let rows = extent.floor() as u32;
        if rows == self.viewport_rows && extent == self.viewport_extent {
            return;
        }
        self.viewport_rows = rows;
        self.viewport_extent = extent;
        self.scroll_row_internal(self.scroll_row);
    }

    /// Scroll so the primary cursor's row is visible.
    pub fn reveal_primary(&mut self) {
        let head = self.selections.primary();
        let display_row = if head.affinity == nv_text::Affinity::Before {
            self.cursor_display_point().row
        } else {
            self.display_row(head.head)
        };
        let row = self.layout_row(display_row);
        let rows = self.viewport_rows as f32;
        if row < self.scroll_row {
            self.set_scroll_row(row);
        } else if row > self.scroll_row + rows - 1.0 {
            self.set_scroll_row(row - rows + 1.0);
        }
    }

    // ---- coordinates ----------------------------------------------------------------------

    pub fn display_point(&self, offset: usize) -> DisplayPoint {
        self.display_map.to_display(&self.rope(), offset)
    }

    /// The display row of a buffer offset, without the column.
    pub fn display_row(&self, offset: usize) -> u32 {
        self.display_map.to_display_row(&self.rope(), offset)
    }

    pub fn offset_at(&self, point: DisplayPoint, bias: Bias) -> usize {
        self.display_map.to_buffer(&self.rope(), point, bias)
    }

    /// VS Code's status bar position of the primary cursor: 1-based line and visual column.
    pub fn cursor_position(&self) -> (u32, u32) {
        let head = self.selections.primary().head;
        // The line and column are the buffer's: folded and wrapped rows do not count.
        (
            self.rope().byte_to_line(head) as u32 + 1,
            self.buffer_visual_column(head) + 1,
        )
    }

    pub(crate) fn row_of(&self, offset: usize) -> usize {
        self.rope().byte_to_line(offset)
    }
    pub(crate) fn row_count(&self) -> usize {
        self.rope().len_lines()
    }
    pub(crate) fn line_range(&self, row: usize) -> Range<usize> {
        self.rope().line_range(row)
    }
    pub(crate) fn line_text(&self, row: usize) -> String {
        self.rope().line_text(row).into_owned()
    }
    pub(crate) fn line_start(&self, row: usize) -> usize {
        self.rope().line_to_byte(row)
    }
    /// Start of the row after `row`, or the document end on the last row.
    pub(crate) fn next_line_start(&self, row: usize) -> usize {
        if row + 1 < self.row_count() {
            self.line_start(row + 1)
        } else {
            self.rope().len_bytes()
        }
    }
    pub(crate) fn eol(&self) -> &'static str {
        self.line_ending().as_str()
    }
    /// The columns one indent moves by: `editor.indentSize`, else the tab size.
    pub fn indent_size(&self) -> u32 {
        self.options
            .indent_size
            .unwrap_or(self.options.tab_size)
            .clamp(1, MAX_TAB_SIZE)
    }
    pub(crate) fn char_before(&self, offset: usize) -> Option<char> {
        let start = self.line_start(self.row_of(offset));
        self.rope().slice(start..offset).chars().next_back()
    }
    pub(crate) fn char_after(&self, offset: usize) -> Option<char> {
        let end = self.line_range(self.row_of(offset)).end;
        self.rope().slice(offset..end).chars().next()
    }

    // ---- edits ----------------------------------------------------------------------------

    /// Compute the extra trim deletes for `self.auto_whitespace_lines` before applying `edits`
    /// (VS Code `_pushEditOperations`, WB 1627743, pre-audit T21-20), consuming the tracked
    /// rows.
    fn take_auto_whitespace_trims(
        &mut self,
        edits: &[(Range<usize>, String)],
    ) -> Vec<(Range<usize>, String)> {
        let tracked = std::mem::take(&mut self.auto_whitespace_lines);
        if !self.options.trim_auto_whitespace || tracked.is_empty() || edits.is_empty() {
            return Vec::new();
        }
        // Every selection's line span must overlap at least one edit's line span.
        let edit_rows: Vec<(usize, usize)> = edits
            .iter()
            .map(|(r, _)| (self.row_of(r.start), self.row_of(r.end)))
            .collect();
        for sel in self.selections.ranges() {
            let s_start = self.row_of(sel.start());
            let s_end = self.row_of(sel.end());
            let overlaps = edit_rows
                .iter()
                .any(|&(e_start, e_end)| !(e_start > s_end || s_start > e_end));
            if !overlaps {
                return Vec::new();
            }
        }
        let mut trims = Vec::new();
        let rope = self.rope();
        let row_count = self.row_count();
        for row in tracked {
            if row >= row_count {
                continue;
            }
            let line_range = self.line_range(row);
            if line_range.is_empty() {
                continue;
            }
            let line = rope.slice(line_range.clone());
            if !line.bytes().all(|b| b == b' ' || b == b'\t') {
                continue;
            }
            let mut should_trim = true;
            for (i, (r, text)) in edits.iter().enumerate() {
                let (e_start, e_end) = edit_rows[i];
                if row < e_start || row > e_end {
                    continue;
                }
                let eol_at_end = row == e_start
                    && r.is_empty()
                    && r.start == line_range.end
                    && (text.starts_with('\n') || text.starts_with('\r'));
                let eol_at_start = row == e_start
                    && r.is_empty()
                    && r.start == line_range.start
                    && (text.ends_with('\n') || text.ends_with('\r'));
                if !eol_at_end && !eol_at_start {
                    should_trim = false;
                    break;
                }
            }
            if should_trim {
                trims.push((line_range, String::new()));
            }
        }
        trims
    }

    /// Record whitespace-only rows created by empty auto-whitespace edits (VS Code
    /// `applyEdits` at WB 1521945). Candidates carry their pre-edit `old_content` (the start
    /// row's old text for the first row, `""` for inserted rows); a row is skipped when its
    /// content did not change (`C === w`) or its old content had non-whitespace.
    fn record_auto_whitespace_lines(&mut self, pre_edits: &[(usize, usize, bool, String)]) {
        if !self.options.trim_auto_whitespace {
            return;
        }
        let mut rows = Vec::new();
        let row_count = self.row_count();
        for (new_start, new_end, was_empty, start_old_line) in pre_edits {
            if !was_empty {
                continue;
            }
            let r0 = self.row_of(*new_start);
            let r1 = self.row_of(*new_end);
            for r in r0..=r1.min(row_count.saturating_sub(1)) {
                let old_content = if r == r0 { start_old_line.as_str() } else { "" };
                if crate::auto_indent::first_non_ws(old_content).is_some() {
                    continue;
                }
                let lr = self.line_range(r);
                if lr.is_empty() {
                    continue;
                }
                let line = self.rope().slice(lr).to_string();
                if line != old_content && line.bytes().all(|b| b == b' ' || b == b'\t') {
                    rows.push(r);
                }
            }
        }
        rows.sort_unstable();
        rows.dedup();
        self.auto_whitespace_lines = rows;
    }

    /// Apply sorted, non-overlapping edits; selections follow the text (`Selections::map`).
    /// Read-only editors ignore edits.
    pub(crate) fn edit(
        &mut self,
        edits: &[(Range<usize>, String)],
        group: UndoGroup,
    ) -> Result<(), EditorError> {
        if self.options.read_only || edits.is_empty() {
            return Ok(());
        }
        self.catch_up();
        let trims = self.take_auto_whitespace_trims(edits);
        if trims.is_empty() {
            return self.edit_then_select(edits, group, |_, mapped| mapped.clone());
        }
        let mut combined: Vec<(Range<usize>, String)> =
            Vec::with_capacity(edits.len() + trims.len());
        combined.extend(edits.iter().cloned());
        combined.extend(trims);
        combined.sort_by_key(|(r, _)| (r.start, r.end));
        self.edit_then_select(&combined, group, |_, mapped| mapped.clone())
    }

    /// Like [`Editor::edit`], then `select(new_text, mapped_selections)` picks the final
    /// selections, which redo also restores.
    pub(crate) fn edit_then_select(
        &mut self,
        edits: &[(Range<usize>, String)],
        group: UndoGroup,
        select: impl FnOnce(&Rope, &Selections) -> Selections,
    ) -> Result<(), EditorError> {
        if self.options.read_only || edits.is_empty() {
            return Ok(());
        }
        // The selections the edit maps must be those of the current text.
        self.catch_up();
        self.auto_whitespace_lines.clear();
        let refs: Vec<(Range<usize>, &str)> =
            edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let before = self.version();
        let (_, mapped) = self.buf_mut().edit(&refs, &self.selections, group)?;
        let rope = self.rope();
        let finals = clip_selections(&rope, &select(&rope, &mapped));
        if self.version() != before && finals != mapped {
            self.buf_mut().amend_selections_after(finals.clone());
        }
        self.selections = finals;
        self.sync_changes();
        Ok(())
    }

    /// Apply sorted, non-overlapping `edits`; cursor `i` lands `offsets[i]` bytes into the new
    /// text of edit `i`, and cursor `primary` is the primary. Redo restores these cursors.
    pub(crate) fn edit_placing(
        &mut self,
        edits: &[(Range<usize>, String)],
        offsets: &[usize],
        primary: usize,
        group: UndoGroup,
    ) -> Result<(), EditorError> {
        self.edit_placing_inner(edits, offsets, primary, group, false)
    }

    /// Like [`Editor::edit_placing`], also recording whitespace-only lines created by this edit
    /// for `editor.trimAutoWhitespace`.
    pub(crate) fn edit_placing_auto_whitespace(
        &mut self,
        edits: &[(Range<usize>, String)],
        offsets: &[usize],
        primary: usize,
        group: UndoGroup,
    ) -> Result<(), EditorError> {
        self.edit_placing_inner(edits, offsets, primary, group, true)
    }

    fn edit_placing_inner(
        &mut self,
        edits: &[(Range<usize>, String)],
        offsets: &[usize],
        primary: usize,
        group: UndoGroup,
        inserts_auto_whitespace: bool,
    ) -> Result<(), EditorError> {
        if self.options.read_only || edits.is_empty() {
            return Ok(());
        }
        self.catch_up();
        let trims = self.take_auto_whitespace_trims(edits);
        // Tag each edit as either original (with its placement offset & pre-edit info) or trim.
        // Sorting by `(r.start, r.end)` places a trim `(start..end, "")` before an empty insert
        // at `end..end`, and an empty insert at `start..start` before a trim `(start..end, "")`.
        struct Entry {
            range: Range<usize>,
            text: String,
            orig_offset: Option<usize>,
            start_old_line: String,
        }
        let mut entries: Vec<Entry> = Vec::with_capacity(edits.len() + trims.len());
        for ((r, t), &o) in edits.iter().zip(offsets) {
            let start_old_line = if inserts_auto_whitespace && r.is_empty() {
                self.line_text(self.row_of(r.start))
            } else {
                String::new()
            };
            entries.push(Entry {
                range: r.clone(),
                text: t.clone(),
                orig_offset: Some(o),
                start_old_line,
            });
        }
        for (r, t) in trims {
            entries.push(Entry {
                range: r,
                text: t,
                orig_offset: None,
                start_old_line: String::new(),
            });
        }
        entries.sort_by_key(|e| (e.range.start, e.range.end));

        let combined: Vec<(Range<usize>, String)> = entries
            .iter()
            .map(|e| (e.range.clone(), e.text.clone()))
            .collect();
        let mut delta: isize = 0;
        let mut cursors = Vec::with_capacity(edits.len());
        let mut new_spans = Vec::with_capacity(edits.len());
        for e in &entries {
            let new_start = (e.range.start as isize + delta) as usize;
            let new_end = new_start + e.text.len();
            if let Some(offset) = e.orig_offset {
                cursors.push(SelRange::cursor(new_start + offset));
                if inserts_auto_whitespace {
                    new_spans.push((
                        new_start,
                        new_end,
                        e.range.is_empty(),
                        e.start_old_line.clone(),
                    ));
                }
            }
            delta += e.text.len() as isize - e.range.len() as isize;
        }

        self.edit_then_select(&combined, group, |_, _| {
            Selections::from_ranges(cursors, primary)
        })?;
        if inserts_auto_whitespace {
            self.record_auto_whitespace_lines(&new_spans);
        }
        Ok(())
    }

    /// Edits from outside the editing loop (an agent writing the file, a review decision):
    /// byte ranges into the current text, in any order, not overlapping. They are one undo
    /// step of their own, and selections follow the text. Read-only editors ignore them.
    pub fn apply_edits(&mut self, edits: &[TextEdit]) -> Result<(), EditorError> {
        self.apply_outside_edits(edits, false)
    }

    /// Like [`Editor::apply_edits`], but in the undo step the edits before it are in, unless
    /// [`Editor::push_undo_stop`] came between (an accepted completion's late edits).
    pub fn apply_edits_joined(&mut self, edits: &[TextEdit]) -> Result<(), EditorError> {
        self.apply_outside_edits(edits, true)
    }

    fn apply_outside_edits(&mut self, edits: &[TextEdit], joined: bool) -> Result<(), EditorError> {
        if self.options.read_only || edits.is_empty() {
            return Ok(());
        }
        self.catch_up();
        self.auto_whitespace_lines.clear();
        // Every edit takes the document's line endings, whoever made it.
        let eol = self.line_ending();
        let edits: Vec<nv_text::TextEdit> = edits
            .iter()
            .map(|e| nv_text::TextEdit {
                range: e.range.clone(),
                new_text: eol.normalize(&e.new_text).into_owned(),
            })
            .collect();
        let (_, mapped) = if joined {
            self.buf_mut()
                .apply_edits_joined(&edits, &self.selections)?
        } else {
            self.buf_mut().apply_edits(&edits, &self.selections)?
        };
        self.selections = clip_selections(&self.rope(), &mapped);
        self.sync_changes();
        Ok(())
    }

    /// Keep a log of edits for [`Editor::take_changes`], from the current text on.
    pub fn track_changes(&mut self) {
        self.tracked.get_or_insert_with(Vec::new);
    }

    /// Stop keeping a log of edits and drop what was logged.
    pub fn untrack_changes(&mut self) {
        self.tracked = None;
    }

    /// The edits since tracking started or the last call, oldest first; each applies to the
    /// text the one before it left. Empty when tracking is off.
    pub fn take_changes(&mut self) -> Vec<ChangeSet> {
        self.tracked
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Move every piece of view state that is anchored in the text across one change: the
    /// syntax tree and the bracket cache, find scope, diagnostics, semantic tokens, zones,
    /// inline injections, the snippet session, the folds and the auto-closed positions. The one place a new kind of view
    /// state is added; remote changes go through here too. `text_after` is the text once
    /// `changes` applied (the folds and injections re-derive rows from it).
    pub(crate) fn map_view_state(&mut self, version: u64, changes: &ChangeSet, text_after: &Rope) {
        // A closer whose own char was deleted is gone, even if another closer moves in.
        self.autoclosed.retain(|&pos| !deletes(changes, pos));
        if let Some(first) = changes.changed_ranges().first() {
            self.brackets.edited(first.start);
        }
        self.map_find_scope(changes);
        // The document's marks are shared: only the first split to apply this change maps
        // them (siblings that read the change later skip it inside `map_edits`).
        if self.marks.map_edits(version, changes) {
            self.local_marks_maps += 1;
        }
        self.map_zones(changes);
        self.map_anchor(changes);
        self.map_injections(changes, text_after);
        self.map_snippet(changes);
        self.fold_after_change(changes, text_after);
        self.fold_settle(text_after);
        for pos in &mut self.autoclosed {
            *pos = changes.map(*pos, Assoc::After);
        }
    }

    /// Feed the changes this editor made to the syntax tree and its view state. Any change
    /// empties the cursor history, as VS Code's `CursorUndoRedoController` does on
    /// `onDidChangeModelContent`. Selections were already set by the edit; changes other
    /// editors made come through [`Editor::catch_up`], which `run` and the outside-edit entry
    /// points call first, so only this editor's own changes are in the log here.
    pub(crate) fn sync_changes(&mut self) {
        let changes = self.buf_mut().read_changes(self.reader);
        for change in changes {
            self.apply_change(&change);
        }
        self.settle_autoclosed();
        self.resync_syntax();
    }

    /// The state is edited by whichever editor of the file reads a change first. If the
    /// editor that held the unread changes is gone, the state is behind the text: parse it
    /// again from the text.
    fn resync_syntax(&mut self) {
        let version = self.version();
        if self.syntax.applied() >= version || !self.syntax.is_some() {
            return;
        }
        let state = self
            .grammar
            .clone()
            .map(|l| SyntaxState::new(l, &self.rope()));
        self.syntax.set(state, version);
        self.syntax_followed();
    }

    /// Gives the shared buffer the longer text of a file that is still loading, even though
    /// `read_only` is set, bypassing undo history. Call `catch_up` on the editors showing the
    /// buffer afterwards so their view state follows the change log.
    pub fn grow_buffer_to(&mut self, grown: Rope) -> Result<(), EditorError> {
        self.catch_up();
        self.buf_mut().grow_to(grown)?;
        Ok(())
    }

    /// Pull the changes other editors made to the shared text and map this editor's state
    /// through them. A no-op when nothing changed. Safe to call at any time. Returns whether
    /// anything changed.
    pub fn catch_up(&mut self) -> bool {
        let changes = self.buf_mut().read_changes(self.reader);
        if changes.is_empty() {
            self.resync_syntax();
            return false;
        }
        for change in changes {
            self.apply_remote(&change);
        }
        // Another view edited the text: an IME composition here is over (its marked text
        // may be gone), and the next one starts its own undo step.
        self.composing = false;
        self.settle_autoclosed();
        self.resync_syntax();
        // The text may have shrunk under the viewport.
        self.set_scroll_row(self.scroll_row);
        true
    }

    /// A change another editor made: the selections follow like VS Code's tracked selection
    /// ranges (stickiness 0: the start stays put when text is inserted at it, the end moves
    /// after text inserted at it; an empty selection that became non-empty collapses to its
    /// end), then everything `sync_changes` does.
    fn apply_remote(&mut self, change: &Change) {
        self.auto_whitespace_lines.clear();
        let cs = &change.changes;
        let ranges = self
            .selections
            .ranges()
            .iter()
            .map(|r| {
                let start = cs.map(r.start(), Assoc::Before);
                let end = cs.map(r.end(), Assoc::After);
                if r.is_empty() {
                    SelRange::cursor(end)
                } else if r.is_reversed() {
                    SelRange::new(end, start)
                } else {
                    SelRange::new(start, end)
                }
            })
            .collect();
        let selections = Selections::from_ranges(ranges, self.selections.primary_index());
        self.selections = clip_selections(&change.text_after, &selections);
        self.apply_change(change);
    }

    fn apply_change(&mut self, change: &Change) {
        // An edit is a selection change the Cmd+D session did not make.
        self.find_session = None;
        self.cursor_history.clear();
        self.cursor_redo.clear();
        if let Some(log) = &mut self.tracked {
            log.push(ChangeSet::clone(&change.changes));
        }
        self.syntax
            .edit(change.version, &change.changes, &change.text_after);
        self.map_view_state(change.version, &change.changes, &change.text_after);
    }

    /// Keep only auto-closed positions that still hold a closing char.
    fn settle_autoclosed(&mut self) {
        let rope = self.rope();
        let brackets = self.language.brackets;
        self.autoclosed.retain(|&p| {
            rope.slice(p..(p + 4).min(rope.len_bytes()))
                .chars()
                .next()
                .is_some_and(|c| brackets.is_single_char_close(c))
        });
        self.autoclosed.sort_unstable();
        self.autoclosed.dedup();
    }

    /// An editor on the same text with its own selections (a cursor at 0), scroll, display
    /// map, folds, wrap, syntax tree, zones and find state. The syntax state, diagnostics and
    /// semantic tokens are shared, so a new view of a file with errors shows them at once.
    pub fn sibling(&self) -> Editor {
        // One syntax state per document: the split reads the tree this editor keeps current.
        let mut other = Editor::build(
            self.shared.clone(),
            self.grammar.clone(),
            self.options.clone(),
            Some(self.syntax.clone()),
            Some(self.marks.clone()),
            None,
        );
        other.wrap_request = self.wrap_request;
        other.set_large_file(self.large_file);
        other.heap_large = self.heap_large;
        // Folding is per editor (VS Code keeps one folding model per code editor): the new
        // view starts with every region open, from the same settings and provider ranges.
        // Soft wrap and the word wrap toggle follow too, so the view wraps at once.
        other.provider_ranges = self.provider_ranges.clone();
        other.word_wrap_override = self.word_wrap_override;
        other.set_folding_options(self.fold_options);
        other.set_wrap(self.wrap_spec());
        other
            .display_map
            .set_render_control_characters(self.display_map.render_control_characters());
        other
    }

    /// Like [`Editor::sibling`], standing where this editor stands: selections, folds, scroll.
    pub fn sibling_here(&self) -> Editor {
        let mut other = self.sibling();
        // Not `set_selections`: that would end the undo step the user is typing in.
        other.selections = clip_selections(&self.rope(), &self.selections);
        other.find.start = other.selections.primary().head;
        // The scroll row counts display rows: fold first so it names the same line.
        other.apply_folded_ranges(&self.folded_ranges());
        other.set_scroll_row(self.scroll_row);
        other
    }

    // ---- commands -------------------------------------------------------------------------

    /// Run a registered command by VS Code id. `Ok(false)` if the id is not an editor command.
    pub fn run(&mut self, id: &str, args: &Args) -> Result<bool, EditorError> {
        let Some(cmd) = find_command(id) else {
            return Ok(false);
        };
        self.catch_up();
        let before = self.selections.clone();
        self.composing = false;
        let version = self.version();
        let moves = matches!(cmd.kind, CommandKind::Movement | CommandKind::FindMatch);
        if moves || cmd.kind == CommandKind::CursorHistory {
            self.buf_mut().break_undo_group();
        }
        (cmd.run)(self, args)?;
        if cmd.kind != CommandKind::FindMatch {
            self.find_session = None;
        }
        let moved = self.selections != before;
        // Find-as-you-type searches from where the user last put the cursor or edited.
        let is_find = crate::find::FIND_COMMANDS.contains(&cmd.meta.id.0);
        if !is_find && (moved || self.version() != version) {
            self.find.start = self.selections.primary().head;
        }
        if moves && moved {
            let now = std::mem::replace(&mut self.selections, before);
            self.push_cursor_history();
            self.selections = now;
            self.autoclosed.clear();
        }
        // Backstop: no command may leave an offset outside the text or inside a char.
        self.selections = clip_selections(&self.rope(), &self.selections);
        // cursorUndo / cursorRedo restore their own scroll position.
        if cmd.kind != CommandKind::CursorHistory {
            self.reveal_primary();
        }
        self.check_snippet();
        Ok(true)
    }
}

/// Does `cs` delete the byte at `pos`?
fn deletes(cs: &ChangeSet, pos: usize) -> bool {
    let mut at = 0;
    for op in cs.ops() {
        match op {
            Op::Retain(n) => at += n,
            Op::Delete(n) => {
                if (at..at + n).contains(&pos) {
                    return true;
                }
                at += n;
            }
            Op::Insert(_) | Op::Grow(_) => {}
        }
        if at > pos {
            return false;
        }
    }
    false
}

/// Every anchor and head clipped left to a boundary of `rope` (never past the end, never
/// inside a char or a `\r\n` pair). Unchanged ranges keep their goal column.
pub(crate) fn clip_selections(rope: &Rope, selections: &Selections) -> Selections {
    let clip = |r: &SelRange| {
        let (anchor, head) = (
            rope.clip(r.anchor, Bias::Left),
            rope.clip(r.head, Bias::Left),
        );
        if (anchor, head) == (r.anchor, r.head) {
            *r
        } else {
            SelRange { anchor, head, ..*r }.with_goal_x(None)
        }
    };
    if selections.ranges().iter().all(|r| clip(r) == *r) {
        return selections.clone();
    }
    let ranges = selections.ranges().iter().map(clip).collect();
    Selections::from_ranges(ranges, selections.primary_index())
}

impl Drop for Editor {
    fn drop(&mut self) {
        // A reader nobody reads would pin the change log. Never panic in a destructor: if the
        // buffer is borrowed right now the reader stays until the buffer itself goes.
        if let Some(mut buffer) = self.shared.try_borrow_mut() {
            buffer.close_reader(self.reader);
        }
    }
}
