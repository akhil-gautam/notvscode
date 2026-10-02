use crate::{
    commands::{CommandKind, find_command},
    language_config::{BracketConfig, PLAIN_TEXT_BRACKETS, bracket_config},
};
use nv_command::Args;
use nv_display::{DisplayMap, DisplayPoint, MAX_TAB_SIZE};
use nv_syntax::{HighlightId, Language, SyntaxState};
use nv_text::{
    Assoc, Bias, Buffer, ChangeSet, Op, Rope, SelRange, Selections, TextEdit, TextError, UndoGroup,
};
use std::{ops::Range, sync::Arc};

/// VS Code's `editor.wordSeparators` default.
pub const DEFAULT_WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";
/// VS Code keeps this many cursor states for `cursorUndo`.
const CURSOR_HISTORY_LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorOptions {
    pub tab_size: u32,
    pub insert_spaces: bool,
    pub auto_closing_brackets: bool,
    pub word_separators: String,
    pub read_only: bool,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            tab_size: 4,
            insert_spaces: true,
            auto_closing_brackets: true,
            word_separators: DEFAULT_WORD_SEPARATORS.to_string(),
            read_only: false,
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
}

pub const PLAIN_TEXT: LanguageInfo = LanguageInfo {
    id: "plaintext",
    name: "Plain Text",
    line_comment: None,
    brackets: &PLAIN_TEXT_BRACKETS,
};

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
        })
        .unwrap_or(PLAIN_TEXT)
}

pub struct Editor {
    pub(crate) buffer: Buffer,
    pub(crate) selections: Selections,
    pub options: EditorOptions,
    pub(crate) display_map: DisplayMap,
    syntax: Option<SyntaxState>,
    pub(crate) language: LanguageInfo,
    scroll_row: f32,
    viewport_rows: u32,
    pub(crate) cursor_history: Vec<CursorState>,
    pub(crate) cursor_redo: Vec<CursorState>,
    /// Offsets of closing chars the editor auto-inserted (for overtype and pair delete).
    pub(crate) autoclosed: Vec<usize>,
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
    pub(crate) find: crate::find::FindModel,
    /// Document symbols and the buffer version they were computed for.
    symbols: Option<(u64, Vec<nv_syntax::Symbol>)>,
    /// The edits since the last [`Editor::take_changes`], when someone keeps a copy of the
    /// text in step (a language server).
    tracked: Option<Vec<ChangeSet>>,
    pub(crate) diagnostics: Vec<crate::diagnostics::DiagnosticDecoration>,
    /// Bumped by [`Editor::set_diagnostics`] (edits bump the version instead).
    pub(crate) diagnostics_generation: u64,
    pub(crate) semantic_tokens: Vec<crate::semantic::SemanticToken>,
    pub(crate) semantic_generation: u64,
    pub(crate) zones: Vec<crate::zones::Zone>,
    pub(crate) next_zone: u64,
    /// Injected text, ordered by (offset, side, owner), and the same without owners for the
    /// display layer.
    pub(crate) injections: Vec<(crate::InjectOwner, nv_display::Injection)>,
    pub(crate) injection_flat: Vec<nv_display::Injection>,
    pub(crate) injection_generation: u64,
    /// Code folding: the regions, the settings that shape them, the language server's
    /// ranges when there are any, the buffer rows before the last change and how often the
    /// provider has run.
    pub(crate) folding: crate::folding::FoldingModel,
    pub(crate) fold_options: crate::folding::FoldingOptions,
    pub(crate) provider_ranges: Option<Vec<crate::folding::FoldRange>>,
    pub(crate) known_rows: u32,
    pub(crate) folding_refreshes: u64,
    /// `editor.action.toggleWordWrap`: this document's own wrap state, over the setting.
    pub(crate) word_wrap_override: Option<bool>,
    /// Snippet mode, while a snippet's placeholders are being filled in.
    pub(crate) snippet: Option<crate::snippet_session::SnippetSession>,
}

impl Editor {
    pub fn new(buffer: Buffer, language: Option<Arc<Language>>, options: EditorOptions) -> Self {
        let info = language_info(language.as_deref());
        // VS Code's `editor.tabSize` schema: minimum 1, maximum 100.
        let options = EditorOptions {
            tab_size: options.tab_size.clamp(1, MAX_TAB_SIZE),
            ..options
        };
        let syntax = language.map(|l| SyntaxState::new(l, buffer.rope()));
        let known_rows = buffer.rope().len_lines() as u32;
        Self {
            buffer,
            selections: Selections::single(SelRange::cursor(0)),
            display_map: DisplayMap::new(options.tab_size),
            options,
            syntax,
            language: info,
            scroll_row: 0.0,
            viewport_rows: 40,
            cursor_history: Vec::new(),
            cursor_redo: Vec::new(),
            autoclosed: Vec::new(),
            find_session: None,
            composing: false,
            bracket_scans: 0,
            brackets: Default::default(),
            drag: None,
            selection_start: None,
            find: Default::default(),
            symbols: None,
            tracked: None,
            diagnostics: Vec::new(),
            diagnostics_generation: 0,
            semantic_tokens: Vec::new(),
            semantic_generation: 0,
            zones: Vec::new(),
            next_zone: 0,
            injections: Vec::new(),
            injection_flat: Vec::new(),
            injection_generation: 0,
            folding: Default::default(),
            fold_options: Default::default(),
            provider_ranges: None,
            known_rows,
            folding_refreshes: 0,
            word_wrap_override: None,
            snippet: None,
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
        self.syntax = language.map(|l| SyntaxState::new(l, self.buffer.rope()));
        self.symbols = None;
        self.brackets.reset();
        self.refresh_folding();
    }

    /// A plain-text editor with default options (tests, scratch buffers).
    pub fn from_text(text: &str) -> Self {
        Self::new(Buffer::new(text), None, EditorOptions::default())
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }
    pub fn rope(&self) -> &Rope {
        self.buffer.rope()
    }
    pub fn text(&self) -> String {
        self.buffer.text()
    }
    pub fn version(&self) -> u64 {
        self.buffer.version()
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
    /// The text state's id, which undo and redo return to (VS Code `alternativeVersionId`);
    /// compare with the id at save time to know whether the document is dirty.
    pub fn alternative_version(&self) -> u64 {
        self.buffer.alternative_version()
    }
    /// End the current undo step, so the next edit starts a new one (VS Code pushes a stack
    /// element on save).
    pub fn push_undo_stop(&mut self) {
        self.buffer.break_undo_group();
    }
    pub fn is_dirty_since(&self, version: u64) -> bool {
        self.buffer.version() != version
    }

    pub fn set_tab_size(&mut self, tab_size: u32) {
        self.options.tab_size = tab_size.clamp(1, MAX_TAB_SIZE);
        self.display_map.set_tab_size(self.options.tab_size);
        if let Some(spec) = self.wrap_spec() {
            self.set_wrap(Some(spec));
        }
        self.refresh_folding();
    }

    /// Replace the selections as a cursor change: recorded for `cursorUndo`, ends the current
    /// undo group, and forgets auto-closed pairs. Offsets are clipped to the text.
    pub fn set_selections(&mut self, selections: Selections) {
        let selections = clip_selections(self.rope(), &selections);
        if selections == self.selections {
            return;
        }
        self.push_cursor_history();
        self.selections = selections;
        self.buffer.break_undo_group();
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
        match &mut self.syntax {
            Some(s) => s.highlights(range),
            None => Vec::new(),
        }
    }

    /// The brackets of `range` (whole lines are read) with the class each is coloured by,
    /// sorted. `independent` is `editor.bracketPairColorization.independentColorPoolPerBracketType`.
    /// Empty for a text over [`crate::brackets::MAX_BRACKET_UTF16`].
    pub fn bracket_marks(
        &mut self,
        range: Range<usize>,
        independent: bool,
    ) -> Vec<crate::BracketMark> {
        let rope = self.buffer.rope().clone();
        crate::brackets::marks(
            &mut self.brackets,
            &rope,
            self.syntax.as_mut(),
            self.language.brackets,
            range,
            independent,
        )
    }

    pub fn syntax(&mut self) -> Option<&mut SyntaxState> {
        self.syntax.as_mut()
    }

    /// Is the token at `offset` a string or comment? Like VS Code's
    /// `AutoClosingPair.shouldAutoClose` (`findTokenIndexAtOffset(e-2)`), the token is the one
    /// holding the char before `offset` (so just after a closing quote or `*/` is still
    /// inside), or at a line start the one holding the char at `offset`. Plain text and
    /// disabled syntax are neither.
    pub(crate) fn token_context(&mut self, offset: usize) -> TokenContext {
        let at_line_start = offset == self.line_start(self.row_of(offset));
        let probe = if at_line_start { offset } else { offset - 1 };
        let Some(tree) = self.syntax.as_mut().and_then(|s| s.tree()) else {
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
        match &mut self.syntax {
            Some(s) => s.tree().is_some(),
            None => true,
        }
    }

    /// Byte ranges of the strings and comments in the syntax tree, in order (VS Code's
    /// bracket pair tree ignores brackets in them). Empty without a tree.
    pub(crate) fn string_and_comment_ranges(&mut self) -> Vec<Range<usize>> {
        let Some(tree) = self.syntax.as_mut().and_then(|s| s.tree()) else {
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

    /// Outline symbols (breadcrumbs, Go to Symbol), recomputed once per buffer version.
    pub fn document_symbols(&mut self) -> &[nv_syntax::Symbol] {
        let version = self.buffer.version();
        if self.symbols.as_ref().is_none_or(|(v, _)| *v != version) {
            let symbols = self
                .syntax
                .as_mut()
                .map(nv_syntax::document_symbols)
                .unwrap_or_default();
            self.symbols = Some((version, symbols));
        }
        self.symbols.as_ref().map_or(&[], |(_, s)| s)
    }

    /// The last outline [`Editor::document_symbols`] built, and whether it is for the
    /// current text: callers that must not walk the tree on every keystroke (the
    /// breadcrumbs) use it while the text changes and refresh after a pause.
    pub fn last_document_symbols(&self) -> Option<(&[nv_syntax::Symbol], bool)> {
        let (version, symbols) = self.symbols.as_ref()?;
        Some((symbols, *version == self.buffer.version()))
    }

    // ---- viewport -------------------------------------------------------------------------

    /// The layout row at the viewport's top (display rows plus the zones above them;
    /// without zones, the top display row); fractional while pixel-scrolling.
    pub fn scroll_row(&self) -> f32 {
        self.scroll_row
    }

    /// Clamped to `0..=` the last row's layout row (VS Code lets the last line scroll to the
    /// top).
    pub fn set_scroll_row(&mut self, row: f32) {
        let last = self.display_map.row_count(self.rope()).saturating_sub(1);
        let max = self.layout_row(last);
        self.scroll_row = row.clamp(0.0, max);
    }

    pub fn viewport_rows(&self) -> u32 {
        self.viewport_rows
    }

    /// Fully visible rows; set by the view every layout. Drives page moves and reveal.
    pub fn set_viewport_rows(&mut self, rows: u32) {
        self.viewport_rows = rows.max(1);
    }

    /// Scroll so the primary cursor's row is visible.
    pub fn reveal_primary(&mut self) {
        let row = self.layout_row(self.cursor_display_point().row);
        let rows = self.viewport_rows as f32;
        if row < self.scroll_row {
            self.set_scroll_row(row);
        } else if row > self.scroll_row + rows - 1.0 {
            self.set_scroll_row(row - rows + 1.0);
        }
    }

    // ---- coordinates ----------------------------------------------------------------------

    pub fn display_point(&self, offset: usize) -> DisplayPoint {
        self.display_map.to_display(self.rope(), offset)
    }

    pub fn offset_at(&self, point: DisplayPoint, bias: Bias) -> usize {
        self.display_map.to_buffer(self.rope(), point, bias)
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
        self.buffer.line_ending().as_str()
    }
    pub(crate) fn indent_unit(&self) -> String {
        if self.options.insert_spaces {
            " ".repeat(self.options.tab_size as usize)
        } else {
            "\t".to_string()
        }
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

    /// Apply sorted, non-overlapping edits; selections follow the text (`Selections::map`).
    /// Read-only editors ignore edits.
    pub(crate) fn edit(
        &mut self,
        edits: &[(Range<usize>, String)],
        group: UndoGroup,
    ) -> Result<(), EditorError> {
        self.edit_then_select(edits, group, |_, mapped| mapped.clone())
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
        let refs: Vec<(Range<usize>, &str)> =
            edits.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let before = self.buffer.version();
        let (_, mapped) = self.buffer.edit(&refs, &self.selections, group)?;
        let finals = clip_selections(self.buffer.rope(), &select(self.buffer.rope(), &mapped));
        if self.buffer.version() != before && finals != mapped {
            self.buffer.amend_selections_after(finals.clone());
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
        let spans: Vec<(usize, usize, usize, usize)> = edits
            .iter()
            .zip(offsets)
            .map(|((r, t), &o)| (r.start, r.len(), t.len(), o))
            .collect();
        self.edit_then_select(edits, group, |_, _| {
            let mut delta: isize = 0;
            let ranges = spans
                .iter()
                .map(|&(start, removed, added, offset)| {
                    let at = (start as isize + delta) as usize + offset;
                    delta += added as isize - removed as isize;
                    SelRange::cursor(at)
                })
                .collect();
            Selections::from_ranges(ranges, primary)
        })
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
        // Every edit takes the document's line endings, whoever made it.
        let eol = self.buffer.line_ending();
        let edits: Vec<nv_text::TextEdit> = edits
            .iter()
            .map(|e| nv_text::TextEdit {
                range: e.range.clone(),
                new_text: eol.normalize(&e.new_text).into_owned(),
            })
            .collect();
        let (_, mapped) = if joined {
            self.buffer.apply_edits_joined(&edits, &self.selections)?
        } else {
            self.buffer.apply_edits(&edits, &self.selections)?
        };
        self.selections = clip_selections(self.buffer.rope(), &mapped);
        self.sync_changes();
        Ok(())
    }

    /// Keep a log of edits for [`Editor::take_changes`], from the current text on.
    pub fn track_changes(&mut self) {
        self.tracked.get_or_insert_with(Vec::new);
    }

    /// The edits since tracking started or the last call, oldest first; each applies to the
    /// text the one before it left. Empty when tracking is off.
    pub fn take_changes(&mut self) -> Vec<ChangeSet> {
        self.tracked
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Move every piece of view state that is anchored in the text across one change:
    /// find scope, diagnostics, semantic tokens, zones, inline injections, the snippet
    /// session and the folds. The one place a new kind of view state is added; remote
    /// changes go through here too. `text_after` is the text once `changes` applied (the
    /// folds and injections re-derive rows from it).
    pub fn map_view_state(&mut self, changes: &ChangeSet, text_after: &Rope) {
        self.map_find_scope(changes);
        self.map_diagnostics(changes);
        self.map_semantic_tokens(changes);
        self.map_zones(changes);
        self.map_injections(changes, text_after);
        self.map_snippet(changes);
        self.fold_after_change(changes, text_after);
    }

    /// Feed buffer changes to the syntax tree and remap auto-closed positions. Any change
    /// empties the cursor history, as VS Code's `CursorUndoRedoController` does on
    /// `onDidChangeModelContent`.
    pub(crate) fn sync_changes(&mut self) {
        let mut changed = false;
        for change in self.buffer.take_changes() {
            // An edit is a selection change the Cmd+D session did not make.
            self.find_session = None;
            self.cursor_history.clear();
            self.cursor_redo.clear();
            if let Some(s) = &mut self.syntax {
                s.edit(&change.changes, &change.text_after);
            }
            if let Some(first) = change.changes.changed_ranges().first() {
                self.brackets.edited(first.start);
            }
            if let Some(log) = &mut self.tracked {
                log.push(change.changes.clone());
            }
            // A closer whose own char was deleted is gone, even if another closer moves in.
            self.autoclosed
                .retain(|&pos| !deletes(&change.changes, pos));
            self.map_view_state(&change.changes, &change.text_after);
            for pos in &mut self.autoclosed {
                *pos = change.changes.map(*pos, Assoc::After);
            }
            changed = true;
        }
        if changed {
            self.fold_settle();
        }
        let rope = self.buffer.rope().clone();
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

    // ---- commands -------------------------------------------------------------------------

    /// Run a registered command by VS Code id. `Ok(false)` if the id is not an editor command.
    pub fn run(&mut self, id: &str, args: &Args) -> Result<bool, EditorError> {
        let Some(cmd) = find_command(id) else {
            return Ok(false);
        };
        let before = self.selections.clone();
        self.composing = false;
        let version = self.buffer.version();
        let moves = matches!(cmd.kind, CommandKind::Movement | CommandKind::FindMatch);
        if moves || cmd.kind == CommandKind::CursorHistory {
            self.buffer.break_undo_group();
        }
        (cmd.run)(self, args)?;
        if cmd.kind != CommandKind::FindMatch {
            self.find_session = None;
        }
        let moved = self.selections != before;
        // Find-as-you-type searches from where the user last put the cursor or edited.
        let is_find = crate::find::FIND_COMMANDS.contains(&cmd.meta.id.0);
        if !is_find && (moved || self.buffer.version() != version) {
            self.find.start = self.selections.primary().head;
        }
        if moves && moved {
            let now = std::mem::replace(&mut self.selections, before);
            self.push_cursor_history();
            self.selections = now;
            self.autoclosed.clear();
        }
        // Backstop: no command may leave an offset outside the text or inside a char.
        self.selections = clip_selections(self.rope(), &self.selections);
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
            Op::Insert(_) => {}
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
