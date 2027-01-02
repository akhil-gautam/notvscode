//! The status bar's pickers: Change Language Mode, Change End of Line Sequence, Select
//! Indentation (with the tab size step) and Change File Encoding (Reopen / Save with Encoding). Each is a pure function from the document's state to
//! [`PickItem`]s plus a handler for the picked [`PickAction`]; they share one
//! [`QuickKind::Items`] quick input.
//!
//! The texts are the bundle's (VS Code 1.141.0 `editorStatus`, its nls strings verbatim).
use crate::settings_commands::DirtyPolicy;
use crate::{
    documents::DocId,
    globals::AppHandler,
    quick_input::{QuickKind, byte_ranges},
    settings::Change,
    workbench::Workbench,
};
use gpui::{App, Context, Window};
use nv_command::Registry;
use nv_palette::QuickPickItem;
use nv_settings::editor_model::Scope;
use nv_text::LineEnding;
use nv_workspace::fuzzy;
use std::{path::Path, sync::Arc};

/// The bundle's nls strings, verbatim.
pub mod strings {
    pub const AUTO_DETECT: &str = "Auto Detect";
    pub const NO_EDITOR: &str = "No text editor active at this time";
    pub const READ_ONLY: &str = "The active code editor is read-only.";
    pub const LANGUAGE_PLACEHOLDER: &str = "Select Language Mode";
    pub const LANGUAGES_SEPARATOR: &str = "languages (identifier)";
    pub const ASSOCIATE_PLACEHOLDER: &str = "Select Language Mode to Associate with";
    pub const CURRENT_ASSOCIATION: &str = "Current Association";
    pub const EOL_PLACEHOLDER: &str = "Select End of Line Sequence";
    pub const INDENT_PLACEHOLDER: &str = "Select Action";
    pub const CHANGE_VIEW: &str = "change view";
    pub const CONVERT_FILE: &str = "convert file";
    pub const TAB_SIZE_PLACEHOLDER: &str = "Select Tab Size for Current File";
    pub const CONFIGURED_TAB_SIZE: &str = "Configured Tab Size";
    pub const DEFAULT_TAB_SIZE: &str = "Default Tab Size";
    pub const CURRENT_TAB_SIZE: &str = "Current Tab Size";
    pub const NO_FILE: &str = "No file active at this time";
    pub const ENCODING_ACTION_PLACEHOLDER: &str = "Select Action";
    pub const REOPEN_WITH_ENCODING: &str = "Reopen with Encoding";
    pub const SAVE_WITH_ENCODING: &str = "Save with Encoding";
    pub const REOPEN_PLACEHOLDER: &str = "Select File Encoding to Reopen File";
    pub const SAVE_PLACEHOLDER: &str = "Select File Encoding to Save with";
    pub const GUESSED_FROM_CONTENT: &str = "Guessed from content";
    pub const REOPEN_DIRTY_MESSAGE: &str =
        "Do you want to revert the active text editor and reopen with a different encoding?";
    pub const REOPEN_DIRTY_DETAIL: &str = "This will discard any unsaved changes.";
    pub const DISCARD_AND_REOPEN: &str = "Discard Changes and Reopen";

    /// `({id})`.
    pub fn language_description(id: &str) -> String {
        format!("({id})")
    }
    /// `({id}) - Configured Language`: the language the document has now.
    pub fn current_language_description(id: &str) -> String {
        format!("({id}) - Configured Language")
    }
    pub fn configure_association(what: &str) -> String {
        format!("Configure File Association for '{what}'...")
    }
    pub fn configure_language_settings(language: &str) -> String {
        format!("Configure '{language}' language based settings...")
    }
    pub fn associate_placeholder(what: &str) -> String {
        format!("Select Language Mode to Associate with '{what}'")
    }
}

/// The editor modes with a status entry that shows only while the mode is on. The app-wide
/// state the mode toggles will set (a later plan registers them); nothing sets it yet, and
/// tests set it as a global.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditorModes {
    pub column_selection: bool,
    pub tab_focus: bool,
    pub overtype: bool,
}
impl gpui::Global for EditorModes {}

pub const FILES_ASSOCIATIONS: &str = "files.associations";
const TRIM_TRAILING_WHITESPACE: &str = "editor.action.trimTrailingWhitespace";

/// What picking a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickAction {
    /// A message row (no editor, read-only): picking it just closes the picker.
    Nothing,
    /// Re-detect the language from the file name, then the first line.
    AutoDetect,
    /// Open the second picker: which language `*.ext` (or the file's name) means.
    ConfigureAssociation,
    /// Open `settings.json` at the language's `[id]` block.
    ConfigureLanguageSettings(&'static str),
    SetLanguage(&'static str),
    /// Write `files.associations[key] = id`.
    Associate {
        key: String,
        id: &'static str,
    },
    SetEol(LineEnding),
    /// Run an editor command (it is the focused editor's again once the picker is closed).
    Command(&'static str),
    /// Set the tab size; `spaces` is the indentation to use (`None`: only the display size).
    TabSize {
        size: u32,
        spaces: Option<bool>,
    },
    /// Open the encoding list: to reopen the file in one, or to save it with one.
    ChooseEncoding {
        reopen: bool,
    },
    /// Read the file again in this encoding.
    ReopenWithEncoding(&'static str),
    /// Save the file in this encoding (and keep it for later saves).
    SaveWithEncoding(&'static str),
    /// Open the Output view on this channel (no document needed).
    ShowOutput(String),
    /// A row of one of the git remote pickers.
    Remote(crate::git_remote::RemoteChoice),
    /// A row of one of the history pickers (stashes, tags).
    History(crate::git_history::HistoryChoice),
    /// A row of Select Default Profile.
    TerminalProfile(nv_terminal::profiles::AvailableProfile),
    /// A row of Show CodeLens Commands for Current Line: lens `lens` of list `tag`, which was
    /// on line `line` with the command title `title` (a reload in between finds it again by
    /// them).
    Lens {
        doc: DocId,
        tag: u64,
        lens: usize,
        line: u32,
        title: String,
    },
    /// Format with this extension, and with `keep` from now on.
    Formatter {
        extension: String,
        keep: bool,
    },
    /// Ask which formatter is the default.
    ConfigureFormatter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickItem {
    pub label: String,
    pub description: Option<String>,
    /// Starts a group.
    pub separator: Option<String>,
    pub action: PickAction,
}

impl PickItem {
    pub(crate) fn new(label: impl Into<String>, action: PickAction) -> Self {
        Self {
            label: label.into(),
            description: None,
            separator: None,
            action,
        }
    }
    pub(crate) fn described(mut self, description: Option<String>) -> Self {
        self.description = description;
        self
    }
    fn under(mut self, separator: &str) -> Self {
        self.separator = Some(separator.to_string());
        self
    }
}

/// An open picker of [`PickItem`]s.
pub struct ItemsPick {
    pub items: Vec<PickItem>,
    /// The item each shown row is.
    rows: Vec<usize>,
    /// The document the picker acts on.
    doc: Option<DocId>,
    /// The item that starts active.
    active: Option<usize>,
}

impl ItemsPick {
    pub fn new(items: Vec<PickItem>, doc: Option<DocId>, active: Option<usize>) -> Self {
        Self {
            items,
            rows: Vec::new(),
            doc,
            active,
        }
    }
}

/// The rows of `items` that match `query` (label or description), the separators moved on to
/// the first row left of their group, and the row of item `active`.
pub(crate) fn filtered(
    items: &[PickItem],
    query: &str,
    active: Option<usize>,
) -> (Vec<QuickPickItem>, Vec<usize>, Option<usize>) {
    let prepared = fuzzy::prepare_query(query);
    let q = query.trim().to_lowercase();
    let mut shown = Vec::new();
    let mut rows = Vec::new();
    let mut pending: Option<String> = None;
    for (ix, item) in items.iter().enumerate() {
        if item.separator.is_some() {
            pending = item.separator.clone();
        }
        let label = fuzzy::score_label(&item.label, &prepared.piece);
        let described = !q.is_empty()
            && item
                .description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(&q));
        let Some(highlights) = label.map(|(_, h)| h).or(described.then(Vec::new)) else {
            continue;
        };
        shown.push(QuickPickItem {
            label: item.label.clone(),
            label_highlights: byte_ranges(&item.label, &highlights),
            description: item.description.clone(),
            separator: pending.take(),
            ..QuickPickItem::default()
        });
        rows.push(ix);
    }
    let row = active
        .and_then(|a| rows.iter().position(|&r| r == a))
        .or((!rows.is_empty()).then_some(0));
    (shown, rows, row)
}

/// The languages the document can be, by name: every registered language and Plain Text.
fn languages_by_name(wb: &Workbench) -> Vec<(&'static str, &'static str)> {
    let mut all: Vec<(&'static str, &'static str)> = wb
        .languages
        .languages()
        .iter()
        .map(|l| (l.config.name, l.config.id))
        .collect();
    all.push((nv_editor::PLAIN_TEXT.name, nv_editor::PLAIN_TEXT.id));
    all.sort_by_key(|(name, _)| name.to_lowercase());
    all
}

/// What a file association is named after: the extension (`.rs`), else the file's name.
fn association_label(path: &Path) -> String {
    match path.extension() {
        Some(ext) => format!(".{}", ext.to_string_lossy()),
        None => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// The `files.associations` key for a file: `*.ext`, or the file's name when it has no
/// extension (or only a leading dot).
fn association_key(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match path.extension() {
        Some(ext) if !name.starts_with('.') => format!("*.{}", ext.to_string_lossy()),
        _ => name,
    }
}

/// Change Language Mode: Auto Detect (not for an empty buffer), the two Configure rows (for a
/// file with a path), then every language by name with its identifier.
pub fn language_picker_items(wb: &Workbench, doc: DocId, cx: &App) -> Vec<PickItem> {
    let Some(d) = wb.doc(doc) else {
        return Vec::new();
    };
    let editor = d.primary_view().read(cx).editor();
    let current = editor.language();
    let mut items = Vec::new();
    if editor.rope().len_bytes() > 0 {
        items.push(PickItem::new(strings::AUTO_DETECT, PickAction::AutoDetect));
    }
    if let Some(path) = &d.path {
        items.push(PickItem::new(
            strings::configure_association(&association_label(path)),
            PickAction::ConfigureAssociation,
        ));
        items.push(PickItem::new(
            strings::configure_language_settings(current.name),
            PickAction::ConfigureLanguageSettings(current.id),
        ));
    }
    let mut first = true;
    for (name, id) in languages_by_name(wb) {
        let description = if id == current.id {
            strings::current_language_description(id)
        } else {
            strings::language_description(id)
        };
        let mut item =
            PickItem::new(name, PickAction::SetLanguage(id)).described(Some(description));
        if std::mem::take(&mut first) {
            item = item.under(strings::LANGUAGES_SEPARATOR);
        }
        items.push(item);
    }
    items
}

/// The second picker of Configure File Association: every language, the one the file has now
/// marked.
pub fn association_picker_items(wb: &Workbench, key: &str, current: &str) -> Vec<PickItem> {
    languages_by_name(wb)
        .into_iter()
        .map(|(name, id)| {
            PickItem::new(
                name,
                PickAction::Associate {
                    key: key.to_string(),
                    id,
                },
            )
            .described((id == current).then(|| strings::CURRENT_ASSOCIATION.to_string()))
        })
        .collect()
}

/// Change End of Line Sequence: LF then CRLF.
pub fn eol_picker_items(_current: LineEnding) -> Vec<PickItem> {
    vec![
        PickItem::new("LF", PickAction::SetEol(LineEnding::Lf)),
        PickItem::new("CRLF", PickAction::SetEol(LineEnding::CrLf)),
    ]
}

/// The row that starts active: the current ending (a lone CR counts as CRLF, as in VS Code).
fn eol_active(current: LineEnding) -> usize {
    usize::from(current != LineEnding::Lf)
}

/// Select Indentation: for a writable editor, "change view" (Indent Using Spaces / Tabs,
/// Change Tab Display Size) and "convert file" (Detect Indentation from Content, Convert
/// Indentation to Spaces / Tabs, Trim Trailing Whitespace). A read-only editor only gets the
/// message.
pub fn indentation_picker_items(read_only: bool) -> Vec<PickItem> {
    if read_only {
        return vec![PickItem::new(strings::READ_ONLY, PickAction::Nothing)];
    }
    let run = |label: &str, id: &'static str| PickItem::new(label, PickAction::Command(id));
    vec![
        run("Indent Using Spaces", "editor.action.indentUsingSpaces").under(strings::CHANGE_VIEW),
        run("Indent Using Tabs", "editor.action.indentUsingTabs"),
        run(
            "Change Tab Display Size",
            "editor.action.changeTabDisplaySize",
        ),
        run(
            "Detect Indentation from Content",
            "editor.action.detectIndentation",
        )
        .under(strings::CONVERT_FILE),
        run(
            "Convert Indentation to Spaces",
            "editor.action.indentationToSpaces",
        ),
        run(
            "Convert Indentation to Tabs",
            "editor.action.indentationToTabs",
        ),
        run("Trim Trailing Whitespace", TRIM_TRAILING_WHITESPACE),
    ]
}

/// Change File Encoding's first picker: Reopen with Encoding, Save with Encoding.
pub fn encoding_action_items() -> Vec<PickItem> {
    vec![
        PickItem::new(
            strings::REOPEN_WITH_ENCODING,
            PickAction::ChooseEncoding { reopen: true },
        ),
        PickItem::new(
            strings::SAVE_WITH_ENCODING,
            PickAction::ChooseEncoding { reopen: false },
        ),
    ]
}

/// The encoding list (bundle `ChangeEncodingAction`): every entry, `configured` (`files.encoding`)
/// first, then by `order`; an entry is `labelLong` with its id as description. The guessed
/// encoding, when it is not the configured one, leaves the list and comes first under a
/// separator with the description "Guessed from content". To reopen, encode-only entries are
/// hidden. Returns the items and the row that starts active: the current encoding's, else the
/// one it is an alias of.
pub fn encoding_picker_items(
    configured: &str,
    current: &str,
    guessed: Option<&str>,
    reopen: bool,
) -> (Vec<PickItem>, Option<usize>) {
    use nv_fs::encoding::{info, supported};
    let guessed = guessed.filter(|g| info(g).is_some());
    let mut entries: Vec<_> = supported()
        .iter()
        .filter(|e| !(Some(e.id) == guessed && guessed != Some(configured)))
        .filter(|e| !reopen || !e.encode_only)
        .collect();
    entries.sort_by_key(|e| (e.id != configured, e.order));
    let mut active = entries.iter().position(|e| e.id == current);
    if active.is_none() {
        active = entries.iter().position(|e| e.alias == Some(current));
    }
    let make = |id: &'static str, label: &str| {
        let action = if reopen {
            PickAction::ReopenWithEncoding(id)
        } else {
            PickAction::SaveWithEncoding(id)
        };
        PickItem::new(label, action).described(None)
    };
    let mut items: Vec<PickItem> = entries
        .iter()
        .map(|e| make(e.id, e.label_long).described(Some(e.id.to_string())))
        .collect();
    if let Some(g) = guessed.and_then(info).filter(|g| g.id != configured) {
        // The separator (no label) starts the list proper.
        if let Some(first) = items.first_mut() {
            first.separator = Some(String::new());
        }
        items.insert(
            0,
            make(g.id, g.label_long).described(Some(strings::GUESSED_FROM_CONTENT.to_string())),
        );
        active = active.map(|a| a + 1);
    }
    (items, active)
}

/// The tab sizes 1 to 8. `configured` is `editor.tabSize`, `current` the document's.
pub fn tab_size_items(configured: u32, current: u32, spaces: Option<bool>) -> Vec<PickItem> {
    (1..=8)
        .map(|size| {
            let description = match (size == configured, size == current) {
                (true, true) => Some(strings::CONFIGURED_TAB_SIZE),
                (true, false) => Some(strings::DEFAULT_TAB_SIZE),
                (false, true) => Some(strings::CURRENT_TAB_SIZE),
                (false, false) => None,
            };
            PickItem::new(size.to_string(), PickAction::TabSize { size, spaces })
                .described(description.map(str::to_string))
        })
        .collect()
}

/// `*`, `**` and `?` globbing of a `files.associations` pattern (`*` and `?` stay inside one
/// path segment, `**` crosses them).
fn glob_match(pattern: &str, text: &str) -> bool {
    fn go(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => {
                if let Some(('*', deeper)) = rest.split_first() {
                    // `**`, and a `/` after it may match nothing.
                    let deeper = deeper.strip_prefix(&['/']).unwrap_or(deeper);
                    return (0..=t.len()).any(|n| go(deeper, &t[n..]));
                }
                let mut n = 0;
                loop {
                    if go(rest, &t[n..]) {
                        return true;
                    }
                    if n < t.len() && t[n] != '/' {
                        n += 1;
                    } else {
                        return false;
                    }
                }
            }
            Some(('?', rest)) => t.first().is_some_and(|c| *c != '/') && go(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    go(&p, &t)
}

impl Workbench {
    /// The language a file has: `files.associations` first, then the extension and file name.
    pub(crate) fn language_for(&self, path: &Path) -> Option<Arc<nv_syntax::Language>> {
        self.path_language(path).flatten()
    }

    /// The path association, as [`Self::language_for`] finds it: `Some(None)` is a match with
    /// plain text (an association with `plaintext`, or a `.txt` file), `None` no match.
    pub(crate) fn path_language(&self, path: &Path) -> Option<Option<Arc<nv_syntax::Language>>> {
        if let Some(map) = self
            .settings
            .value(FILES_ASSOCIATIONS)
            .and_then(|v| v.as_object().cloned())
        {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let full = path.to_string_lossy();
            // The bundle registers each association as a file pattern only: the longest
            // matching pattern wins, the later key wins a tie, and matching ignores case.
            let (name, full) = (name.to_lowercase(), full.to_lowercase());
            let mut found = None;
            let mut best = 0;
            for (pattern, value) in &map {
                let pat = pattern.to_lowercase();
                let target = if pat.contains('/') { &full } else { &name };
                if pat.len() < best || !glob_match(&pat, target) {
                    continue;
                }
                let Some(id) = value.as_str() else { continue };
                // Plain text is a language too; one that is not here is no association.
                if id == nv_editor::PLAIN_TEXT.id {
                    found = Some(None);
                    best = pat.len();
                } else if let Some(lang) = self.languages.by_id(id) {
                    found = Some(Some(lang));
                    best = pat.len();
                }
            }
            if found.is_some() {
                return found;
            }
        }
        self.languages.match_path(path)
    }

    /// The language of a file by its name, else by the first line (`#!/usr/bin/env python3`).
    /// A name that matches plain text (`notes.txt`) is plain text whatever its first line: VS
    /// Code reads the first line only when the path matches nothing (`ugn`, 1.143.0 WB 5547358).
    pub(crate) fn detect_language(
        &self,
        path: Option<&Path>,
        first_line: &str,
    ) -> Option<Arc<nv_syntax::Language>> {
        match path.and_then(|p| self.path_language(p)) {
            Some(language) => language,
            None => self.languages.for_first_line(first_line),
        }
    }

    /// The active tab's document, when it is a text editor.
    fn active_text_doc(&self) -> Option<DocId> {
        let doc = self.active_document()?;
        (doc.diff.is_none() && doc.pane.is_none()).then_some(doc.id)
    }

    fn show_message_pick(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pick = ItemsPick::new(vec![PickItem::new(text, PickAction::Nothing)], None, None);
        self.show_quick("", QuickKind::Items(pick), window, cx);
    }

    /// `workbench.action.editor.changeLanguageMode`.
    pub fn change_language_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_text_doc() else {
            return self.show_message_pick(strings::NO_EDITOR, window, cx);
        };
        let items = language_picker_items(self, doc, cx);
        let pick = ItemsPick::new(items, Some(doc), None);
        self.show_quick(
            strings::LANGUAGE_PLACEHOLDER,
            QuickKind::Items(pick),
            window,
            cx,
        );
    }

    fn doc_is_read_only(&self, doc: DocId, cx: &App) -> bool {
        self.doc(doc).is_some_and(|d| {
            d.meta.read_only || d.primary_view().read(cx).editor().options.read_only
        })
    }

    /// `workbench.action.editor.changeEOL`.
    pub fn change_eol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_text_doc() else {
            return self.show_message_pick(strings::NO_EDITOR, window, cx);
        };
        if self.doc_is_read_only(doc, cx) {
            return self.show_message_pick(strings::READ_ONLY, window, cx);
        }
        let current = self.doc(doc).map_or(LineEnding::Lf, |d| {
            d.primary_view().read(cx).editor().line_ending()
        });
        let pick = ItemsPick::new(
            eol_picker_items(current),
            Some(doc),
            Some(eol_active(current)),
        );
        self.show_quick(strings::EOL_PLACEHOLDER, QuickKind::Items(pick), window, cx);
    }

    /// `changeEditorIndentation`: the status bar's indentation entry.
    pub fn change_indentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.active_text_doc() else {
            return self.show_message_pick(strings::NO_EDITOR, window, cx);
        };
        let items = indentation_picker_items(self.doc_is_read_only(doc, cx));
        let placeholder = if items.iter().any(|i| i.action == PickAction::Nothing) {
            ""
        } else {
            strings::INDENT_PLACEHOLDER
        };
        let pick = ItemsPick::new(items, Some(doc), None);
        self.show_quick(placeholder, QuickKind::Items(pick), window, cx);
    }

    /// `editor.action.indentUsingSpaces`, `indentUsingTabs` and `changeTabDisplaySize`: pick
    /// the tab size. `spaces` is the indentation to use, `None` for the display size only.
    pub fn pick_tab_size(
        &mut self,
        spaces: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.active_text_doc() else {
            return self.show_message_pick(strings::NO_EDITOR, window, cx);
        };
        let Some(d) = self.doc(doc) else { return };
        let ed = d.primary_view().read(cx).editor();
        let language = ed.language().id;
        let current = ed.options.tab_size;
        let configured = self.settings.for_language(language).editor.tab_size;
        let active = (current.clamp(1, 8) - 1) as usize;
        let pick = ItemsPick::new(
            tab_size_items(configured, current, spaces),
            Some(doc),
            Some(active),
        );
        self.show_quick(
            strings::TAB_SIZE_PLACEHOLDER,
            QuickKind::Items(pick),
            window,
            cx,
        );
    }

    /// `workbench.action.editor.changeEncoding`: for an untitled document only Save with
    /// Encoding; for a read-only one only Reopen with Encoding; else the two to choose from.
    pub fn change_encoding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_document().is_none() {
            return self.show_message_pick(strings::NO_EDITOR, window, cx);
        }
        let Some(doc) = self.active_text_doc() else {
            return self.show_message_pick(strings::NO_FILE, window, cx);
        };
        let untitled = self
            .doc(doc)
            .is_some_and(|d| d.untitled.is_some() || d.new_file);
        if untitled {
            return self.show_encoding_picker(doc, false, window, cx);
        }
        if self.doc_is_read_only(doc, cx) {
            return self.show_encoding_picker(doc, true, window, cx);
        }
        let pick = ItemsPick::new(encoding_action_items(), Some(doc), None);
        self.show_quick(
            strings::ENCODING_ACTION_PLACEHOLDER,
            QuickKind::Items(pick),
            window,
            cx,
        );
    }

    /// `files.encoding` for `path`'s language (language-overridable), with the guessing
    /// settings.
    fn encoding_settings(&self, path: Option<&Path>) -> nv_settings::FilesSettings {
        let language = path
            .and_then(|p| self.language_for(p))
            .map_or("plaintext", |l| l.config.id);
        self.settings.for_language(language).files.clone()
    }

    /// How a file is read when it is opened: `files.encoding` for its language, and guessing
    /// per `files.autoGuessEncoding` and `files.candidateGuessEncodings`.
    pub(crate) fn read_options(&self, path: &Path, explicit: Option<&'static str>) -> OwnedRead {
        let files = self.encoding_settings(Some(path));
        OwnedRead {
            explicit,
            configured: files.encoding,
            auto_guess: files.auto_guess_encoding,
            candidates: files.candidate_guess_encodings,
        }
    }

    /// The metadata of a document with no file read yet: UTF-8 unless `files.encoding` says
    /// otherwise (`utf8bom` included: such a file is written with a BOM).
    pub(crate) fn new_file_meta(&self, path: Option<&Path>) -> nv_fs::FileMeta {
        let mut meta = nv_fs::FileMeta::new_utf8(LineEnding::Lf);
        let configured = self.encoding_settings(path).encoding;
        if let Some(e) = nv_fs::encoding::info(&configured) {
            meta.encoding = e.id;
        }
        meta
    }

    /// The second picker: the encodings, with the guessed one first when it differs from
    /// `files.encoding`. The guess reads the start of the file on a background thread.
    fn show_encoding_picker(
        &mut self,
        doc: DocId,
        reopen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.doc(doc) else { return };
        let path = d.path.clone().filter(|_| !d.new_file);
        let current = d.meta.encoding;
        let files = self.encoding_settings(d.path.as_deref());
        let (configured, candidates) = (files.encoding, files.candidate_guess_encodings);
        let guess_for = (configured.clone(), candidates);
        let guessed = path.map(|path| {
            cx.background_executor().spawn(async move {
                let head = nv_fs::encoding::read_head(&path).ok()?;
                let (configured, candidates) = guess_for;
                Some(nv_fs::encoding::resolve_for_open(&head, &configured, true, &candidates).0)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let guessed = match guessed {
                Some(task) => task.await,
                None => None,
            };
            crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                // The document may have been closed while the file was read.
                if wb.doc(doc).is_none() {
                    return;
                }
                let (items, active) = encoding_picker_items(&configured, current, guessed, reopen);
                let placeholder = if reopen {
                    strings::REOPEN_PLACEHOLDER
                } else {
                    strings::SAVE_PLACEHOLDER
                };
                let pick = ItemsPick::new(items, Some(doc), active);
                wb.show_quick(placeholder, QuickKind::Items(pick), window, cx);
            })
            .await;
        })
        .detach();
    }

    /// Reopen with Encoding: the file is read again in `id`. A document with unsaved edits
    /// asks first, and discards them.
    pub fn reopen_with_encoding(
        &mut self,
        doc: DocId,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty = self.doc(doc).is_some_and(|d| d.has_unsaved_edits(cx));
        if !dirty {
            self.reload_document_as(doc, true, Some(id), window, cx);
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            strings::REOPEN_DIRTY_MESSAGE,
            Some(strings::REOPEN_DIRTY_DETAIL),
            &[strings::DISCARD_AND_REOPEN, "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            crate::documents::update_workbench(&this, cx, move |wb, window, cx| {
                wb.reload_document_as(doc, true, Some(id), window, cx)
            })
            .await;
        })
        .detach();
    }

    /// Save with Encoding: the document keeps `id` from now on. A file is saved at once (even
    /// when it was clean); an untitled document only takes the encoding.
    pub fn save_with_encoding(
        &mut self,
        doc: DocId,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.doc_mut(doc) else { return };
        let before = (d.meta.encoding, d.saved_version);
        d.meta.encoding = id;
        if d.untitled.is_some() || d.new_file {
            return cx.notify();
        }
        d.encoding_before_save = Some(before);
        d.force_dirty();
        cx.notify();
        self.save_document(doc, false, window, cx).detach();
    }

    /// Re-filter the open [`QuickKind::Items`] picker.
    pub(crate) fn refresh_items_pick(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(q) = self.quick.as_mut() else { return };
        let picker = q.picker.clone();
        let QuickKind::Items(pick) = &mut q.kind else {
            return;
        };
        let (items, rows, active) = filtered(&pick.items, query, pick.active);
        pick.rows = rows;
        picker.update(cx, |p, cx| p.set_items(items, active, cx));
    }

    pub(crate) fn accept_items_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(QuickKind::Items(pick)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let Some(item) = pick.rows.get(row).and_then(|&i| pick.items.get(i)).cloned() else {
            return;
        };
        let doc = pick.doc;
        self.close_quick(window, cx);
        match item.action {
            PickAction::ShowOutput(channel) => {
                self.show_output_channel(&nv_output::ChannelId(channel), window, cx);
                return;
            }
            PickAction::Remote(choice) => {
                self.run_remote_choice(choice, window, cx);
                return;
            }
            PickAction::History(choice) => {
                self.run_history_choice(choice, window, cx);
                return;
            }
            PickAction::TerminalProfile(profile) => {
                self.set_default_terminal_profile(&profile, window, cx);
                return;
            }
            PickAction::Lens {
                doc,
                tag,
                lens,
                line,
                title,
            } => {
                self.code_lens_picked(doc, tag, lens, (line, &title), window, cx);
                return;
            }
            _ => {}
        }
        self.run_pick_action(doc, item.action, window, cx);
    }

    fn run_pick_action(
        &mut self,
        doc: Option<DocId>,
        action: PickAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = doc.filter(|d| self.doc(*d).is_some()) else {
            return;
        };
        match action {
            PickAction::Nothing
            | PickAction::ShowOutput(_)
            | PickAction::Remote(_)
            | PickAction::TerminalProfile(_)
            | PickAction::Lens { .. }
            | PickAction::History(_) => {}
            PickAction::Formatter { extension, keep } => {
                self.formatter_picked(doc, &extension, keep, window, cx)
            }
            PickAction::ConfigureFormatter => self.pick_formatter(doc, true, window, cx),
            PickAction::SetLanguage(id) => self.choose_language(doc, id, cx),
            PickAction::AutoDetect => self.auto_detect_language(doc, cx),
            PickAction::ConfigureAssociation => self.pick_association(doc, window, cx),
            PickAction::ConfigureLanguageSettings(id) => {
                self.open_language_settings(id, window, cx)
            }
            PickAction::Associate { key, id } => self.associate_language(doc, key, id, window, cx),
            PickAction::SetEol(ending) => self.set_eol(doc, ending, cx),
            PickAction::Command(id) => self.run_command(id, window, cx),
            PickAction::TabSize { size, spaces } => self.set_indentation(doc, size, spaces, cx),
            PickAction::ChooseEncoding { reopen } => {
                self.show_encoding_picker(doc, reopen, window, cx)
            }
            PickAction::ReopenWithEncoding(id) => self.reopen_with_encoding(doc, id, window, cx),
            PickAction::SaveWithEncoding(id) => self.save_with_encoding(doc, id, window, cx),
        }
        cx.notify();
    }

    /// The user chose `id` for the document: it keeps it (a rename or Save As does not
    /// re-detect it).
    pub fn choose_language(&mut self, doc: DocId, id: &'static str, cx: &mut Context<Self>) {
        let language = (id != nv_editor::PLAIN_TEXT.id)
            .then(|| self.languages.by_id(id))
            .flatten();
        if let Some(d) = self.doc_mut(doc) {
            d.language_override = Some(id);
        }
        self.apply_language(doc, language, cx);
    }

    fn auto_detect_language(&mut self, doc: DocId, cx: &mut Context<Self>) {
        let Some(d) = self.doc_mut(doc) else { return };
        d.language_override = None;
        // Nothing detected leaves the language as it is.
        let first = d
            .primary_view()
            .read(cx)
            .editor()
            .rope()
            .line_text(0)
            .into_owned();
        let path = d.path.clone();
        if let Some(language) = self.detect_language(path.as_deref(), &first) {
            self.apply_language(doc, Some(language), cx);
        }
    }

    pub(crate) fn apply_language(
        &mut self,
        doc: DocId,
        language: Option<Arc<nv_syntax::Language>>,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.doc(doc) else { return };
        let language = language.filter(|_| !d.meta.syntax_disabled);
        d.for_each_editor(cx, |e| e.set_language(language.clone()));
        cx.notify();
    }

    fn pick_association(&mut self, doc: DocId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.doc(doc).and_then(|d| d.path.clone()) else {
            return;
        };
        let current = self
            .language_for(&path)
            .map_or(nv_editor::PLAIN_TEXT.id, |l| l.config.id);
        let key = association_key(&path);
        let items = association_picker_items(self, &key, current);
        let placeholder = strings::associate_placeholder(&association_label(&path));
        let pick = ItemsPick::new(items, Some(doc), None);
        self.show_quick(&placeholder, QuickKind::Items(pick), window, cx);
    }

    /// Write `files.associations[key] = id`: to the workspace's file when it already
    /// associates `key`, else the user's.
    fn associate_language(
        &mut self,
        doc: DocId,
        key: String,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_workspace = self
            .settings
            .workspace_file_value(FILES_ASSOCIATIONS)
            .and_then(|v| v.as_object().map(|o| o.contains_key(&key)))
            .unwrap_or(false);
        let (scope, base) = if in_workspace {
            (
                Scope::Workspace,
                self.settings.workspace_file_value(FILES_ASSOCIATIONS),
            )
        } else {
            (Scope::User, self.settings.user_value(FILES_ASSOCIATIONS))
        };
        let mut map = base
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        map.insert(key, serde_json::Value::String(id.to_string()));
        let change = Change::Set(
            FILES_ASSOCIATIONS.to_string(),
            serde_json::Value::Object(map),
        );
        if self
            .write_setting(scope, &change, DirtyPolicy::Refuse, window, cx)
            .is_ok()
        {
            // The settings are applied to the windows after this update: look afterwards.
            cx.defer_in(window, move |wb, _, cx| wb.redetect_language(doc, cx));
        }
    }

    /// Make every end of line of the document `ending`: one undo step.
    pub fn set_eol(&mut self, doc: DocId, ending: LineEnding, cx: &mut Context<Self>) {
        let Some(d) = self.doc(doc) else { return };
        // The views share the text: the first converts it, the others catch up.
        let result = d.primary_view().clone().update(cx, |v, cx| {
            v.update_editor(cx, |ed| ed.set_line_ending(ending))
        });
        if let Err(err) = result {
            tracing::warn!(%err, "end of line sequence not changed");
            return;
        }
        if let Some(d) = self.doc_mut(doc) {
            d.meta.line_ending = ending;
        }
    }

    /// Indent with spaces or tabs, tab size `size` (`spaces` `None`: only the size tabs
    /// show with). The document's editors take it, and keep it until the settings change.
    pub fn set_indentation(
        &mut self,
        doc: DocId,
        size: u32,
        spaces: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.doc(doc) else { return };
        d.for_each_editor(cx, |ed| match spaces {
            Some(spaces) => ed.set_indentation(spaces, Some(size)),
            None => ed.set_tab_display_size(size),
        });
    }
}

/// [`nv_fs::ReadOptions`] a background load owns.
#[derive(Clone)]
pub(crate) struct OwnedRead {
    explicit: Option<&'static str>,
    configured: String,
    auto_guess: bool,
    candidates: Vec<String>,
}

impl OwnedRead {
    pub(crate) fn options(&self) -> nv_fs::ReadOptions<'_> {
        nv_fs::ReadOptions {
            explicit: self.explicit,
            configured: &self.configured,
            auto_guess: self.auto_guess,
            candidates: &self.candidates,
        }
    }

    /// Reads `path` the way these options say.
    pub(crate) fn load(&self, path: &Path) -> Result<nv_fs::Loaded, nv_fs::FsError> {
        nv_fs::load_with(path, &self.options(), &mut |_| {})
    }

    /// Opens `path` streaming when its resolved encoding allows it (`nv_fs::stream`).
    pub(crate) fn load_streaming(
        &self,
        path: &Path,
        first_window: usize,
        pause: Option<nv_fs::stream::StreamPauseHandle>,
    ) -> Result<nv_fs::stream::Streamed, nv_fs::FsError> {
        match pause {
            Some(p) => {
                nv_fs::stream::load_streaming_with_pause(path, &self.options(), first_window, p)
            }
            None => nv_fs::stream::load_streaming(path, &self.options(), first_window),
        }
    }
}

/// The picker commands.
pub fn register_picker_commands(reg: &mut Registry<AppHandler>) {
    use crate::commands::register_on_workbench;
    register_on_workbench(
        reg,
        "workbench.action.editor.changeEncoding",
        "Change File Encoding",
        None,
        |wb, w, cx| wb.change_encoding(w, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.editor.changeLanguageMode",
        "Change Language Mode",
        None,
        |wb, w, cx| wb.change_language_mode(w, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.editor.changeEOL",
        "Change End of Line Sequence",
        None,
        |wb, w, cx| wb.change_eol(w, cx),
    );
    register_on_workbench(
        reg,
        "changeEditorIndentation",
        "Select Indentation",
        None,
        |wb, w, cx| wb.change_indentation(w, cx),
    );
    for (id, title, spaces) in [
        (
            "editor.action.indentUsingSpaces",
            "Indent Using Spaces",
            Some(true),
        ),
        (
            "editor.action.indentUsingTabs",
            "Indent Using Tabs",
            Some(false),
        ),
        (
            "editor.action.changeTabDisplaySize",
            "Change Tab Display Size",
            None,
        ),
    ] {
        register_on_workbench(reg, id, title, None, move |wb, w, cx| {
            wb.pick_tab_size(spaces, w, cx)
        });
    }
}
