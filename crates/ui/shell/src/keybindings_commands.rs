//! The commands that open the keybindings (VS Code's `preferences.contribution`,
//! `registerKeybindingsActions`), the `keybindings.editor.*` commands of the Keyboard Shortcuts
//! editor, and the one place `keybindings.json` is written from: [`Workbench::edit_keybindings`].
use crate::{
    commands::register_on_workbench,
    globals::{AppHandler, Commands},
    user::{load_user_keybindings, user_keybindings_file},
    workbench::Workbench,
};
use gpui::{App, Context, Window};
use nv_command::Registry;
use nv_keymap::{
    Keymap, Layer,
    edit::{self, EditError},
    editor_model::{EditorModel, KeybindingRow},
};

/// The bundle's nls strings, verbatim.
pub mod strings {
    pub use nv_keymap::edit::strings::{
        DIRTY, INVALID, NEW_FILE, NOT_AN_ARRAY, error_while_editing,
    };
    pub const EDITOR_TITLE: &str = "Keyboard Shortcuts"; // nls 25619
    pub const DEFAULT_KEYBINDINGS_NAME: &str = "Default Keybindings"; // nls 25626
}

/// A change to the user's `keybindings.json`.
#[derive(Clone, Debug)]
pub enum KeybindingEdit {
    Add {
        key: String,
        command: String,
        when: Option<String>,
    },
    Edit {
        row: KeybindingRow,
        key: String,
        when: Option<String>,
    },
    Remove(KeybindingRow),
    Reset(KeybindingRow),
}

/// What a `keybindings.editor.*` command does to the Keyboard Shortcuts editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeybindingsAction {
    Add,
    Define,
    Remove,
    Reset,
    Copy,
    CopyCommand,
    CopyTitle,
    ShowConflicts,
    ShowDefault,
    ShowUser,
    ToggleSortByPrecedence,
    RecordSearchKeys,
    Search,
    ClearSearchResults,
    FocusKeybindings,
    DefineWhen,
    AcceptWhen,
    RejectWhen,
    ClearSearchHistory,
}

/// `(id, title, category, action)`. The titles are the labels the bundle's menus give the
/// actions (nls 20373-20456); the ones VS Code registers as bare commands have the title of
/// their menu entry, or the id's last word, and are never listed in the palette.
const ACTIONS: &[(&str, &str, Option<&str>, KeybindingsAction)] = &[
    (
        "keybindings.editor.addKeybinding",
        "Add Keybinding...",
        None,
        KeybindingsAction::Add,
    ),
    (
        "keybindings.editor.defineKeybinding",
        "Change Keybinding...",
        None,
        KeybindingsAction::Define,
    ),
    (
        "keybindings.editor.removeKeybinding",
        "Remove Keybinding",
        None,
        KeybindingsAction::Remove,
    ),
    (
        "keybindings.editor.resetKeybinding",
        "Reset Keybinding",
        None,
        KeybindingsAction::Reset,
    ),
    (
        "keybindings.editor.copyKeybindingEntry",
        "Copy",
        None,
        KeybindingsAction::Copy,
    ),
    (
        "keybindings.editor.copyCommandKeybindingEntry",
        "Copy Command ID",
        None,
        KeybindingsAction::CopyCommand,
    ),
    (
        "keybindings.editor.copyCommandTitle",
        "Copy Command Title",
        None,
        KeybindingsAction::CopyTitle,
    ),
    (
        "keybindings.editor.showConflicts",
        "Show Same Keybindings",
        None,
        KeybindingsAction::ShowConflicts,
    ),
    (
        "keybindings.editor.showDefaultKeybindings",
        "Show System Keybindings",
        None,
        KeybindingsAction::ShowDefault,
    ),
    (
        "keybindings.editor.showUserKeybindings",
        "Show User Keybindings",
        None,
        KeybindingsAction::ShowUser,
    ),
    (
        "keybindings.editor.toggleSortByPrecedence",
        "Sort by Precedence (Highest first)",
        None,
        KeybindingsAction::ToggleSortByPrecedence,
    ),
    (
        "keybindings.editor.recordSearchKeys",
        "Record Keys",
        None,
        KeybindingsAction::RecordSearchKeys,
    ),
    (
        "keybindings.editor.searchKeybindings",
        "Focus Keybindings Search",
        None,
        KeybindingsAction::Search,
    ),
    (
        "keybindings.editor.clearSearchResults",
        "Clear Search Results",
        None,
        KeybindingsAction::ClearSearchResults,
    ),
    (
        "keybindings.editor.focusKeybindings",
        "Focus Keybindings",
        None,
        KeybindingsAction::FocusKeybindings,
    ),
    (
        "keybindings.editor.defineWhenExpression",
        "Change When Expression",
        None,
        KeybindingsAction::DefineWhen,
    ),
    (
        "keybindings.editor.acceptWhenExpression",
        "Accept When Expression",
        None,
        KeybindingsAction::AcceptWhen,
    ),
    (
        "keybindings.editor.rejectWhenExpression",
        "Reject When Expression",
        None,
        KeybindingsAction::RejectWhen,
    ),
    (
        "keybindings.editor.clearSearchHistory",
        "Clear Keyboard Shortcuts Search History",
        Some("Preferences"),
        KeybindingsAction::ClearSearchHistory,
    ),
];

type OpenRun = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);

const OPEN_COMMANDS: &[(&str, &str, Option<&str>, OpenRun)] = &[
    (
        "workbench.action.openGlobalKeybindings",
        "Open Keyboard Shortcuts",
        Some("Preferences"),
        |wb, w, cx| wb.open_keybindings_editor(w, cx),
    ),
    (
        "workbench.action.openGlobalKeybindingsFile",
        "Open Keyboard Shortcuts (JSON)",
        Some("Preferences"),
        |wb, w, cx| wb.open_keybindings_file(w, cx),
    ),
    (
        "workbench.action.openDefaultKeybindingsFile",
        "Open Default Keyboard Shortcuts (JSON)",
        Some("Preferences"),
        |wb, w, cx| wb.open_default_keybindings(w, cx),
    ),
];

pub fn register_keybindings_commands(reg: &mut Registry<AppHandler>) {
    for &(id, title, category, run) in OPEN_COMMANDS {
        register_on_workbench(reg, id, title, category, run);
    }
    for &(id, title, category, action) in ACTIONS {
        register_on_workbench(reg, id, title, category, move |wb, window, cx| {
            wb.keybindings_action(action, window, cx)
        });
    }
}

/// The text of the Default Keybindings document: every default rule, as the JSONC the keymap is
/// loaded from.
pub fn default_keybindings_text() -> String {
    Keymap::default_macos_json().to_string()
}

/// `(id, category, title)` of every command the editor lists: the commands VS Code's palette
/// lists, under its labels, and the ones registered here.
pub fn command_catalog(cx: &App) -> Vec<(String, String, String)> {
    use crate::palette_commands::{State, all, get};
    let mut out: Vec<(String, String, String)> = all()
        .filter(|c| c.state != State::Hidden)
        .map(|c| {
            (
                c.id.to_string(),
                c.category.to_string(),
                c.title.to_string(),
            )
        })
        .collect();
    for entry in cx.global::<Commands>().0.iter() {
        let id = entry.meta.id.0;
        if get(id).is_none() {
            out.push((
                id.to_string(),
                entry.meta.category.unwrap_or_default().to_string(),
                entry.meta.title.to_string(),
            ));
        }
    }
    out
}

/// The default keymap alone (nothing of the user's applied, every rule kept), for the model.
pub fn default_keymap() -> Keymap {
    let mut keymap = Keymap::new();
    keymap.load_layer(Layer::Default, Keymap::default_macos_json(), &|_| true);
    keymap
}

/// `{ "key", "command", "when" }` of `row` as the Copy action puts it on the clipboard.
pub fn entry_json(row: &KeybindingRow) -> String {
    let mut map = serde_json::Map::new();
    if let Some(key) = &row.key {
        map.insert("key".into(), key.clone().into());
    }
    map.insert("command".into(), row.command.clone().into());
    if let Some(when) = &row.when {
        map.insert("when".into(), when.clone().into());
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(map)).unwrap_or_default()
}

impl Workbench {
    /// The editor's data for the user's file as it is on disk now.
    pub fn keybindings_model(&self, cx: &App) -> EditorModel {
        let text = user_keybindings_file(cx)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        EditorModel::new(&default_keymap(), &text, &command_catalog(cx))
    }

    /// `workbench.action.openGlobalKeybindingsFile`: `keybindings.json`, created with the header
    /// comment and an empty array when absent.
    pub fn open_keybindings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = user_keybindings_file(cx) else {
            self.show_error("Unable to open keybindings: no home directory");
            cx.notify();
            return;
        };
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, strings::NEW_FILE));
            if let Err(err) = created {
                tracing::warn!(path = %path.display(), %err, "cannot create keybindings.json");
                self.show_error(format!("Unable to create '{}' ({err}).", path.display()));
                cx.notify();
                return;
            }
        }
        self.open_path(path, window, cx);
    }

    /// `workbench.action.openDefaultKeybindingsFile`: the read-only Default Keybindings document.
    pub fn open_default_keybindings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let language = if self.languages.by_id("jsonc").is_some() {
            "jsonc"
        } else {
            "json"
        };
        self.open_virtual_document(
            strings::DEFAULT_KEYBINDINGS_NAME,
            default_keybindings_text(),
            language,
            window,
            cx,
        );
    }

    /// Writes `edit` into the user's `keybindings.json` and loads it again. The file is refused
    /// while it is open with unsaved changes, while it is not an array and while it has a syntax
    /// error; the error is VS Code's text. Edits are made one after the other: this runs on the
    /// workbench's thread to the end before the next one starts.
    pub fn edit_keybindings(
        &mut self,
        edit: KeybindingEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(path) = user_keybindings_file(cx) else {
            return Err(strings::error_while_editing("there is no keybindings file"));
        };
        if self.dirty_settings_document(&path, cx).is_some() {
            return Err(strings::DIRTY.to_string());
        }
        // The settings writer's gate and atomic write; the edit is made on the text as it is now.
        let result = crate::settings::edit_jsonc_file(
            &path,
            crate::settings::JsoncShape::Array,
            strings::NEW_FILE,
            |text| {
                apply_edit(text, &edit).map_err(|e| match e {
                    EditError::NotAnArray => crate::settings::JsoncRefusal::Shape,
                    EditError::Invalid(_) => crate::settings::JsoncRefusal::Syntax,
                })
            },
        );
        match result {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(crate::settings::JsoncRefusal::Syntax) => {
                return Err(EditError::Invalid(String::new()).message().to_string());
            }
            Err(crate::settings::JsoncRefusal::Shape) => {
                return Err(EditError::NotAnArray.message().to_string());
            }
            Err(crate::settings::JsoncRefusal::Io(err)) => {
                return Err(strings::error_while_editing(&err));
            }
        }
        load_user_keybindings(cx, &path);
        // Every other window's Keyboard Shortcuts editor shows what was just written (this
        // window's is refreshed by the caller, which also reveals the row).
        let here = self.window;
        crate::settings::for_each_workbench(cx, move |wb, _, cx| {
            if wb.window != here {
                wb.sync_keybindings_editor(None, cx);
            }
        });
        // A keybindings.json open in a tab shows what was just written.
        self.check_documents_on_disk(None, window, cx);
        Ok(())
    }

    /// The Copy action: the row as `{ key, command, when }` on the clipboard.
    pub fn copy_keybinding_entry(&self, row: &KeybindingRow, cx: &mut App) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(entry_json(row)));
    }

    /// `workbench.action.openGlobalKeybindings`.
    pub fn open_keybindings_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_pane(crate::documents::PaneKind::Keybindings, window, cx);
        cx.notify();
    }
}

fn apply_edit(text: &str, edit: &KeybindingEdit) -> Result<String, EditError> {
    match edit {
        KeybindingEdit::Add { key, command, when } => {
            edit::add_keybinding(text, key, command, when.as_deref())
        }
        KeybindingEdit::Edit { row, key, when } => {
            edit::edit_keybinding(text, row, key, when.as_deref())
        }
        KeybindingEdit::Remove(row) => edit::remove_keybinding(text, row),
        KeybindingEdit::Reset(row) => edit::reset_keybinding(text, row),
    }
}
