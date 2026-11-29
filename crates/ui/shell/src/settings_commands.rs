//! The commands that open settings (VS Code's `preferences.contribution`) and the editor's own
//! keyboard commands (`settings.action.*`), plus the one place settings files are written
//! from: [`Workbench::write_setting`].
use crate::{
    commands::register_on_workbench,
    documents::{DocId, PaneKind, update_workbench},
    globals::AppHandler,
    quick_input::QuickKind,
    settings::{self, Change, EditError, edit_error_text, edit_settings_file},
    settings_editor::{SettingsEditor, SettingsFocus},
    workbench::Workbench,
};
use gpui::{App, Context, Entity, Window, WindowHandle};
use nv_command::Registry;
use nv_palette::QuickPickItem;
use nv_settings::editor_model::{Scope, default_settings_text};
use nv_workspace::notifications::{Action, ActionRun, Actions, NotificationSpec, Severity};

/// The bundle's nls strings, verbatim.
pub mod strings {
    pub const EDITOR_TITLE: &str = "Settings"; // nls 21393
    pub const DEFAULT_SETTINGS_NAME: &str = "Default Settings";
    pub const SELECT_LANGUAGE: &str = "Select Language"; // nls 21413
    /// `({0})`, nls 21412.
    pub fn language_description(id: &str) -> String {
        format!("({id})")
    }
    pub const SAVE_AND_RETRY: &str = "Save and Retry"; // nls 26115
    pub const OPEN_SETTINGS: &str = "Open Settings"; // nls 26110
    pub const ACCESSIBILITY_QUERY: &str = "@tag:accessibility";
    pub const TRUST_QUERY: &str = "@tag:workspaceTrust";
}

/// What a settings write does when its file is open with unsaved changes (the bundle's
/// `handleDirtyFile`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirtyPolicy {
    /// Save the file, then write: the Settings editor (`handleDirtyFile: "save"`, WB 8349086)
    /// and "Save and Retry".
    Save,
    /// Refuse with error 9 (nls 26076/26078) and the buttons "Save and Retry" and "Open
    /// Settings": every other writer.
    Refuse,
}

/// What `settings.action.*` does to the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    Search,
    ClearSearchResults,
    FocusList,
    FocusToc,
    FocusControl,
    FocusLevelUp,
    FocusFromSearch,
    FocusFromSearchOnEnter,
    FocusSearchFromSettings,
    FocusSettingsFile,
    ShowContextMenu,
    ShowPreviousSearch,
    SuggestFilters,
}

const ACTIONS: &[(&str, &str, Option<&str>, SettingsAction)] = &[
    // Titles and categories: the palette fixture's rows where VS Code lists the command, else
    // the bundle's own (nls 21395..21404, 21455).
    (
        "settings.action.search",
        "Focus Settings Search",
        Some("Preferences"),
        SettingsAction::Search,
    ),
    (
        "settings.action.clearSearchResults",
        "Clear Settings Search Results",
        Some("Preferences"),
        SettingsAction::ClearSearchResults,
    ),
    (
        "settings.action.focusSettingsList",
        "Focus settings list",
        None,
        SettingsAction::FocusList,
    ),
    (
        "settings.action.focusTOC",
        "Focus Settings Table of Contents",
        Some("Preferences"),
        SettingsAction::FocusToc,
    ),
    (
        "settings.action.focusSettingControl",
        "Focus Setting Control",
        None,
        SettingsAction::FocusControl,
    ),
    (
        "settings.action.focusLevelUp",
        "Move Focus Up One Level",
        Some("Preferences"),
        SettingsAction::FocusLevelUp,
    ),
    (
        "settings.action.focusSettingsFromSearch",
        "Focus First Setting from Search",
        None,
        SettingsAction::FocusFromSearch,
    ),
    (
        "settings.action.focusSettingsFromSearchOnEnter",
        "Focus First Setting from Search",
        None,
        SettingsAction::FocusFromSearchOnEnter,
    ),
    (
        "settings.action.focusSearchFromSettings",
        "Focus Settings Search from Settings",
        None,
        SettingsAction::FocusSearchFromSettings,
    ),
    (
        "settings.action.focusSettingsFile",
        "Focus settings file",
        None,
        SettingsAction::FocusSettingsFile,
    ),
    (
        "settings.action.showContextMenu",
        "Show Setting Context Menu",
        Some("Preferences"),
        SettingsAction::ShowContextMenu,
    ),
    (
        "settings.action.showPreviousSearch",
        "Show Previous Search in Settings",
        None,
        SettingsAction::ShowPreviousSearch,
    ),
    (
        "settings.action.suggestFilters",
        "Filter Settings",
        None,
        SettingsAction::SuggestFilters,
    ),
];

type OpenRun = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);

const OPEN_COMMANDS: &[(&str, &str, Option<&str>, OpenRun)] = &[
    (
        "workbench.action.openSettings",
        "Open Settings",
        None,
        |wb, w, cx| wb.open_settings(w, cx),
    ),
    (
        "workbench.action.openSettings2",
        "Open Settings (UI)",
        Some("Preferences"),
        |wb, w, cx| {
            wb.open_settings_editor(Scope::User, None, w, cx);
        },
    ),
    (
        "workbench.action.openGlobalSettings",
        "Open User Settings",
        Some("Preferences"),
        |wb, w, cx| {
            wb.open_settings_editor(Scope::User, None, w, cx);
        },
    ),
    (
        "workbench.action.openSettingsJson",
        "Open User Settings (JSON)",
        Some("Preferences"),
        |wb, w, cx| wb.open_user_settings(w, cx),
    ),
    (
        "workbench.action.openRawDefaultSettings",
        "Open Default Settings (JSON)",
        Some("Preferences"),
        |wb, w, cx| wb.open_default_settings(w, cx),
    ),
    (
        "workbench.action.openWorkspaceSettings",
        "Open Workspace Settings",
        Some("Preferences"),
        |wb, w, cx| {
            if wb.folder.is_some() {
                wb.open_settings_editor(Scope::Workspace, None, w, cx);
            }
        },
    ),
    (
        "workbench.action.openWorkspaceSettingsFile",
        "Open Workspace Settings (JSON)",
        Some("Preferences"),
        |wb, w, cx| wb.open_workspace_settings_file(w, cx),
    ),
    (
        "workbench.action.openAccessibilitySettings",
        "Open Accessibility Settings",
        Some("Preferences"),
        |wb, w, cx| {
            wb.open_settings_editor(Scope::User, Some(strings::ACCESSIBILITY_QUERY), w, cx);
        },
    ),
    (
        "workbench.action.configureLanguageBasedSettings",
        "Configure Language Specific Settings...",
        // `registerSettingsActions` (1.143.0 offset 8529388): `id:N9.ID, title:N9.LABEL,
        // category:Wx ("Preferences"), f1:true`.
        Some("Preferences"),
        |wb, w, cx| wb.pick_language_for_settings(w, cx),
    ),
];

pub fn register_settings_commands(reg: &mut Registry<AppHandler>) {
    for &(id, title, category, run) in OPEN_COMMANDS {
        register_on_workbench(reg, id, title, category, run);
    }
    for &(id, title, category, action) in ACTIONS {
        // A plain `fn` per action: `register_on_workbench` takes a `Copy` closure.
        register_on_workbench(reg, id, title, category, move |wb, window, cx| {
            wb.settings_action(action, window, cx)
        });
    }
}

/// The rows of the language picker: the language names, sorted, each with its id.
pub struct LanguagePick {
    /// Language ids, one per shown row.
    pub rows: Vec<&'static str>,
}

impl Workbench {
    /// `workbench.action.openSettings`: the editor, or `settings.json` when
    /// `workbench.settings.editor` is `json`.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_query(None, window, cx);
    }

    /// `openUserSettings({ query })` (and `openSettings`): the Settings editor on `query`, or
    /// `settings.json` when `workbench.settings.editor` is `json`.
    pub fn open_settings_query(
        &mut self,
        query: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let json = self
            .settings
            .value("workbench.settings.editor")
            .and_then(|v| v.as_str().map(|s| s == "json"))
            .unwrap_or(false);
        if json {
            self.open_user_settings(window, cx);
        } else {
            self.open_settings_editor(Scope::User, query, window, cx);
        }
    }

    /// The Settings editor tab, showing `scope` and (when given) `query`.
    pub fn open_settings_editor(
        &mut self,
        scope: Scope,
        query: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_pane(PaneKind::Settings, window, cx);
        if let Some(view) = self.settings_editor_view() {
            view.update(cx, |editor, cx| {
                editor.show(scope, query.unwrap_or(""), window, cx);
            });
        }
        cx.notify();
    }

    #[doc(hidden)]
    pub fn settings_editor_view(&self) -> Option<Entity<SettingsEditor>> {
        self.documents
            .iter()
            .filter_map(|d| d.pane.as_ref())
            .find(|p| p.kind == PaneKind::Settings)
            .and_then(|p| p.view.clone().downcast::<SettingsEditor>().ok())
    }

    /// The open Settings editor's scope and query. For tests.
    #[doc(hidden)]
    pub fn settings_editor_state(&self, cx: &gpui::App) -> Option<(Scope, String)> {
        let view = self.settings_editor_view()?;
        let editor = view.read(cx);
        Some((editor.scope, editor.query.clone()))
    }

    /// `workbench.action.openRawDefaultSettings`: the read-only Default Settings document.
    pub fn open_default_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_virtual_document(
            strings::DEFAULT_SETTINGS_NAME,
            default_settings_text(),
            "json",
            window,
            cx,
        );
    }

    /// `workbench.action.openWorkspaceSettingsFile`: `.vscode/settings.json` of the folder,
    /// created as `{\n}` when absent.
    pub fn open_workspace_settings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let path = nv_settings::workspace_settings_path(&folder);
        if let Err(err) = settings::create_if_not_exists(&path) {
            tracing::warn!(path = %path.display(), %err, "cannot create workspace settings");
            self.show_error(format!("Unable to create '{}' ({err}).", path.display()));
            cx.notify();
            return;
        }
        self.open_path(path, window, cx);
    }

    /// `workbench.action.configureLanguageBasedSettings`: pick a language, then `settings.json`
    /// with an empty `"[<id>]": {}` entry and the cursor inside it.
    pub fn pick_language_for_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut languages: Vec<_> = self
            .languages
            .languages()
            .iter()
            .map(|l| (l.config.name, l.config.id))
            .collect();
        languages.sort_by_key(|(name, _)| name.to_lowercase());
        let pick = LanguagePick {
            rows: languages.iter().map(|(_, id)| *id).collect(),
        };
        self.show_quick(
            strings::SELECT_LANGUAGE,
            QuickKind::Language(pick),
            window,
            cx,
        );
    }

    /// The rows of the language picker for `query`.
    pub(crate) fn language_rows(&self, query: &str) -> (Vec<QuickPickItem>, Vec<&'static str>) {
        let query = query.trim().to_lowercase();
        let mut languages: Vec<_> = self
            .languages
            .languages()
            .iter()
            .map(|l| (l.config.name, l.config.id))
            .filter(|(name, id)| {
                query.is_empty()
                    || name.to_lowercase().contains(&query)
                    || id.to_lowercase().contains(&query)
            })
            .collect();
        languages.sort_by_key(|(name, _)| name.to_lowercase());
        let items = languages
            .iter()
            .map(|(name, id)| QuickPickItem {
                label: (*name).to_string(),
                description: Some(strings::language_description(id)),
                ..QuickPickItem::default()
            })
            .collect();
        (items, languages.into_iter().map(|(_, id)| id).collect())
    }

    pub(crate) fn accept_language_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(QuickKind::Language(pick)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let Some(id) = pick.rows.get(row).copied() else {
            return;
        };
        self.close_quick(window, cx);
        self.open_language_settings(id, window, cx);
    }

    /// The user's `settings.json` with an entry `"[<id>]": {}` (kept when there already) and
    /// the cursor between its braces.
    pub(crate) fn open_language_settings(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = format!("[{id}]");
        if self.edit_settings_if_absent(&key, window, cx).is_err() {
            return;
        }
        let Some(path) = settings::user_settings_file(cx) else {
            return;
        };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let inside = cursor_in_block(&text, &key);
        // Line and character (UTF-16) of the spot between the braces.
        let before = &text[..inside];
        let line = before.matches('\n').count() as u32;
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let character = text[start..inside].encode_utf16().count() as u32;
        let at = nv_lsp::lsp::Position::new(line, character);
        self.reveal_lsp_range_as(
            path,
            nv_lsp::lsp::Range::new(at, at),
            true,
            crate::navigation::SelectionSource::Jump,
            window,
            cx,
        );
    }

    fn edit_settings_if_absent(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let present = settings::user_settings_file(cx)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| nv_settings::Layer::parse_value(&text).ok())
            .is_some_and(|v| v.get(key).is_some());
        if present {
            return Ok(());
        }
        self.write_setting(
            Scope::User,
            &Change::Set(key.to_string(), serde_json::json!({})),
            DirtyPolicy::Refuse,
            window,
            cx,
        )
        .map(|_| ())
    }

    /// `updateValue(key, value)` with no target: the value goes into the most specific layer
    /// that defines `key` (`deriveConfigurationTargets`: the workspace file if it has the key,
    /// else the user's), so a workspace override is changed and not shadowed. Nothing is
    /// written when the value in effect already is `value`. A failure is shown (see
    /// [`Self::write_setting`]).
    pub fn write_setting_where_defined(
        &mut self,
        key: &str,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.settings.value(key).as_ref() == Some(&value) {
            return Ok(());
        }
        let in_workspace = self.folder.is_some()
            && !nv_settings::is_application_scoped(key)
            && self.settings.workspace_file_value(key).is_some();
        let (scope, change) = if in_workspace {
            (Scope::Workspace, Change::Set(key.to_string(), value))
        } else if self.settings.default_value(key).as_ref() == Some(&value) {
            // The user file is the only target: a value that is the default leaves the file
            // (`deriveConfigurationTargets` with one user target and `value == defaultValue`
            // sets `undefined`, bundle 18976255).
            (Scope::User, Change::Remove(key.to_string()))
        } else {
            (Scope::User, Change::Set(key.to_string(), value))
        };
        self.write_setting(scope, &change, DirtyPolicy::Refuse, window, cx)
            .map(|_| ())
    }

    /// The one writer of the user's and the workspace's `settings.json` (the bundle's
    /// `ConfigurationEditing.writeConfiguration`): write `change` into the file of `scope`,
    /// apply it, and let a tab that has the file open show it. An application-scope key is never
    /// written into the workspace file, and a file that is not a JSONC object is refused. A file
    /// open with unsaved changes is saved first or refused, as `policy` says.
    ///
    /// A failure is shown here, as the bundle's `onError` does, and its text returned so the
    /// caller can undo what it showed. Whether the file changed; `Ok(false)` also when the file
    /// is saved first, the write following the save.
    pub fn write_setting(
        &mut self,
        scope: Scope,
        change: &Change,
        policy: DirtyPolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let workspace = scope == Scope::Workspace;
        let path = match scope {
            // The loaded file: without one (tests) nothing is written.
            Scope::User => cx
                .try_global::<settings::UserSettings>()
                .and_then(|u| u.path.clone()),
            Scope::Workspace => self
                .folder
                .as_deref()
                .map(nv_settings::workspace_settings_path),
        };
        let Some(path) = path else {
            tracing::warn!(key = change.key(), "setting not written: no settings file");
            return Err("Unable to write into settings: there is no settings file".to_string());
        };
        let text = |e: EditError| edit_error_text(&e, workspace);
        // A refusal that needs no file first: the key can never go there.
        if workspace && nv_settings::is_application_scoped(change.key()) {
            let err = text(EditError::ApplicationScopeInWorkspace(
                change.key().to_string(),
            ));
            self.show_error(err.clone());
            cx.notify();
            return Err(err);
        }
        if let Some((owner, id)) = self.dirty_settings_document(&path, cx) {
            match policy {
                DirtyPolicy::Refuse => {
                    let err = text(EditError::Dirty);
                    self.prompt_dirty_settings(scope, change, err.clone(), cx);
                    return Err(err);
                }
                DirtyPolicy::Save => {
                    let here = owner
                        .is_none()
                        .then(|| self.save_document(id, false, window, cx));
                    let change = change.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let saved = match (here, owner) {
                            (Some(saved), _) => saved,
                            // Saved by the window that has it open.
                            (None, Some(owner)) => {
                                let save = crate::documents::update_window_workbench(
                                    owner.into(),
                                    cx,
                                    |wb, window, cx| wb.save_document(id, false, window, cx),
                                )
                                .await;
                                match save {
                                    Some(saved) => saved,
                                    None => return,
                                }
                            }
                            (None, None) => return,
                        };
                        // A failed save shows its own error.
                        if !saved.await {
                            return;
                        }
                        // Dirty again by now, the file is not saved a second time.
                        update_workbench(&this, cx, move |wb, window, cx| {
                            wb.write_setting(scope, &change, DirtyPolicy::Refuse, window, cx)
                                .ok();
                        })
                        .await;
                    })
                    .detach();
                    return Ok(false);
                }
            }
        }
        let changed = match edit_settings_file(&path, change) {
            Ok(changed) => changed,
            Err(err) => {
                let err = text(err);
                self.show_error(err.clone());
                cx.notify();
                return Err(err);
            }
        };
        if changed {
            match scope {
                Scope::User => settings::reload_user_settings(cx),
                Scope::Workspace => self.reload_workspace_settings(window, cx),
            }
            // A settings.json open in a tab, in any window, shows what was just written.
            settings::for_each_workbench(cx, move |wb, window, cx| {
                wb.check_documents_on_disk(Some(std::slice::from_ref(&path)), window, cx)
            });
        }
        Ok(changed)
    }

    /// [`Self::write_setting`] of `key` = `value` into the user's file, refused while the file
    /// has unsaved changes: what the toggles and the "don't ask again" answers write.
    pub(crate) fn write_user_setting(
        &mut self,
        key: &str,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let change = Change::Set(key.to_string(), value);
        self.write_setting(Scope::User, &change, DirtyPolicy::Refuse, window, cx)
    }

    /// The document of the settings file at `path` when it is open with unsaved changes, in
    /// this window (`None`) or in another window of the process (FWC-m1: one process holds
    /// every window, so none writes under another's unsaved text).
    pub(crate) fn dirty_settings_document(
        &self,
        path: &std::path::Path,
        cx: &App,
    ) -> Option<(Option<WindowHandle<Workbench>>, DocId)> {
        let key = crate::documents::dedupe_key(path);
        let dirty_in = |wb: &Workbench| {
            wb.documents
                .iter()
                .find(|d| {
                    (d.path.as_deref() == Some(path) || d.key.as_ref() == Some(&key))
                        && d.is_dirty(cx)
                })
                .map(|d| d.id)
        };
        if let Some(id) = dirty_in(self) {
            return Some((None, id));
        }
        let me = self.window.window_id();
        cx.windows()
            .into_iter()
            .filter(|w| w.window_id() != me)
            .filter_map(|w| w.downcast::<Workbench>())
            .find_map(|w| {
                let id = dirty_in(w.read(cx).ok()?)?;
                Some((Some(w), id))
            })
    }

    /// Error 9 (`onConfigurationFileDirtyError`, WB 18939000): the message with "Save and
    /// Retry", which writes again saving the file first, and "Open Settings".
    fn prompt_dirty_settings(
        &mut self,
        scope: Scope,
        change: &Change,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let workspace = scope == Scope::Workspace;
        let value = match change {
            Change::Set(_, value) => Some(value.to_string()),
            Change::Remove(_) => None,
        };
        let button = |id: &str, label: &str, run| Action {
            id: id.into(),
            label: label.into(),
            command: None,
            run: Some(run),
        };
        self.notify(
            NotificationSpec {
                severity: Some(Severity::Error),
                message,
                actions: Actions {
                    primary: vec![
                        button(
                            "save-and-retry",
                            strings::SAVE_AND_RETRY,
                            ActionRun::RetrySettingWrite {
                                workspace,
                                key: change.key().to_string(),
                                value,
                            },
                        ),
                        button(
                            "open-settings",
                            strings::OPEN_SETTINGS,
                            ActionRun::OpenSettingsFile { workspace },
                        ),
                    ],
                    secondary: Vec::new(),
                },
                ..Default::default()
            },
            cx,
        );
        cx.notify();
    }

    /// "Save and Retry" of error 9.
    pub(crate) fn retry_setting_write(
        &mut self,
        workspace: bool,
        key: String,
        value: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = match value {
            None => Change::Remove(key),
            Some(json) => match serde_json::from_str(&json) {
                Ok(value) => Change::Set(key, value),
                Err(_) => return,
            },
        };
        let scope = if workspace {
            Scope::Workspace
        } else {
            Scope::User
        };
        self.write_setting(scope, &change, DirtyPolicy::Save, window, cx)
            .ok();
    }

    /// "Open Settings" of error 9: the settings file as JSON (`openSettings` with
    /// `jsonEditor: true`).
    pub(crate) fn open_settings_file(
        &mut self,
        workspace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if workspace {
            self.open_workspace_settings_file(window, cx);
        } else {
            self.open_user_settings(window, cx);
        }
    }

    /// `settings.action.*`.
    pub fn settings_action(
        &mut self,
        action: SettingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.settings_editor_view() else {
            return;
        };
        view.update(cx, |editor, cx| {
            use SettingsAction as A;
            use SettingsFocus as F;
            match action {
                A::Search | A::SuggestFilters | A::FocusSearchFromSettings => {
                    editor.focus_search(window, cx)
                }
                A::ClearSearchResults => {
                    editor.set_query_now("", cx);
                    editor.focus_search(window, cx);
                }
                A::FocusList | A::FocusFromSearch | A::FocusFromSearchOnEnter => {
                    editor.focus_body(F::FirstRow, window, cx)
                }
                A::FocusToc => editor.focus_body(F::Toc, window, cx),
                A::FocusControl => editor.focus_body(F::Control, window, cx),
                A::FocusLevelUp => {
                    // Control -> row -> TOC -> search box (VS Code's `focusLevelUp`).
                    match editor.focus_target {
                        F::Control => editor.focus_body(F::List, window, cx),
                        F::List | F::FirstRow => editor.focus_body(F::Toc, window, cx),
                        _ => editor.focus_search(window, cx),
                    }
                }
                A::ShowPreviousSearch => {
                    let next = match editor.history_cursor {
                        None => editor.history.len().checked_sub(1),
                        Some(i) => i.checked_sub(1),
                    };
                    if let Some(i) = next {
                        let q = editor.history[i].clone();
                        editor.set_query_now(&q, cx);
                        editor.history_cursor = Some(i);
                    }
                }
                A::FocusSettingsFile | A::ShowContextMenu => {}
            }
        });
        if action == SettingsAction::FocusSettingsFile {
            self.open_user_settings(window, cx);
        }
        cx.notify();
    }

    /// `inSettingsEditor` and the keys of the focused part of it.
    pub(crate) fn write_settings_context(&self, keys: &mut nv_keymap::ContextKeys, cx: &gpui::App) {
        use SettingsFocus as F;
        let in_editor = self
            .active_document()
            .and_then(|d| d.pane.as_ref())
            .is_some_and(|p| p.kind == PaneKind::Settings);
        let target = self
            .settings_editor_view()
            .filter(|_| in_editor)
            .map(|v| v.read(cx).focus_target)
            .unwrap_or_default();
        keys.set_bool("inSettingsEditor", in_editor);
        keys.set_bool("inSettingsJSONEditor", false);
        keys.set_bool("inSettingsSearch", in_editor && target == F::Search);
        keys.set_bool("settingsTocRowFocus", in_editor && target == F::Toc);
        keys.set_bool(
            "settingRowFocus",
            in_editor && matches!(target, F::List | F::Control | F::FirstRow),
        );
        keys.set_bool("settingFirstRowFocus", in_editor && target == F::FirstRow);
    }
}

/// The byte offset between the braces of the top-level `"<key>": {` entry of `text` (an empty
/// block), or before the closing brace of one that has content; the end of the text when
/// there is no such entry.
fn cursor_in_block(text: &str, key: &str) -> usize {
    let needle = format!("\"{key}\"");
    let Some(at) = text.find(&needle) else {
        return text.len();
    };
    let Some(open) = text[at..].find('{').map(|i| at + i + 1) else {
        return text.len();
    };
    let close = text[open..].find('}').map_or(open, |i| open + i);
    if text[open..close].trim().is_empty() {
        open
    } else {
        close
    }
}
