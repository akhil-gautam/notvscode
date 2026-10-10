//! The status bar's pickers: Change Language Mode, Change End of Line Sequence and Select
//! Indentation (with the tab size step). Each is a pure function from the document's state to
//! [`PickItem`]s plus a handler for the picked [`PickAction`]; they share one
//! [`QuickKind::Items`] quick input.
//!
//! The texts are the bundle's (VS Code 1.141.0 `editorStatus`, its nls strings verbatim).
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
    fn new(label: impl Into<String>, action: PickAction) -> Self {
        Self {
            label: label.into(),
            description: None,
            separator: None,
            action,
        }
    }
    fn described(mut self, description: Option<String>) -> Self {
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
            // A file name pattern beats a path pattern, which beats a glob on the name; the
            // longest pattern (extension) wins within one.
            let rank = |pattern: &str| {
                if pattern.contains('/') {
                    1
                } else if pattern.contains(['*', '?']) {
                    0
                } else {
                    2
                }
            };
            let mut found = None;
            let mut best: Option<(i32, usize)> = None;
            for (pattern, value) in &map {
                let target = if pattern.contains('/') { &*full } else { &name };
                let key = (rank(pattern), pattern.len());
                if best.is_some_and(|b| b >= key) || !glob_match(pattern, target) {
                    continue;
                }
                let Some(id) = value.as_str() else { continue };
                // Plain text is a language too; one that is not here is no association.
                if id == nv_editor::PLAIN_TEXT.id {
                    found = Some(None);
                    best = Some(key);
                } else if let Some(lang) = self.languages.by_id(id) {
                    found = Some(Some(lang));
                    best = Some(key);
                }
            }
            if let Some(language) = found {
                return language;
            }
        }
        self.languages.for_path(path)
    }

    /// The language of a file by its name, else by the first line (`#!/usr/bin/env python3`).
    pub(crate) fn detect_language(
        &self,
        path: Option<&Path>,
        first_line: &str,
    ) -> Option<Arc<nv_syntax::Language>> {
        path.and_then(|p| self.language_for(p))
            .or_else(|| self.languages.for_first_line(first_line))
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
            PickAction::Nothing => {}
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
        match self.edit_settings(scope, &change, window, cx) {
            // The settings are applied to the windows after this update: look afterwards.
            Ok(_) => cx.defer_in(window, move |wb, _, cx| wb.redetect_language(doc, cx)),
            Err(err) => self.show_error(err),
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

/// The picker commands.
pub fn register_picker_commands(reg: &mut Registry<AppHandler>) {
    use crate::commands::register_on_workbench;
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
