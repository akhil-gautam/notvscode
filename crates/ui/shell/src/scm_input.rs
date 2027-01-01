//! The Source Control input (`scm.inputBox`): a simple-widget code editor on the commit
//! message, as VS Code's `SCMInputWidget` (WB `_ye`), with its value and history
//! (`SCMInput`, `HistoryNavigator2`, `SCMInputHistory` under `scm.history`), the git
//! extension's checks of it (`validateInput`, `git.inputValidation` diagnostics and their
//! hard-wrap quick fixes), its height from the wrapped row count, and its placeholder from
//! the live `scm.acceptInput` keybinding.
//!
//! The input is not a document: it has no language server, syntax tree, file watcher,
//! session entry, completion index or lens, inlay, blame or decoration state.
use std::collections::VecDeque;
use std::ops::Range;

/// `HistoryNavigator2(…, 100)`: entries per repository.
pub const HISTORY_CAPACITY: usize = 100;
/// The workspace storage key of the histories (`SCMInputHistory`).
pub const HISTORY_STORAGE_KEY: &str = "scm.history";
/// The provider label the git extension registers (`scm.createSourceControl("git", "Git")`).
pub const GIT_PROVIDER_LABEL: &str = "Git";
/// The widget's validation delayer (`Cc(200)`).
pub const VALIDATION_DELAY: std::time::Duration = std::time::Duration::from_millis(200);
/// `padding: {top: 2, bottom: 2}`.
pub const INPUT_PADDING_Y: f32 = 2.;
/// What the button that has AI write the message takes of the input's width.
pub const MESSAGE_BUTTON: f32 = 24.;
/// `lineDecorationsWidth: 6`.
pub const INPUT_DECORATIONS_WIDTH: f32 = 6.;
/// `getContentHeight`'s line counts: 1..50, a non-number means 1 (min) and 10 (max).
pub const MIN_LINES: (u32, u32) = (1, 50);
pub const DEFAULT_MIN_LINES: u32 = 1;
pub const DEFAULT_MAX_LINES: u32 = 10;
/// The validation popup's Close button (nls 23784).
pub const VALIDATION_CLOSE: &str = "Close";
/// git `validateInput` during a rebase.
pub const REBASE_WARNING: &str = "It's not possible to change the commit message in the middle of a rebase. Please complete the rebase operation and use interactive rebase instead.";
pub const EMPTY_MESSAGE_WARNING: &str =
    "Current commit message only contains whitespace characters";
/// `git.inputValidation` code actions (GE `Ly`).
pub const CLEAR_WHITESPACE: &str = "Clear whitespace characters";
pub const HARD_WRAP_LINE: &str = "Hard wrap line";
pub const HARD_WRAP_ALL_LINES: &str = "Hard wrap all lines";

/// How a value set from outside places the caret (`SCMInputChangeReason`): `PreviousHistory`
/// at the start, anything else at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetReason {
    Other,
    PreviousHistory,
    NextHistory,
}

/// VS Code `HistoryNavigator2`: a list with no repeated values, a cursor, and room for
/// `capacity` entries (the oldest go first). Never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryNavigator {
    entries: VecDeque<String>,
    cursor: usize,
    capacity: usize,
}

impl HistoryNavigator {
    /// `new HistoryNavigator2(history, capacity)`: the first value, then each other `add`ed
    /// (`[""]` when `history` is empty, which the bundle never passes).
    pub fn new(history: Vec<String>, capacity: usize) -> Self {
        let mut values = history.into_iter();
        let first = values.next().unwrap_or_default();
        let mut nav = Self {
            entries: VecDeque::from([first]),
            cursor: 0,
            capacity: capacity.max(1),
        };
        for v in values {
            nav.add(v);
        }
        nav
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(String::as_str)
    }

    fn last(&self) -> usize {
        self.entries.len() - 1
    }

    /// Takes out every entry but the last that equals `value` (`_deleteFromList`), keeping
    /// the cursor on its entry.
    fn delete_older(&mut self, value: &str) {
        let last = self.last();
        let mut i = 0;
        let mut kept_last = last;
        while i < kept_last {
            if self.entries[i] == value {
                self.entries.remove(i);
                kept_last -= 1;
                if self.cursor > i {
                    self.cursor -= 1;
                }
            } else {
                i += 1;
            }
        }
    }

    /// `add`: `value` becomes the last entry and the cursor goes to it; an older equal entry
    /// goes, and the oldest go past the capacity.
    pub fn add(&mut self, value: String) {
        self.entries.push_back(value);
        let v = self.entries.back().cloned().unwrap_or_default();
        self.delete_older(&v);
        while self.entries.len() > self.capacity {
            self.entries.pop_front();
        }
        self.cursor = self.last();
    }

    /// `replaceLast`: the last entry becomes `value` (an older equal entry goes); returns the
    /// value it had (`value` itself when it was already that).
    pub fn replace_last(&mut self, value: String) -> String {
        let last = self.last();
        if self.entries[last] == value {
            return value;
        }
        let old = std::mem::replace(&mut self.entries[last], value.clone());
        self.delete_older(&value);
        old
    }

    pub fn is_at_end(&self) -> bool {
        self.cursor == self.last()
    }

    pub fn current(&self) -> &str {
        &self.entries[self.cursor]
    }

    pub fn move_previous(&mut self) -> &str {
        self.cursor = self.cursor.saturating_sub(1);
        self.current()
    }

    pub fn move_next(&mut self) -> &str {
        if self.cursor < self.last() {
            self.cursor += 1;
        }
        self.current()
    }

    pub fn has(&self, value: &str) -> bool {
        self.entries.iter().any(|e| e == value)
    }

    pub fn reset_cursor(&mut self) {
        self.cursor = self.last();
    }
}

impl Default for HistoryNavigator {
    fn default() -> Self {
        Self::new(vec![String::new()], HISTORY_CAPACITY)
    }
}

/// One repository's input (`SCMInput`): its history, which holds the value it shows as its
/// last entry or where the cursor is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputHistory {
    pub nav: HistoryNavigator,
    /// `didChangeHistory`: a value was set from outside or saved since the last write.
    pub changed: bool,
}

impl InputHistory {
    /// `setValue(value, false)` from `old`: `old` becomes the last entry and `value` is
    /// added (git after a commit, Undo Last Commit, a rebase).
    pub fn set_value(&mut self, old: &str, value: &str) {
        self.nav.replace_last(old.to_string());
        self.nav.add(value.to_string());
        self.changed = true;
    }

    /// `saveValue`: the shown text into the last entry.
    pub fn save_value(&mut self, value: &str) {
        let old = self.nav.replace_last(value.to_string());
        self.changed = self.changed || old != value;
    }

    /// `showPreviousHistoryValue` from the shown `value`: the value to show, or `None` when
    /// it is the one shown.
    pub fn previous(&mut self, value: &str) -> Option<String> {
        if self.nav.is_at_end() {
            self.save_value(value);
        } else if !self.nav.has(value) {
            self.save_value(value);
            self.nav.reset_cursor();
        }
        let v = self.nav.move_previous().to_string();
        (v != value).then_some(v)
    }

    /// `showNextHistoryValue` from the shown `value`.
    pub fn next(&mut self, value: &str) -> Option<String> {
        if self.nav.is_at_end() {
            return None;
        }
        if !self.nav.has(value) {
            self.save_value(value);
            self.nav.reset_cursor();
        }
        let v = self.nav.move_next().to_string();
        (v != value).then_some(v)
    }
}

/// The window's inputs by repository (`SCMInputHistory.histories`: provider label, then root
/// URI), as stored for the folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputHistories {
    pub entries: Vec<(String, String, InputHistory)>,
}

impl InputHistories {
    /// The stored `[[label, rootUri, entries[]], ...]`; anything else is no history.
    pub fn from_json(text: &str) -> Self {
        let Ok(serde_json::Value::Array(rows)) = serde_json::from_str::<serde_json::Value>(text)
        else {
            return Self::default();
        };
        let entries = rows
            .iter()
            .filter_map(|row| {
                let row = row.as_array()?;
                let label = row.first()?.as_str()?.to_string();
                let root = row.get(1)?.as_str()?.to_string();
                let values: Vec<String> = row
                    .get(2)?
                    .as_array()?
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect();
                (!values.is_empty()).then(|| {
                    (
                        label,
                        root,
                        InputHistory {
                            nav: HistoryNavigator::new(values, HISTORY_CAPACITY),
                            changed: false,
                        },
                    )
                })
            })
            .collect();
        Self { entries }
    }

    /// `saveToStorage`: every history but one that is only `[""]`.
    pub fn to_json(&self) -> String {
        let rows: Vec<serde_json::Value> = self
            .entries
            .iter()
            .filter(|(_, _, h)| !(h.nav.len() == 1 && h.nav.current().is_empty()))
            .map(|(label, root, h)| {
                serde_json::json!([label, root, h.nav.entries().collect::<Vec<_>>()])
            })
            .collect();
        serde_json::Value::Array(rows).to_string()
    }

    /// `getHistory`: the repository's input, made `[""]` when it has none.
    pub fn get(&mut self, label: &str, root: &str) -> &mut InputHistory {
        let at = match self
            .entries
            .iter()
            .position(|(l, r, _)| l == label && r == root)
        {
            Some(at) => at,
            None => {
                self.entries
                    .push((label.to_string(), root.to_string(), InputHistory::default()));
                self.entries.len() - 1
            }
        };
        &mut self.entries[at].2
    }

    pub fn find(&self, label: &str, root: &str) -> Option<&InputHistory> {
        self.entries
            .iter()
            .find(|(l, r, _)| l == label && r == root)
            .map(|(_, _, h)| h)
    }

    /// Whether any history changed since the last write.
    pub fn changed(&self) -> bool {
        self.entries.iter().any(|(_, _, h)| h.changed)
    }

    pub fn mark_saved(&mut self) {
        for (_, _, h) in &mut self.entries {
            h.changed = false;
        }
    }
}

/// `getContentHeight`: the content height (wrapped rows, plus the 2 px paddings) clamped
/// between the line count settings' heights. `min_lines` / `max_lines` are the settings'
/// values when they are numbers.
pub fn content_height(
    rows: u32,
    line_height: f32,
    min_lines: Option<f64>,
    max_lines: Option<f64>,
) -> f32 {
    let pad = INPUT_PADDING_Y * 2.;
    let lines = |v: Option<f64>, default: u32| {
        v.map_or(default as f64, |n| {
            n.clamp(MIN_LINES.0 as f64, MIN_LINES.1 as f64)
        })
    };
    let min = lines(min_lines, DEFAULT_MIN_LINES) as f32 * line_height + pad;
    let max = lines(max_lines, DEFAULT_MAX_LINES) as f32 * line_height + pad;
    let content = rows.max(1) as f32 * line_height + pad;
    // `Br(value, min, max)`: `Math.min(Math.max(value, min), max)`.
    content.max(min).min(max)
}

/// `_getEditorLineHeight`: `Math.round(fontSize * 1.5)`.
pub fn line_height_for(font_size: f32) -> f32 {
    (font_size as f64 * 1.5).round() as f32
}

/// What a `git.inputValidation` diagnostic is about (its `code`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputCheck {
    EmptyMessage,
    LineLength,
}

/// A `git.inputValidation` diagnostic: a warning over a byte range of the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDiagnostic {
    pub range: Range<usize>,
    /// The line it is on (the first line for the whole-text one).
    pub line: usize,
    pub message: String,
    pub check: InputCheck,
}

/// The input validation settings (`git.inputValidation*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidationSettings {
    pub enabled: bool,
    /// `git.inputValidationLength` (package default 72).
    pub length: usize,
    /// `git.inputValidationSubjectLength` (package default 50; `null` takes `length`).
    pub subject_length: Option<usize>,
}

impl Default for ValidationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            length: 72,
            subject_length: Some(50),
        }
    }
}

impl ValidationSettings {
    fn limit(&self, line: usize) -> usize {
        if line == 0 {
            self.subject_length.unwrap_or(self.length)
        } else {
            self.length
        }
    }
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// The lines of `text` (split at `\n`, a `\r` before it is the line break's) with their byte
/// ranges, as `TextDocument.lineAt` sees them.
fn lines(text: &str) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
    let mut start = 0;
    let mut done = false;
    let mut n = 0;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let (end, next) = match text[start..].find('\n') {
            Some(i) => (start + i, Some(start + i + 1)),
            None => (text.len(), None),
        };
        let end = if text[start..end].ends_with('\r') {
            end - 1
        } else {
            end
        };
        let item = (n, start..end);
        n += 1;
        match next {
            Some(next) => start = next,
            None => done = true,
        }
        Some(item)
    })
}

/// GE `onDidChangeTextDocument` of the input validator: nothing while off; one diagnostic over
/// the whole text when it is only whitespace (`/^\s+$/`, so not `""`); else one per line
/// longer than its limit (the subject's for the first line). Lengths are UTF-16 units.
pub fn input_diagnostics(text: &str, settings: &ValidationSettings) -> Vec<InputDiagnostic> {
    if !settings.enabled {
        return Vec::new();
    }
    if !text.is_empty() && text.chars().all(char::is_whitespace) {
        return vec![InputDiagnostic {
            range: 0..text.len(),
            line: 0,
            message: EMPTY_MESSAGE_WARNING.to_string(),
            check: InputCheck::EmptyMessage,
        }];
    }
    lines(text)
        .filter_map(|(n, range)| {
            let limit = settings.limit(n);
            let len = utf16_len(&text[range.clone()]);
            (len > limit).then(|| {
                let over = len - limit;
                let message = if over == 1 {
                    format!("{over} character over {limit} in current line")
                } else {
                    format!("{over} characters over {limit} in current line")
                };
                InputDiagnostic {
                    range,
                    line: n,
                    message,
                    check: InputCheck::LineLength,
                }
            })
        })
        .collect()
}

/// GE `wrapTextDocumentLine`: `line` trimmed, cut at the last space at or before `limit`
/// units from where the piece starts (when that is after the start), else at the next space
/// after that point, else the rest. Positions are UTF-16 units, as in JS.
pub fn wrap_line(line: &str, limit: usize) -> Vec<String> {
    let units: Vec<u16> = line.trim().encode_utf16().collect();
    let space = b' ' as u16;
    let mut out = Vec::new();
    let mut l = 0;
    let piece = |a: usize, b: usize| String::from_utf16_lossy(&units[a..b]);
    while units.len() - l > limit {
        // `lastIndexOf(" ", l + limit)`: the last space at or before that index.
        let from = (l + limit).min(units.len() - 1);
        let last = units[..=from].iter().rposition(|&u| u == space);
        match last {
            Some(u) if u > l => {
                out.push(piece(l, u));
                l = u + 1;
            }
            _ => match units[(l + limit).min(units.len())..]
                .iter()
                .position(|&u| u == space)
            {
                Some(i) => {
                    let f = l + limit + i;
                    out.push(piece(l, f));
                    l = f + 1;
                }
                None => {
                    out.push(piece(l, units.len()));
                    l = units.len();
                }
            },
        }
    }
    if l < units.len() {
        out.push(piece(l, units.len()));
    }
    out
}

/// A quick fix the input offers at a position (GE `provideCodeActions`): a title and the
/// edits it makes, byte ranges into the text with their new text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputFix {
    pub title: &'static str,
    pub edits: Vec<(Range<usize>, String)>,
}

/// The quick fixes for the diagnostics whose range contains `at` (a byte range of the
/// selection): Clear whitespace characters; Hard wrap line, with Hard wrap all lines when two
/// or more lines are too long.
pub fn input_fixes(
    text: &str,
    diagnostics: &[InputDiagnostic],
    at: Range<usize>,
    settings: &ValidationSettings,
) -> Vec<InputFix> {
    let wrap = |d: &InputDiagnostic| {
        (
            d.range.clone(),
            wrap_line(&text[d.range.clone()], settings.limit(d.line)).join("\n"),
        )
    };
    let long: Vec<&InputDiagnostic> = diagnostics
        .iter()
        .filter(|d| d.check == InputCheck::LineLength)
        .collect();
    let all = (long.len() >= 2).then(|| InputFix {
        title: HARD_WRAP_ALL_LINES,
        edits: long.iter().map(|d| wrap(d)).collect(),
    });
    let mut out = Vec::new();
    for d in diagnostics
        .iter()
        .filter(|d| d.range.start <= at.start && at.end <= d.range.end)
    {
        match d.check {
            InputCheck::EmptyMessage => out.push(InputFix {
                title: CLEAR_WHITESPACE,
                edits: vec![(d.range.clone(), String::new())],
            }),
            InputCheck::LineLength => {
                out.push(InputFix {
                    title: HARD_WRAP_LINE,
                    edits: vec![wrap(d)],
                });
                out.extend(all.clone());
            }
        }
    }
    out
}

// ---- the input in the window ----

use crate::{
    documents::update_workbench,
    globals::{ThemeExt, ThemeGlobal},
    layout as l,
    scm_view::ScmView,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, Context, Entity, SharedString, Task, Window, deferred, div, prelude::*, px,
};
use nv_editor::{Editor, EditorOptions, TextEdit};
use nv_editor_view::{EditorEvent, EditorStyle, EditorView, SimpleWidget};
use nv_icons::{Icon, icon};
use nv_scm::RebaseCommit;
use nv_settings::{Ruler, WordWrap};
use nv_text::{Buffer, Rope, SelRange, Selections};
use std::cell::RefCell;
use std::path::PathBuf;

/// The quick-fix menu's row ids carry the fix's index.
pub const FIX_MENU_ID: &str = "scm.input.fix:";

/// The index of a quick-fix row of the input's menu.
pub fn parse_fix_id(id: &str) -> Option<usize> {
    id.strip_prefix(FIX_MENU_ID)?.parse().ok()
}

/// The settings the input is styled and sized by (read when the settings change).
#[derive(Clone, Debug, PartialEq)]
pub struct InputSettings {
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    /// `scm.inputMinLineCount` / `scm.inputMaxLineCount` when they are numbers.
    pub min_lines: Option<f64>,
    pub max_lines: Option<f64>,
    /// `git.showCommitInput`.
    pub show: bool,
    pub validation: ValidationSettings,
    /// `editor.wordWrap` and `editor.rulers` from a `[scminput]` block, else "on" and none.
    pub word_wrap: WordWrap,
    pub rulers: Vec<Ruler>,
    pub cursor_blinks: bool,
}

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            font_family: ".SystemUIFont".into(),
            font_size: 13.,
            line_height: 20.,
            min_lines: None,
            max_lines: None,
            show: true,
            validation: ValidationSettings::default(),
            word_wrap: WordWrap::On,
            rulers: Vec::new(),
            cursor_blinks: true,
        }
    }
}

/// The input's state in the window (the editor itself is [`ScmView::input`]).
#[derive(Default)]
pub struct ScmInputState {
    /// The folder [`Self::histories`] were read for.
    loaded_for: Option<Option<PathBuf>>,
    pub(crate) histories: InputHistories,
    /// The root URI of the repository the input shows.
    pub(crate) repo: Option<String>,
    /// The stopped rebase's commit last seen (the extension's `_rebaseCommit`).
    rebase: Option<RebaseCommit>,
    /// The provider's validation message (`validation`), and whether its popup shows (only
    /// with the text focused: `scmInputHasValidationMessage`).
    pub(crate) validation: Option<&'static str>,
    pub(crate) validation_shown: bool,
    validation_task: Option<Task<()>>,
    /// The `git.inputValidation` diagnostics of the text, replaced on each change, and how
    /// many times they were.
    pub(crate) diagnostics: Vec<InputDiagnostic>,
    diagnostics_generation: u64,
    /// The quick fixes the open menu offers.
    offered_fixes: Vec<InputFix>,
    pub(crate) settings: InputSettings,
    /// The box's content height last laid out, and whether the text was empty then: the
    /// window redraws when either changes.
    height: f32,
    empty: bool,
    /// The editor's version last checked.
    version: u64,
    /// The placeholder, built when the keymap or the status changes (keymap revision, scm
    /// stamp, text).
    placeholder: RefCell<Option<(u64, u64, SharedString)>>,
    /// The provider's `commitTemplate` last applied (the widget's `h`; "" for a repository
    /// just shown), what it was read from, and the read under way.
    pub(crate) template: String,
    template_cache: Option<nv_scm::input::TemplateCache>,
    pub(crate) template_task: Option<Task<()>>,
    /// Bumped when a template is set from elsewhere (a commit's cleanup): a read started
    /// before lands nothing.
    pub(crate) template_generation: u64,
    /// The problem the hover shows, and the wait for the hover delay.
    hover: Option<InputHover>,
    hover_task: Option<Task<()>>,
    /// The input of each repository of the folder that is away (lost from status, or the
    /// workspace restricted), by root URI: VS Code keeps one text model and one
    /// `_rebaseCommit` per repository, so its text, undo stack and edited history entry
    /// come back with it. At most one per root; emptied when the folder changes.
    kept: std::collections::HashMap<String, KeptInput>,
    /// How many times a settings change restyled the input (for tests).
    style_sets: usize,
    /// While `Some` (a test holds them), a finished template read waits for its sender here
    /// before it lands.
    held_reads: Option<Vec<futures::channel::oneshot::Sender<()>>>,
}

/// A repository's input while another repository (or none) is shown.
struct KeptInput {
    editor: Editor,
    rebase: Option<RebaseCommit>,
    template: String,
    template_cache: Option<nv_scm::input::TemplateCache>,
}

/// The input's hover: a `git.inputValidation` problem (the hover contribution's marker part).
#[derive(Clone, Debug, PartialEq, Eq)]
struct InputHover {
    range: Range<usize>,
    message: String,
    /// `(code)`: git's problems have a code and no source.
    details: String,
    /// What it is about: the repository whose input it was shown over and the diagnostics
    /// it came from ([`ScmInputState::diagnostics_generation`]). Shown only while both are
    /// the current ones.
    repo: Option<String>,
    generation: u64,
    /// Shown by Show Hover with the caret here: a caret move hides it (as VS Code hides a
    /// keyboard hover on a cursor change). `None` for the pointer's hover.
    caret: Option<usize>,
}

impl InputCheck {
    /// The diagnostic's `code`.
    pub fn code(self) -> &'static str {
        match self {
            InputCheck::EmptyMessage => "empty_message",
            InputCheck::LineLength => "line_length",
        }
    }
}

/// An editor on `text` for the input: plain text, no language.
fn input_editor(text: &str, read_only: bool) -> Editor {
    Editor::new(
        Buffer::from_rope(Rope::from_str(text)),
        None,
        EditorOptions {
            read_only,
            scroll_beyond_last_line: false,
            ..EditorOptions::default()
        },
    )
}

/// The git extension's `updateInputBoxPlaceholder` with the accept label filled in: the
/// head's short name when there is one (an unborn branch has its name), else none.
pub fn placeholder_text(label: &str, head_short_name: &str) -> String {
    if head_short_name.is_empty() {
        format!("Message ({label} to commit)")
    } else {
        format!("Message ({label} to commit on \"{head_short_name}\")")
    }
}

/// `scm.inputFontFamily` is the UI font ("default" or empty): no font list is needed.
fn input_font_is_default(setting: &str) -> bool {
    let v = setting.trim();
    v.is_empty() || v.eq_ignore_ascii_case("default")
}

/// `scm.inputFontFamily`: "editor" is `editor.fontFamily`, "default" (or empty) the UI font,
/// anything else a family as written (the first one available of a list).
pub fn input_font_family(setting: &str, editor_family: &str, available: &[String]) -> String {
    let v = setting.trim();
    if v.eq_ignore_ascii_case("editor") {
        crate::settings::resolve_font_family(editor_family, available)
    } else if input_font_is_default(v) {
        ".SystemUIFont".into()
    } else {
        let families = || {
            v.split(',')
                .map(|f| f.trim().trim_matches(|c| c == '\'' || c == '"').trim())
                .filter(|f| !f.is_empty())
        };
        families()
            .find_map(|f| {
                available
                    .iter()
                    .find(|a| a.eq_ignore_ascii_case(f))
                    .cloned()
            })
            .or_else(|| families().next().map(str::to_string))
            .unwrap_or_else(|| ".SystemUIFont".into())
    }
}

impl Workbench {
    /// The input's editor, once the Source Control view was made.
    pub fn scm_input(&self) -> Option<&Entity<EditorView>> {
        self.scm.view.as_ref().map(|v| &v.input)
    }

    /// The input had the keyboard focus at the last frame (its view's cached flag): for work
    /// that runs without a window, such as the validation timer.
    pub fn scm_input_has_focus(&self, cx: &App) -> bool {
        self.scm_input()
            .is_some_and(|v| v.read(cx).contains_focus())
    }

    /// How many times a settings change restyled the input (for tests).
    #[doc(hidden)]
    pub fn scm_input_style_sets_for_test(&self) -> usize {
        self.scm.input.style_sets
    }

    /// Hold the template reads that finish from now (`true`), or let the held ones land
    /// (`false`), for a test of what lands after what.
    #[doc(hidden)]
    pub fn hold_template_reads_for_test(&mut self, hold: bool) {
        if hold {
            self.scm.input.held_reads.get_or_insert_with(Vec::new);
        } else {
            for tx in self.scm.input.held_reads.take().into_iter().flatten() {
                let _ = tx.send(());
            }
        }
    }

    /// How many times the open repository's system config was asked for (for tests).
    #[doc(hidden)]
    pub fn scm_system_config_lookups_for_test(&self) -> usize {
        self.scm
            .system_config
            .as_ref()
            .map_or(0, |(_, s)| s.lookups_for_test())
    }

    /// A template read is under way (for tests: wait for it to land).
    #[doc(hidden)]
    pub fn scm_input_template_read_running_for_test(&self) -> bool {
        self.scm.input.template_task.is_some()
    }

    /// How many repositories' input states are kept while they are away (for tests).
    #[doc(hidden)]
    pub fn scm_input_kept_count(&self) -> usize {
        self.scm.input.kept.len()
    }

    /// The message the input's hover shows (a `git.inputValidation` problem under the
    /// pointer or, with Show Hover, the caret).
    #[doc(hidden)]
    pub fn scm_input_hover(&self) -> Option<&str> {
        self.scm_input_hover_shown().map(|h| h.message.as_str())
    }

    /// The hover, while it is about the input's current repository and diagnostics.
    fn scm_input_hover_shown(&self) -> Option<&InputHover> {
        let input = &self.scm.input;
        input
            .hover
            .as_ref()
            .filter(|h| h.repo == input.repo && h.generation == input.diagnostics_generation)
    }

    /// The first problem whose range holds `offset` (`MarkerHoverParticipant`: start and end
    /// included).
    fn scm_input_problem_at(&self, offset: usize) -> Option<InputHover> {
        self.scm
            .input
            .diagnostics
            .iter()
            .find(|d| d.range.start <= offset && offset <= d.range.end)
            .map(|d| InputHover {
                range: d.range.clone(),
                message: d.message.clone(),
                details: format!("({})", d.check.code()),
                repo: self.scm.input.repo.clone(),
                generation: self.scm.input.diagnostics_generation,
                caret: None,
            })
    }

    /// The pointer rests over `offset` of the input (`None`: it left the text): after
    /// `editor.hover.delay`, the problem there.
    fn scm_input_hover_mouse(
        &mut self,
        offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.settings.settings().editor.hover.clone();
        let problem = offset
            .filter(|_| settings.enabled)
            .and_then(|o| self.scm_input_problem_at(o));
        let Some(problem) = problem else {
            self.scm_input_hide_hover(cx);
            return;
        };
        if self.scm.input.hover.as_ref() == Some(&problem) {
            self.scm.input.hover_task = None;
            return;
        }
        let delay = std::time::Duration::from_millis(settings.delay);
        self.scm.input.hover_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            update_workbench(&this, cx, move |wb, _, cx| {
                wb.scm.input.hover_task = None;
                // Still a problem of the text (no edit, check or swap came in between).
                if problem.generation == wb.scm.input.diagnostics_generation
                    && problem.repo == wb.scm.input.repo
                {
                    wb.scm.input.hover = Some(problem);
                    cx.notify();
                }
            })
            .await;
        }));
    }

    /// `editor.action.showHover` in the input: the problem at the caret, now.
    pub(crate) fn scm_input_show_hover(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.scm_input() else { return };
        let head = view.read(cx).editor().selections().primary().head;
        self.scm.input.hover_task = None;
        self.scm.input.hover = self.scm_input_problem_at(head).map(|h| InputHover {
            caret: Some(head),
            ..h
        });
        cx.notify();
    }

    fn scm_input_hide_hover(&mut self, cx: &mut Context<Self>) {
        self.scm.input.hover_task = None;
        if self.scm.input.hover.take().is_some() {
            cx.notify();
        }
    }

    /// The input has the keyboard focus now (read from the window): what command routing
    /// asks, since a command can run before the frame that would refresh the cached flag.
    pub fn scm_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.scm_input()
            .is_some_and(|v| v.read(cx).contains_focus_in(window, cx))
    }

    /// The input's text: the editor's, or before the view exists the value its history keeps.
    pub fn scm_input_text(&self, cx: &App) -> String {
        match self.scm_input() {
            Some(v) => v.read(cx).editor().text(),
            None => self
                .scm
                .input
                .repo
                .as_deref()
                .and_then(|r| self.scm.input.histories.find(GIT_PROVIDER_LABEL, r))
                .map(|h| h.nav.current().to_string())
                .unwrap_or_default(),
        }
    }

    /// The history of the repository the input shows.
    pub fn scm_input_history(&self) -> Option<&InputHistory> {
        let root = self.scm.input.repo.as_deref()?;
        self.scm.input.histories.find(GIT_PROVIDER_LABEL, root)
    }

    /// The `git.inputValidation` diagnostics of the input's text.
    pub fn scm_input_diagnostics(&self) -> &[InputDiagnostic] {
        &self.scm.input.diagnostics
    }

    /// The provider's validation message and whether its popup shows.
    pub fn scm_input_validation(&self) -> (Option<&'static str>, bool) {
        (self.scm.input.validation, self.scm.input.validation_shown)
    }

    fn scm_input_history_mut(&mut self) -> Option<&mut InputHistory> {
        let root = self.scm.input.repo.clone()?;
        Some(self.scm.input.histories.get(GIT_PROVIDER_LABEL, &root))
    }

    /// The input's content height (24 px for one line at the defaults), clamped by the line
    /// count settings: the box is 2 px taller (its border), the row 10 px.
    pub fn scm_input_height(&self, cx: &App) -> f32 {
        let rows = self.scm_input().map_or(1, |v| v.read(cx).content_rows());
        let s = &self.scm.input.settings;
        content_height(rows, s.line_height, s.min_lines, s.max_lines)
    }

    /// The commit input's placeholder (`updateInputBoxPlaceholder`), with the current
    /// keybinding label of `scm.acceptInput` (`lookupKeybinding(...).getLabel()`, else
    /// "Cmd+Enter").
    pub fn scm_placeholder(&self, cx: &App) -> String {
        let label = crate::watermark::keybinding_of("scm.acceptInput", cx)
            .unwrap_or_else(|| "Cmd+Enter".into());
        let name = self
            .scm
            .state()
            .map(|s| s.head.short_name())
            .unwrap_or_default();
        placeholder_text(&label, &name)
    }

    /// [`Self::scm_placeholder`], built again only when the keymap or the status changed.
    fn scm_placeholder_cached(&self, cx: &App) -> SharedString {
        let key = (crate::watermark::keymap_revision(cx), self.scm.stamp());
        let mut cache = self.scm.input.placeholder.borrow_mut();
        match &*cache {
            Some((r, s, text)) if (*r, *s) == key => text.clone(),
            _ => {
                let text: SharedString = self.scm_placeholder(cx).into();
                *cache = Some((key.0, key.1, text.clone()));
                text
            }
        }
    }

    /// The settings the input follows, as they are now.
    pub(crate) fn read_scm_input_settings(&self, cx: &mut App) -> InputSettings {
        let value = |k: &str| self.settings.value(k);
        let settings = self.settings.settings();
        let font_size = value("scm.inputFontSize")
            .and_then(|v| v.as_f64())
            .unwrap_or(13.) as f32;
        let family = value("scm.inputFontFamily")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "default".into());
        let editor_family = settings.editor.font_family.clone();
        // Only "editor" or a family as written looks at the installed fonts (the listing can
        // still be running: it is waited for).
        let font_family = if input_font_is_default(&family) {
            ".SystemUIFont".to_string()
        } else {
            crate::settings::with_font_names(cx, |names| {
                input_font_family(&family, &editor_family, names)
            })
        };
        let validation = ValidationSettings {
            enabled: match value("git.inputValidation") {
                Some(serde_json::Value::Bool(b)) => b,
                // The settings' old string form (`migrateInputValidationSettings`).
                Some(serde_json::Value::String(s)) => s != "off",
                _ => false,
            },
            length: value("git.inputValidationLength")
                .and_then(|v| v.as_u64())
                .unwrap_or(72) as usize,
            subject_length: match value("git.inputValidationSubjectLength") {
                Some(serde_json::Value::Null) => None,
                Some(v) => v.as_u64().map(|n| n as usize).or(Some(50)),
                None => Some(50),
            },
        };
        // `_getEditorLanguageConfiguration`: only a `[scminput]` block's values count.
        let wraps = self
            .settings
            .has_language_override("scminput", "editor.wordWrap");
        let rules = self
            .settings
            .has_language_override("scminput", "editor.rulers");
        let scoped = (wraps || rules).then(|| self.settings.for_language("scminput"));
        InputSettings {
            font_family,
            font_size,
            line_height: line_height_for(font_size),
            min_lines: value("scm.inputMinLineCount").and_then(|v| v.as_f64()),
            max_lines: value("scm.inputMaxLineCount").and_then(|v| v.as_f64()),
            show: value("git.showCommitInput")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            validation,
            word_wrap: match &scoped {
                Some(s) if wraps => s.editor.word_wrap,
                _ => WordWrap::On,
            },
            rulers: match &scoped {
                Some(s) if rules => s.editor.display.rulers.clone(),
                _ => Vec::new(),
            },
            cursor_blinks: crate::settings::cursor_blinks(settings),
        }
    }

    /// The input's editor style: the simple widget's options (WB `getEditorConstructionOptions`)
    /// on the input colours, with the input font.
    pub(crate) fn scm_input_style(&self, cx: &App) -> EditorStyle {
        let s = &self.scm.input.settings;
        let t = cx.theme();
        let mut style = EditorStyle::from_theme(&cx.global::<ThemeGlobal>().0);
        style.font_family = s.font_family.clone().into();
        style.font_size = px(s.font_size);
        style.line_height = px(s.line_height);
        let background = color(t, "input.background");
        style.background = background;
        style.gutter_background = Some(background);
        style.foreground = color(t, "input.foreground");
        style.minimap = None;
        style.folding = false;
        style.glyph_margin = false;
        style.word_wrap = s.word_wrap;
        style.render_whitespace = nv_settings::RenderWhitespace::None;
        style.guides.indentation = false;
        style.guides.highlight_active = false;
        style.brackets.enabled = false;
        // One fixed set of display settings (the simple widget's and the SCM overrides), plus
        // only the cursor options S-4 follows: the user's other `editor.*` display settings
        // are a document editor's, not the input's.
        let user = &self.settings.settings().editor.display;
        let mut display = nv_settings::DisplaySettings {
            cursor_style: user.cursor_style,
            cursor_width: user.cursor_width,
            ..nv_settings::DisplaySettings::default()
        };
        display.line_numbers = nv_settings::LineNumbers::Off;
        display.folding = false;
        display.rulers = s.rulers.clone();
        display.render_line_highlight = nv_settings::RenderLineHighlight::None;
        display.selection_highlight = false;
        display.scroll_beyond_last_line = false;
        display.wrapping_indent = nv_settings::WrappingIndent::None;
        display.wrapping_strategy = nv_settings::WrappingStrategy::Advanced;
        display.sticky_scroll.enabled = false;
        style.display = display;
        style.simple = Some(SimpleWidget {
            line_decorations_width: INPUT_DECORATIONS_WIDTH,
        });
        style
    }

    /// The input's editor, made with the Source Control view.
    pub(crate) fn new_scm_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        self.scm.input.settings = self.read_scm_input_settings(cx);
        let style = self.scm_input_style(cx);
        let text = self.scm_input_text(cx);
        let read_only = self.scm_commit_running();
        let blinks = self.scm.input.settings.cursor_blinks;
        self.scm.input.empty = text.is_empty();
        cx.new(|cx| {
            let mut view = EditorView::new(input_editor(&text, read_only), style, window, cx);
            view.set_cursor_blinking(blinks, cx);
            view
        })
    }

    /// The settings changed: restyle and resize the input, and check its text again.
    pub(crate) fn scm_input_settings_changed(&mut self, cx: &mut Context<Self>) {
        // Without the view nothing shows them: the view reads them when it is made.
        let Some(view) = self.scm_input().cloned() else {
            return;
        };
        let settings = self.read_scm_input_settings(cx);
        let validation_changed = settings.validation != self.scm.input.settings.validation;
        self.scm.input.settings = settings;
        let style = self.scm_input_style(cx);
        let blinks = self.scm.input.settings.cursor_blinks;
        // A restyle drops the shaped lines: only for a setting the input uses.
        if *view.read(cx).style() != style {
            self.scm.input.style_sets += 1;
            view.update(cx, |v, cx| v.set_style(style, cx));
        }
        view.update(cx, |v, cx| v.set_cursor_blinking(blinks, cx));
        if validation_changed {
            self.scm_input_check(cx);
        }
        cx.notify();
    }

    /// A Commit operation runs or waits its turn (its message is taken): the input is
    /// read-only (`inputBox.enabled`).
    fn scm_commit_running(&self) -> bool {
        let commit = Some(crate::scm_sync::LocalOp::Commit);
        self.scm.local_op == commit || self.scm.queued_ops.iter().any(|q| q.local == commit)
    }

    /// Follow [`Self::scm_commit_running`] (`readOnly = !enabled`).
    pub(crate) fn scm_input_sync_enabled(&mut self, cx: &mut Context<Self>) {
        let read_only = self.scm_commit_running();
        if let Some(view) = self.scm_input().cloned()
            && view.read(cx).editor().options.read_only != read_only
        {
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| ed.options.read_only = read_only)
            });
        }
    }

    /// The repository's status changed: the input shows that repository's value, and the
    /// rebase's commit message while a rebase is stopped.
    pub(crate) fn sync_scm_input(&mut self, cx: &mut Context<Self>) {
        self.scm_input_sync_repository(cx);
        // A queued Commit forgotten with its repository gives the input back.
        self.scm_input_sync_enabled(cx);
        self.scm_input_sync_rebase(cx);
        self.scm_input_refresh_template(cx);
    }

    /// git's `updateModelState` sets `commitTemplate = await getInputTemplate()` on every
    /// status (GE 550300 / 550922), whatever the input holds, and the widget's autorun
    /// (WB 16882687) moves its last template on and puts a new one into an input that is
    /// empty or still shows the previous one. The files are read again only when one of them
    /// changed (the stamps), so an unchanged status costs a few `stat`s and no `git config`.
    fn scm_input_refresh_template(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = self.scm.repository().cloned() else {
            return;
        };
        if !self.scm.input.settings.show {
            return;
        }
        let mut cache = self.scm.input.template_cache.clone().unwrap_or_default();
        let system = match &self.scm.system_config {
            Some((root, system)) if root == repo.root() => system.clone(),
            _ => {
                let system = nv_scm::input::SystemConfig::default();
                self.scm.system_config = Some((repo.root().to_path_buf(), system.clone()));
                system
            }
        };
        let generation = self.scm.generation;
        let read_generation = self.scm.input.template_generation;
        let root = self.scm.input.repo.clone();
        let scope = self.git_log_scope();
        let read = cx.background_executor().spawn(async move {
            scope.run(|| {
                repo.input_template_cached(&mut cache, &system);
                cache
            })
        });
        let held = self.scm.input.held_reads.as_mut().map(|held| {
            let (tx, rx) = futures::channel::oneshot::channel();
            held.push(tx);
            rx
        });
        let window = self.window;
        self.scm.input.template_task = Some(cx.spawn(async move |this, cx| {
            let cache = read.await;
            if let Some(held) = held {
                let _ = held.await;
            }
            crate::documents::update_workbench_app(&this, window, cx, |wb, cx| {
                wb.scm.input.template_task = None;
                if wb.scm.generation != generation
                    || wb.scm.input.repo != root
                    || wb.scm.input.template_generation != read_generation
                {
                    return;
                }
                let template = cache.template().to_string();
                wb.scm.input.template_cache = Some(cache);
                wb.scm_input_apply_template(template, cx);
            })
            .await;
        }));
    }

    /// The widget's autorun: `v = h; h = template; b = value; b && b !== v || setValue(h)`,
    /// run only when the template changed. `h` moves on whatever the input holds.
    fn scm_input_apply_template(&mut self, template: String, cx: &mut Context<Self>) {
        // Before the view exists there is no widget to run it: the view's own sync does.
        if template == self.scm.input.template || self.scm_input().is_none() {
            return;
        }
        let previous = std::mem::replace(&mut self.scm.input.template, template.clone());
        let text = self.scm_input_text(cx);
        if text.is_empty() || text == previous {
            self.scm_input_set_value(&template, true, SetReason::Other, cx);
        }
    }

    /// Another repository (or none): the one that goes keeps its draft (`onWillSaveState`)
    /// and, while its folder is the window's, its editor (text, undo stack, selections),
    /// rebase commit and template; a repository that comes back gets those again, and one
    /// seen first shows its history's value with an undo history of its own (VS Code swaps
    /// the text model per repository; the view stays).
    fn scm_input_sync_repository(&mut self, cx: &mut Context<Self>) {
        let root = self
            .scm
            .repository()
            .map(|r| nv_lsp::path_to_uri(r.root()).as_str().to_string());
        if root == self.scm.input.repo && self.scm.input.loaded_for.as_ref() == Some(&self.folder) {
            return;
        }
        self.scm_input_save_state(cx);
        let same_folder = self.scm.input.loaded_for.as_ref() == Some(&self.folder);
        if !same_folder {
            // The folder's repositories left the workspace with it.
            self.scm.input.kept.clear();
            let stored = crate::folder::storage(cx)
                .and_then(|s| s.view_state(self.folder.as_deref(), HISTORY_STORAGE_KEY))
                .map(InputHistories::from_json);
            self.scm.input.histories = stored.unwrap_or_default();
            self.scm.input.loaded_for = Some(self.folder.clone());
        }
        let read_only = self.scm_commit_running();
        let back = root.as_ref().and_then(|r| self.scm.input.kept.remove(r));
        let (mut editor, rebase, template, template_cache) = match back {
            Some(k) => (k.editor, k.rebase, k.template, k.template_cache),
            None => {
                let value = match &root {
                    Some(r) => self
                        .scm
                        .input
                        .histories
                        .get(GIT_PROVIDER_LABEL, r)
                        .nav
                        .current()
                        .to_string(),
                    None => String::new(),
                };
                (input_editor(&value, read_only), None, String::new(), None)
            }
        };
        editor.options.read_only = read_only;
        let outgoing = self
            .scm_input()
            .cloned()
            .map(|view| view.update(cx, |v, cx| v.swap_editor(editor, cx)));
        // The repository that goes keeps its input, while its folder is the window's.
        if same_folder && let (Some(old), Some(editor)) = (self.scm.input.repo.take(), outgoing) {
            let kept = KeptInput {
                editor,
                rebase: self.scm.input.rebase.take(),
                template: std::mem::take(&mut self.scm.input.template),
                template_cache: self.scm.input.template_cache.take(),
            };
            self.scm.input.kept.insert(old, kept);
        }
        self.scm.input.repo = root;
        self.scm.input.rebase = rebase;
        self.scm.input.template = template;
        self.scm.input.template_cache = template_cache;
        self.scm.input.template_task = None;
        self.scm.input.validation = None;
        self.scm.input.validation_shown = false;
        self.scm.input.validation_task = None;
        // The hover was about the input that went.
        self.scm_input_hide_hover(cx);
        self.scm_input_check(cx);
        cx.notify();
    }

    /// The extension's `rebaseCommit` setter: a rebase that ends empties the input; a new
    /// rebase commit puts its message in.
    fn scm_input_sync_rebase(&mut self, cx: &mut Context<Self>) {
        let new = self.scm.state().and_then(|s| s.rebase_commit.clone());
        let old = std::mem::replace(&mut self.scm.input.rebase, new.clone());
        match (&old, &new) {
            (Some(_), None) => self.scm_input_set_value("", false, SetReason::Other, cx),
            (_, Some(n)) if old.as_ref().is_none_or(|o| o.hash != n.hash) => {
                let message = n.message.clone();
                self.scm_input_set_value(&message, false, SetReason::Other, cx)
            }
            _ => {}
        }
    }

    /// `SCMInput.setValue(value, transient, reason)`: a value set from outside. Unless
    /// `transient`, the shown text becomes the history's last entry and `value` is added.
    /// The editor takes it as one undoable edit, the caret at the start for the previous
    /// history value and at the end otherwise, revealed.
    pub fn scm_input_set_value(
        &mut self,
        value: &str,
        transient: bool,
        reason: SetReason,
        cx: &mut Context<Self>,
    ) {
        let old = self.scm_input_text(cx);
        if value == old {
            return;
        }
        if !transient && let Some(h) = self.scm_input_history_mut() {
            h.set_value(&old, value);
        }
        let Some(view) = self.scm_input().cloned() else {
            return;
        };
        let value = value.to_string();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                // A model edit lands whatever the editor's read-only state.
                let read_only = std::mem::replace(&mut ed.options.read_only, false);
                let len = ed.rope().len_bytes();
                ed.push_undo_stop();
                if let Err(err) = ed.apply_edits(&[TextEdit {
                    range: 0..len,
                    new_text: value,
                }]) {
                    tracing::warn!(%err, "the commit input could not take its value");
                }
                ed.push_undo_stop();
                ed.options.read_only = read_only;
                let at = match reason {
                    SetReason::PreviousHistory => 0,
                    _ => ed.rope().len_bytes(),
                };
                ed.set_selections(Selections::single(SelRange::cursor(at)));
                ed.reveal_offset_center_if_outside(at);
            })
        });
    }

    /// `scm.viewPreviousCommit` / `scm.forceViewPreviousCommit`.
    pub fn scm_input_show_previous(&mut self, cx: &mut Context<Self>) {
        let text = self.scm_input_text(cx);
        if let Some(v) = self.scm_input_history_mut().and_then(|h| h.previous(&text)) {
            self.scm_input_set_value(&v, true, SetReason::PreviousHistory, cx);
        }
    }

    /// `scm.viewNextCommit` / `scm.forceViewNextCommit`.
    pub fn scm_input_show_next(&mut self, cx: &mut Context<Self>) {
        let text = self.scm_input_text(cx);
        if let Some(v) = self.scm_input_history_mut().and_then(|h| h.next(&text)) {
            self.scm_input_set_value(&v, true, SetReason::NextHistory, cx);
        }
    }

    /// `scm.clearInput`: "" transiently (the history keeps what it had).
    pub fn scm_input_clear(&mut self, cx: &mut Context<Self>) {
        if self.scm.input.repo.is_some() {
            self.scm_input_set_value("", true, SetReason::Other, cx);
        }
    }

    /// `scm.clearValidation`.
    pub fn scm_input_clear_validation(&mut self, cx: &mut Context<Self>) {
        self.scm.input.validation = None;
        self.scm.input.validation_shown = false;
        cx.notify();
    }

    /// The popup's Close button: the message stays, its popup goes.
    fn scm_input_close_validation(&mut self, cx: &mut Context<Self>) {
        self.scm.input.validation_shown = false;
        cx.notify();
    }

    /// The state is saved (`onWillSaveState`): the shown text is kept as the last entry when
    /// the history is at its end, and the histories are written if any changed.
    pub(crate) fn scm_input_save_state(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.scm.input.loaded_for.clone() else {
            return;
        };
        if self.scm.input.repo.is_some() {
            let text = self.scm_input_text(cx);
            if let Some(h) = self.scm_input_history_mut()
                && h.nav.is_at_end()
            {
                h.save_value(&text);
            }
        }
        if !self.scm.input.histories.changed() {
            return;
        }
        let json = self.scm.input.histories.to_json();
        self.scm.input.histories.mark_saved();
        crate::folder::update_storage(cx, |s| {
            s.set_view_state(folder.as_deref(), HISTORY_STORAGE_KEY, json)
        });
    }

    /// The input took or lost the focus: the validation popup shows only while it has it.
    pub(crate) fn scm_input_focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        let shown = focused && self.scm.input.validation.is_some();
        if shown != self.scm.input.validation_shown {
            self.scm.input.validation_shown = shown;
            cx.notify();
        }
    }

    pub(crate) fn on_scm_input_event(
        &mut self,
        ev: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            EditorEvent::Changed => {
                let version = self
                    .scm_input()
                    .map_or(0, |v| v.read(cx).editor().version());
                if version != self.scm.input.version {
                    self.scm.input.version = version;
                    self.scm_input_hide_hover(cx);
                    self.scm_input_check(cx);
                } else if let Some(at) = self.scm.input.hover.as_ref().and_then(|h| h.caret) {
                    // Only the selection changed: a keyboard hover goes with a caret move.
                    let head = self
                        .scm_input()
                        .map(|v| v.read(cx).editor().selections().primary().head);
                    if head != Some(at) {
                        self.scm_input_hide_hover(cx);
                    }
                }
                self.scm_input_validate_later(window, cx);
                self.scm_input_relayout(cx);
            }
            EditorEvent::ContentHeightChanged => self.scm_input_relayout(cx),
            EditorEvent::MouseHover(offset) => self.scm_input_hover_mouse(*offset, window, cx),
            EditorEvent::ContextMenu(position) => {
                // The text input menu's rows (Undo, Redo, Cut, Copy, Paste, Select All): their
                // commands reach the input, which gets the focus back first.
                self.show_context_menu(
                    crate::context_menus::MenuRequest {
                        menu: crate::context_menus::TEXT_INPUT_CONTEXT,
                        keys: nv_keymap::ContextKeys::new(),
                        args: nv_command::Args::none(),
                        anchor: crate::context_menus::pointer_anchor(*position),
                        restore: crate::context_menus::Restore::Previous,
                        label_arg: None,
                        target: crate::context_menus::MenuTarget::Global,
                    },
                    window,
                    cx,
                );
            }
            _ => {}
        }
    }

    /// Redraw the row when the box's height or the placeholder's visibility changed (the
    /// bundle compares with the last `inputWidgetHeight`).
    fn scm_input_relayout(&mut self, cx: &mut Context<Self>) {
        let height = self.scm_input_height(cx);
        let empty = self
            .scm_input()
            .is_none_or(|v| v.read(cx).editor().rope().len_bytes() == 0);
        if height != self.scm.input.height || empty != self.scm.input.empty {
            self.scm.input.height = height;
            self.scm.input.empty = empty;
            cx.notify();
        }
    }

    /// The provider's check, [`VALIDATION_DELAY`] after the last cursor move or edit (only
    /// git's rebase warning can come back: the app has no `git.statusLimit`).
    fn scm_input_validate_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rebase = self.scm.input.rebase.is_some();
        if !rebase && self.scm.input.validation.is_none() {
            self.scm.input.validation_task = None;
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(VALIDATION_DELAY).await;
            update_workbench(&this, cx, |wb, _, cx| wb.scm_input_validate(cx)).await;
        });
        self.scm.input.validation_task = Some(task);
    }

    /// git `validateInput`: a warning while a rebase is stopped and the text is not its
    /// commit's message.
    pub(crate) fn scm_input_validate(&mut self, cx: &mut Context<Self>) {
        self.scm.input.validation_task = None;
        let text = self.scm_input_text(cx);
        let message = self
            .scm
            .input
            .rebase
            .as_ref()
            .filter(|r| r.message != text)
            .map(|_| REBASE_WARNING);
        self.scm.input.validation = message;
        self.scm.input.validation_shown = message.is_some() && self.scm_input_has_focus(cx);
        cx.notify();
    }

    /// `git.inputValidation`: the diagnostics of the text, drawn as warning squiggles.
    pub(crate) fn scm_input_check(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.scm_input().cloned() else {
            return;
        };
        let settings = self.scm.input.settings.validation;
        let diagnostics = if settings.enabled {
            input_diagnostics(&view.read(cx).editor().text(), &settings)
        } else {
            Vec::new()
        };
        if diagnostics.is_empty() && self.scm.input.diagnostics.is_empty() {
            return;
        }
        let marks: Vec<nv_editor::Diagnostic> = diagnostics
            .iter()
            .map(|d| nv_editor::Diagnostic {
                range: d.range.clone(),
                severity: nv_editor::Severity::Warning,
                unnecessary: false,
                deprecated: false,
            })
            .collect();
        // A hover stays only while its problem is still one (validation off, other limits).
        let kept = self.scm.input.hover.as_ref().is_some_and(|h| {
            diagnostics
                .iter()
                .any(|d| d.range == h.range && d.message == h.message)
        });
        self.scm.input.diagnostics = diagnostics;
        self.scm.input.diagnostics_generation += 1;
        if kept {
            let generation = self.scm.input.diagnostics_generation;
            if let Some(h) = self.scm.input.hover.as_mut() {
                h.generation = generation;
            }
        } else {
            self.scm_input_hide_hover(cx);
        }
        view.update(cx, |v, cx| v.set_diagnostics(&marks, cx));
    }

    /// `editor.action.quickFix` in the input: the fixes for the diagnostics at the
    /// selection, in a menu under the input.
    pub(crate) fn scm_input_quick_fix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.scm_input().cloned() else {
            return;
        };
        let (text, sel, bounds) = {
            let v = view.read(cx);
            let p = v.editor().selections().primary();
            (v.editor().text(), p.start()..p.end(), v.last_bounds())
        };
        let fixes = input_fixes(
            &text,
            &self.scm.input.diagnostics,
            sel.clone(),
            &self.scm.input.settings.validation,
        );
        if fixes.is_empty() {
            return;
        }
        // The problems at the caret lead, as rows that cannot be chosen: the menu is where
        // the keyboard reads them (the bundle's action widget has no such row; its hover
        // shows the message).
        let problems = self
            .scm
            .input
            .diagnostics
            .iter()
            .filter(|d| d.range.start <= sel.start && sel.end <= d.range.end)
            .map(|d| {
                nv_widgets::context_menu::Entry::item("scm.input.problem", d.message.clone())
                    .disabled()
            });
        let entries = problems
            .chain(fixes.iter().enumerate().map(|(i, f)| {
                nv_widgets::context_menu::Entry::item(format!("{FIX_MENU_ID}{i}"), f.title)
            }))
            .collect();
        self.scm.input.offered_fixes = fixes;
        let anchor = bounds.map_or(nv_widgets::context_menu::Rect::new(0., 0., 2., 2.), |b| {
            nv_widgets::context_menu::Rect::new(
                b.origin.x.as_f32(),
                (b.origin.y + b.size.height).as_f32(),
                2.,
                2.,
            )
        });
        self.present_context_menu(
            entries,
            anchor,
            nv_command::Args::none(),
            crate::context_menus::Restore::Previous,
            crate::context_menus::MenuTarget::Global,
            window,
            cx,
        );
    }

    /// A quick fix row was chosen: its edits, as one undo step.
    pub(crate) fn scm_input_apply_fix(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(fix) = std::mem::take(&mut self.scm.input.offered_fixes)
            .into_iter()
            .nth(index)
        else {
            return;
        };
        let Some(view) = self.scm_input().cloned() else {
            return;
        };
        let edits: Vec<TextEdit> = fix
            .edits
            .into_iter()
            .map(|(range, new_text)| TextEdit { range, new_text })
            .collect();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                ed.push_undo_stop();
                if let Err(err) = ed.apply_edits(&edits) {
                    tracing::warn!(%err, "the quick fix could not be applied");
                }
                ed.push_undo_stop();
            })
        });
    }

    /// The input's own context keys, written while it has the focus (they are scoped to it).
    pub(crate) fn write_scm_input_context(&self, ctx: &mut nv_keymap::ContextKeys, cx: &App) {
        let Some(view) = self.scm_input() else {
            return;
        };
        let (first, last) = view.read(cx).cursor_at_view_edges();
        ctx.set_bool("scmInputIsInFirstPosition", first);
        ctx.set_bool("scmInputIsInLastPosition", last);
        ctx.set_bool(
            "scmInputHasValidationMessage",
            self.scm.input.validation_shown,
        );
        // git's code action provider (`Ly`) has quick fixes only while the validation is on.
        ctx.set_bool(
            "editorHasCodeActionsProvider",
            self.scm.input.settings.validation.enabled,
        );
    }

    /// In the corner of the commit box: have AI write the message, or stop it.
    fn render_message_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (glyph, about) = match self.git_message_running() {
            true => (Icon::DebugStop, "Stop"),
            false => (Icon::Sparkle, "Write Commit Message with AI"),
        };
        let button = div()
            .id("scm-write-message")
            .debug_selector(|| "scm-write-message".into())
            .absolute()
            .top(px(2.))
            .right(px(2.))
            .p(px(2.))
            .rounded(px(l::tokens::RADIUS_SMALL))
            .cursor_pointer()
            .occlude()
            .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
            .on_click(cx.listener(|wb, _, window, cx| wb.git_write_message(window, cx)))
            .child(icon(
                glyph,
                px(l::TOOLBAR_ICON),
                color(t, "icon.foreground"),
            ));
        crate::git_tab::draw::tip(button, about)
    }

    /// The commit input's row (`git.showCommitInput` hides it): the box grows with its text
    /// from one line to `scm.inputMaxLineCount`, then scrolls.
    pub(crate) fn render_scm_input(&self, v: &ScmView, cx: &Context<Self>) -> Option<AnyElement> {
        let s = &self.scm.input.settings;
        if !s.show {
            return None;
        }
        let t = cx.theme();
        let height = self.scm_input_height(cx);
        let focused = v.input_focused;
        let validation = self.scm.input.validation;
        let shown = self.scm.input.validation_shown;
        let border = if validation.is_some() {
            color(t, "inputValidation.warningBorder")
        } else if focused {
            color(t, "focusBorder")
        } else {
            color(t, "input.border")
        };
        let empty = v.input.read(cx).editor().rope().len_bytes() == 0;
        let placeholder = empty.then(|| {
            div()
                .debug_selector(|| "scm-input-placeholder".into())
                .absolute()
                .top(px(INPUT_PADDING_Y))
                .left(px(INPUT_DECORATIONS_WIDTH))
                .right(px(MESSAGE_BUTTON))
                .h(px(s.line_height))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(SharedString::from(s.font_family.clone()))
                .text_size(px(s.font_size))
                .line_height(px(s.line_height))
                .text_color(color(t, "input.placeholderForeground"))
                .child(self.scm_placeholder_cached(cx))
        });
        let popup = validation.filter(|_| shown).map(|message| {
            let fg = color(t, "inputValidation.warningForeground");
            deferred(
                div()
                    .debug_selector(|| "scm-input-validation".into())
                    .absolute()
                    .top(px(height + 1.))
                    .left(px(-1.))
                    .right(px(-1.))
                    .flex()
                    .p(px(2.))
                    .border_1()
                    .border_t_0()
                    .border_color(color(t, "inputValidation.warningBorder"))
                    .rounded_b(px(2.))
                    .bg(color(t, "inputValidation.warningBackground"))
                    .text_color(fg)
                    .occlude()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(3.))
                            .py(px(1.))
                            .text_size(px(l::tokens::FONT_SIZE_BODY1 * 0.9))
                            .child(message),
                    )
                    .child(
                        div()
                            .id("scm-input-validation-close")
                            .debug_selector(|| "scm-input-validation-close".into())
                            .mt(px(1.))
                            .flex_none()
                            .cursor_pointer()
                            .rounded(px(l::tokens::RADIUS_SMALL))
                            .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                            .on_click(cx.listener(|wb, _, _, cx| wb.scm_input_close_validation(cx)))
                            .child(icon(Icon::Close, px(l::TOOLBAR_ICON), fg)),
                    ),
            )
            .with_priority(1)
        });
        let hover = self.scm_input_hover_shown().and_then(|hv| {
            let line = v.input.read(cx).line_box(hv.range.start)?;
            let fg = color(t, "editorHoverWidget.foreground");
            // Above the problem's line (`editor.hover.above`), at its start; drawn over the
            // view like the bundle's overflowing hover.
            Some(
                deferred(
                    div()
                        .debug_selector(|| "scm-input-hover".into())
                        .absolute()
                        .bottom(px(height - INPUT_PADDING_Y - line.top))
                        .left(px(line.x))
                        .max_w(px(500.))
                        .px(px(8.))
                        .py(px(4.))
                        .border_1()
                        .border_color(color(t, "editorHoverWidget.border"))
                        .rounded(px(l::tokens::RADIUS_LARGE))
                        .bg(color(t, "editorHoverWidget.background"))
                        .text_color(fg)
                        .font_family(SharedString::from(s.font_family.clone()))
                        .text_size(px(s.font_size))
                        .occlude()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .child(hv.message.clone())
                                .child(div().pl(px(6.)).opacity(0.6).child(hv.details.clone())),
                        ),
                )
                .with_priority(1),
            )
        });
        Some(
            div()
                .debug_selector(|| "scm-input-row".into())
                .flex_none()
                .h(px(height + 10.))
                .pl(px(l::SCM_INPUT_PADDING_LEFT))
                .pr(px(l::LIST_ROW_INSET + l::SCM_ROW_PADDING_RIGHT))
                .flex()
                .items_center()
                .child(
                    div()
                        .debug_selector(|| "scm-input".into())
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h(px(height + 2.))
                        .rounded(px(l::tokens::RADIUS_SMALL))
                        .when(shown, |d| d.rounded_b(px(0.)))
                        .bg(color(t, "input.background"))
                        .border_1()
                        .border_color(border)
                        .child(
                            div()
                                .size_full()
                                .relative()
                                .overflow_hidden()
                                .py(px(INPUT_PADDING_Y))
                                .pr(px(MESSAGE_BUTTON))
                                .child(v.input.clone())
                                .children(placeholder),
                        )
                        .child(self.render_message_button(cx))
                        .children(popup)
                        .children(hover),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(values: &[&str]) -> HistoryNavigator {
        HistoryNavigator::new(values.iter().map(|s| s.to_string()).collect(), 100)
    }

    fn entries(n: &HistoryNavigator) -> Vec<&str> {
        n.entries().collect()
    }

    #[test]
    fn the_placeholder_names_the_head_or_nothing() {
        assert_eq!(
            placeholder_text("\u{2318}Enter", "main"),
            "Message (\u{2318}Enter to commit on \"main\")"
        );
        assert_eq!(
            placeholder_text("Cmd+Enter", ""),
            "Message (Cmd+Enter to commit)"
        );
    }

    #[test]
    fn add_removes_an_older_equal_entry_and_evicts_the_oldest() {
        let mut n = nav(&["a", "b", "c"]);
        n.add("a".into());
        assert_eq!(entries(&n), ["b", "c", "a"]);
        assert!(n.is_at_end());
        let mut small = HistoryNavigator::new(vec!["1".into()], 3);
        for v in ["2", "3", "4"] {
            small.add(v.into());
        }
        assert_eq!(entries(&small), ["2", "3", "4"]);
    }

    #[test]
    fn the_capacity_is_one_hundred_entries() {
        let mut n = HistoryNavigator::default();
        for i in 0..150 {
            n.add(format!("m{i}"));
        }
        assert_eq!(n.len(), 100);
        assert_eq!(n.entries().next(), Some("m50"));
    }

    #[test]
    fn replace_last_keeps_one_copy_and_returns_the_old_value() {
        let mut n = nav(&["a", "b", "c"]);
        assert_eq!(n.replace_last("a".into()), "c");
        assert_eq!(entries(&n), ["b", "a"]);
        assert_eq!(n.replace_last("a".into()), "a");
    }

    #[test]
    fn a_commit_leaves_the_message_in_the_history_and_a_new_draft() {
        // Typing is transient; git's cleanup sets the template ("") from the message.
        let mut h = InputHistory::default();
        h.set_value("first message", "");
        assert_eq!(entries(&h.nav), ["first message", ""]);
        h.set_value("second", "");
        assert_eq!(entries(&h.nav), ["first message", "second", ""]);
        // The same message again moves to the end, never twice.
        h.set_value("first message", "");
        assert_eq!(entries(&h.nav), ["second", "first message", ""]);
    }

    #[test]
    fn previous_and_next_walk_the_history_keeping_the_draft() {
        let mut h = InputHistory::default();
        h.set_value("one", "");
        h.set_value("two", "");
        // A draft typed in the box (transient), then Up: the draft is saved in the last slot.
        assert_eq!(h.previous("draft").as_deref(), Some("two"));
        assert_eq!(entries(&h.nav), ["one", "two", "draft"]);
        assert_eq!(h.previous("two").as_deref(), Some("one"));
        assert_eq!(h.previous("one"), None, "at the first entry");
        assert_eq!(h.next("one").as_deref(), Some("two"));
        assert_eq!(h.next("two").as_deref(), Some("draft"));
        assert_eq!(h.next("draft"), None, "at the end");
        // An edited old message replaces the draft slot, and the walk starts again from the
        // end (`saveValue`, `resetCursor`, `previous`).
        h.previous("draft");
        assert_eq!(h.previous("two edited").as_deref(), Some("two"));
        assert_eq!(entries(&h.nav), ["one", "two", "two edited"]);
    }

    #[test]
    fn the_storage_format_skips_an_empty_history() {
        let mut all = InputHistories::default();
        all.get("Git", "file:///a");
        all.get("Git", "file:///b").set_value("msg", "");
        assert!(all.changed());
        let json = all.to_json();
        assert_eq!(json, r#"[["Git","file:///b",["msg",""]]]"#);
        let back = InputHistories::from_json(&json);
        assert_eq!(
            back.find("Git", "file:///b").map(|h| entries(&h.nav)),
            Some(vec!["msg", ""])
        );
        assert!(!back.changed());
        assert_eq!(InputHistories::from_json("{}"), InputHistories::default());
        assert_eq!(
            InputHistories::from_json("not json"),
            InputHistories::default()
        );
    }

    #[test]
    fn content_height_clamps_between_the_line_counts() {
        assert_eq!(content_height(1, 20., None, None), 24.);
        assert_eq!(content_height(10, 20., None, None), 204.);
        assert_eq!(content_height(11, 20., None, None), 204.);
        assert_eq!(content_height(2, 20., None, None), 44.);
        assert_eq!(content_height(1, 20., Some(3.), None), 64.);
        assert_eq!(content_height(5, 20., None, Some(2.)), 44.);
        assert_eq!(content_height(1, 20., Some(0.), None), 24.);
        assert_eq!(content_height(60, 20., None, Some(99.)), 1004.);
        assert_eq!(line_height_for(13.), 20.);
        assert_eq!(line_height_for(15.), 23.);
    }

    fn on() -> ValidationSettings {
        ValidationSettings {
            enabled: true,
            ..ValidationSettings::default()
        }
    }

    fn messages(text: &str, s: &ValidationSettings) -> Vec<(usize, String)> {
        input_diagnostics(text, s)
            .into_iter()
            .map(|d| (d.line, d.message))
            .collect()
    }

    #[test]
    fn validation_warns_per_line_over_its_limit() {
        assert!(input_diagnostics(&"x".repeat(80), &ValidationSettings::default()).is_empty());
        let text = format!("{}\n\n{}\nshort", "s".repeat(51), "b".repeat(80));
        assert_eq!(
            messages(&text, &on()),
            [
                (0, "1 character over 50 in current line".to_string()),
                (2, "8 characters over 72 in current line".to_string()),
            ]
        );
        let inherit = ValidationSettings {
            subject_length: None,
            ..on()
        };
        assert!(messages(&"s".repeat(72), &inherit).is_empty());
        assert_eq!(
            messages(&"s".repeat(74), &inherit),
            [(0, "2 characters over 72 in current line".to_string())]
        );
        assert_eq!(
            messages("  \n\t", &on()),
            [(0, EMPTY_MESSAGE_WARNING.to_string())]
        );
        assert!(messages("", &on()).is_empty());
        // UTF-16 units: an astral character counts two.
        assert_eq!(messages(&"😀".repeat(26), &on()).len(), 1);
        assert!(messages(&"é".repeat(50), &on()).is_empty());
    }

    #[test]
    fn hard_wrap_cuts_at_spaces_as_the_extension_does() {
        let cases: [(&str, usize, &[&str]); 6] = [
            ("aaa bbb ccc", 7, &["aaa bbb", "ccc"]),
            ("aaa bbb ccc", 3, &["aaa", "bbb", "ccc"]),
            // No space before the limit: the next space after it.
            ("aaaaaaaa bb", 4, &["aaaaaaaa", "bb"]),
            ("aaaaaaaaaa", 4, &["aaaaaaaaaa"]),
            ("  padded line here  ", 6, &["padded", "line", "here"]),
            ("short", 50, &["short"]),
        ];
        for (line, limit, want) in cases {
            assert_eq!(wrap_line(line, limit), want, "{line:?} at {limit}");
        }
    }

    #[test]
    fn quick_fixes_are_offered_where_a_diagnostic_is() {
        let s = ValidationSettings {
            length: 10,
            subject_length: Some(10),
            ..on()
        };
        let text = "aaaa bbbb cccc\nok\ndddd eeee ffff";
        let diags = input_diagnostics(text, &s);
        assert_eq!(diags.len(), 2);
        let titles = |at: Range<usize>| -> Vec<&str> {
            input_fixes(text, &diags, at, &s)
                .iter()
                .map(|f| f.title)
                .collect()
        };
        assert_eq!(titles(2..2), [HARD_WRAP_LINE, HARD_WRAP_ALL_LINES]);
        assert!(titles(16..16).is_empty(), "the short line has none");
        let fix = &input_fixes(text, &diags, 2..2, &s)[0];
        assert_eq!(fix.edits, [(0..14, "aaaa bbbb\ncccc".to_string())]);
        let all = &input_fixes(text, &diags, 2..2, &s)[1];
        assert_eq!(all.edits.len(), 2);
        let blank = "   ";
        let d = input_diagnostics(blank, &s);
        let fixes = input_fixes(blank, &d, 1..1, &s);
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].title, CLEAR_WHITESPACE);
        assert_eq!(fixes[0].edits, [(0..3, String::new())]);
    }
}
