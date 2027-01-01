//! What notvscode remembers between sessions (VS Code's `storage.json` / state database):
//! recently opened folders and files (File > Open Recent, `workbench.action.openRecent`)
//! and each folder's editor history (Quick Open's "recently opened").
use crate::{session::SessionState, trust::TrustStore};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

/// Entries kept per recent list (VS Code keeps 500 and shows fewer in menus).
pub const MAX_RECENT: usize = 500;
/// Editor history entries per folder (VS Code `HistoryService` `MAX_HISTORY_ITEMS`).
pub const MAX_EDITOR_HISTORY: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Storage {
    pub recent_folders: Vec<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    editor_history: BTreeMap<PathBuf, Vec<PathBuf>>,
    /// Command ids run from the command palette, most recent first ("recently used").
    pub recent_commands: Vec<String>,
    /// `expandSuggestionDocs`: the suggest widget shows the focused item's documentation.
    pub expand_suggestion_docs: bool,
    /// Workspace Trust: the trusted folders and the two small flags VS Code keeps beside them.
    /// Read leniently, so a damaged value costs the trust list and nothing else.
    pub workspace_trust: TrustStore,
    /// The windows to restore at the next launch. Read leniently: a damaged session costs the
    /// session, never the rest of the file.
    #[serde(
        deserialize_with = "lenient_session",
        skip_serializing_if = "SessionState::is_empty"
    )]
    pub session: SessionState,
    /// Per-folder flags (VS Code's WORKSPACE-scope storage).
    #[serde(deserialize_with = "lenient_flags")]
    workspace_flags: BTreeMap<PathBuf, WorkspaceFlags>,
    /// The status bar entries the user hid (`workbench.statusbar.hidden`, a JSON array of
    /// entry ids in the profile's storage). Read leniently: anything but an array of strings
    /// hides nothing.
    #[serde(
        rename = "workbench.statusbar.hidden",
        deserialize_with = "lenient_strings",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub status_hidden: Vec<String>,
    /// `notifications.doNotDisturbMode` (`GLOBAL_FILTER_SETTINGS_KEY`): anything but `true`
    /// reads as off.
    #[serde(
        rename = "notifications.doNotDisturbMode",
        deserialize_with = "lenient_bool",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub notifications_dnd: bool,
    /// `notifications.perSourceDoNotDisturbMode` (`PER_SOURCE_FILTER_SETTINGS_KEY`): the ids of
    /// the sources whose notifications are silenced. Read leniently like the hidden entries.
    #[serde(
        rename = "notifications.perSourceDoNotDisturbMode",
        deserialize_with = "lenient_strings",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub notifications_silenced: Vec<String>,
    /// The notices "Don't Show Again" was chosen for: the ids `notify` was given as
    /// `neverShowAgain.id`, which VS Code stores as boolean keys in the application scope.
    /// Read leniently like the hidden entries.
    #[serde(
        rename = "neverShowAgain",
        deserialize_with = "lenient_strings",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub never_show_again: Vec<String>,
    /// The git extension's `autofetch.didInformUser` (its `globalState`): the question "Would
    /// you like to periodically run git fetch?" was answered Yes or No.
    #[serde(
        rename = "autofetch.didInformUser",
        deserialize_with = "lenient_bool",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub git_autofetch_informed: bool,
    /// Who wrote a function is shown above it.
    #[serde(
        rename = "git.showAuthors",
        deserialize_with = "lenient_bool",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub git_authors: bool,
    /// Initials show for everybody, and no profile photo is looked for.
    #[serde(
        rename = "git.hidePhotos",
        deserialize_with = "lenient_bool",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub git_photos_hidden: bool,
    /// The git extension's `confirmBranchPublish` (its `globalState`, read with default
    /// true): `Some(false)` after the publish question's "OK, Don't Ask Again" (GE 675761).
    /// Read leniently: anything but a boolean is unset.
    #[serde(
        rename = "confirmBranchPublish",
        deserialize_with = "lenient_opt_bool",
        skip_serializing_if = "Option::is_none"
    )]
    pub git_confirm_branch_publish: Option<bool>,
    /// View state VS Code keeps in WORKSPACE-scope storage as JSON text under a key (the
    /// Outline's `outline/state`, the Explorer panes' collapsed flags), by folder. Read
    /// leniently: an entry that is not text is dropped.
    #[serde(
        rename = "viewState",
        deserialize_with = "lenient_text_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    view_state: BTreeMap<String, String>,
}

impl Storage {
    fn view_key(folder: Option<&Path>, key: &str) -> String {
        format!(
            "{}\u{0}{key}",
            folder.map(|f| f.display().to_string()).unwrap_or_default()
        )
    }

    /// The text stored under `key` for the window's folder (`None`: no folder).
    pub fn view_state(&self, folder: Option<&Path>, key: &str) -> Option<&str> {
        self.view_state
            .get(&Self::view_key(folder, key))
            .map(String::as_str)
    }

    pub fn set_view_state(&mut self, folder: Option<&Path>, key: &str, text: String) {
        self.view_state.insert(Self::view_key(folder, key), text);
    }

    /// Whether "Don't Show Again" was chosen for the notice `id`.
    pub fn is_never_show_again(&self, id: &str) -> bool {
        self.never_show_again.iter().any(|n| n == id)
    }

    /// Remember "Don't Show Again" for `id`.
    pub fn set_never_show_again(&mut self, id: &str) {
        if !self.is_never_show_again(id) {
            self.never_show_again.push(id.to_string());
        }
    }
}

/// Per-folder flags VS Code keeps in WORKSPACE-scope storage (`store(key, true, 1, 1)`):
/// `workspace.trust.startupPrompt.shown` (`Ezn`) and `workbench.banner.restrictedMode.dismissed`
/// (`_zn`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkspaceFlags {
    pub trust_prompt_shown: bool,
    pub restricted_banner_dismissed: bool,
}

fn lenient_session<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<SessionState, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(SessionState::from_value(&value))
}

/// The strings of an array; any other value is empty.
fn lenient_bool<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_bool().unwrap_or(false))
}

fn lenient_opt_bool<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<bool>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_bool())
}

/// The string values of an object; anything else is empty.
fn lenient_text_map<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default())
}

fn lenient_strings<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

/// Entries with a relative path or the wrong shape are skipped; a non-object value is empty.
fn lenient_flags<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<PathBuf, WorkspaceFlags>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let Some(object) = value.as_object() else {
        return Ok(BTreeMap::new());
    };
    Ok(object
        .iter()
        .filter(|(path, _)| Path::new(path.as_str()).is_absolute())
        .filter_map(|(path, flags)| {
            let flags = serde_json::from_value(flags.clone()).ok()?;
            Some((PathBuf::from(path), flags))
        })
        .collect())
}

fn push_front(list: &mut Vec<PathBuf>, path: PathBuf, cap: usize) {
    list.retain(|p| *p != path);
    list.insert(0, path);
    list.truncate(cap);
}

impl Storage {
    /// `~/Library/Application Support/notvscode/storage.json`. `None` without `$HOME`.
    pub fn default_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/notvscode/storage.json"))
    }

    /// Read `path`; a missing or unreadable file is an empty storage (logged).
    pub fn load(path: &Path) -> Storage {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Storage::default(),
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "cannot read storage");
                return Storage::default();
            }
        };
        serde_json::from_str(&text).unwrap_or_else(|err| {
            tracing::warn!(path = %path.display(), %err, "storage is not valid; starting empty");
            Storage::default()
        })
    }

    /// Write atomically (temp file + rename), creating the directory.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        Self::write_json(path, &self.to_json()?)
    }

    /// What [`Storage::save`] writes.
    pub fn to_json(&self) -> std::io::Result<String> {
        serde_json::to_string_pretty(self).map_err(std::io::Error::other)
    }

    /// Write `json` (from [`Storage::to_json`]) to `path` atomically, creating the directory.
    pub fn write_json(path: &Path, json: &str) -> std::io::Result<()> {
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(json.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn add_recent_folder(&mut self, folder: PathBuf) {
        push_front(&mut self.recent_folders, folder, MAX_RECENT);
    }

    pub fn add_recent_file(&mut self, file: PathBuf) {
        push_front(&mut self.recent_files, file, MAX_RECENT);
    }

    pub fn remove_recent(&mut self, path: &Path) {
        self.recent_folders.retain(|p| p != path);
        self.recent_files.retain(|p| p != path);
    }

    /// Remember `id` as the most recently used command; `limit` is
    /// `workbench.commandPalette.history` (0 remembers none).
    pub fn add_recent_command(&mut self, id: &str, limit: usize) {
        self.recent_commands.retain(|c| c != id);
        self.recent_commands.insert(0, id.to_string());
        self.recent_commands.truncate(limit);
    }

    /// The palette's "Remove from Recently Used".
    pub fn remove_recent_command(&mut self, id: &str) {
        self.recent_commands.retain(|c| c != id);
    }

    /// `workbench.action.clearRecentFiles`: the recent folders and files, and every folder's
    /// editor history (VS Code also calls `historyService.clearRecentlyOpened`, which empties
    /// Quick Open's "recently opened").
    pub fn clear_recent(&mut self) {
        self.recent_folders.clear();
        self.recent_files.clear();
        self.editor_history.clear();
    }

    /// Files opened in `folder`, most recent first.
    pub fn editor_history(&self, folder: &Path) -> &[PathBuf] {
        self.editor_history
            .get(folder)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn add_editor_history(&mut self, folder: &Path, file: PathBuf) {
        let list = self.editor_history.entry(folder.to_path_buf()).or_default();
        push_front(list, file, MAX_EDITOR_HISTORY);
        // Past the recent list's size, the history of folders that left it goes.
        if self.editor_history.len() > MAX_RECENT {
            let keep: std::collections::HashSet<&PathBuf> = self.recent_folders.iter().collect();
            self.editor_history
                .retain(|f, _| keep.contains(f) || f == folder);
        }
    }

    /// The Workspace Trust flags of `folder` (all false when none were stored).
    pub fn flags(&self, folder: &Path) -> WorkspaceFlags {
        self.workspace_flags
            .get(folder)
            .copied()
            .unwrap_or_default()
    }

    pub fn flags_mut(&mut self, folder: &Path) -> &mut WorkspaceFlags {
        self.workspace_flags
            .entry(folder.to_path_buf())
            .or_default()
    }

    /// How many folders have a history.
    pub fn editor_history_folders(&self) -> usize {
        self.editor_history.len()
    }

    /// `from` was renamed or moved to `to`: its entry, and those under it (a folder), follow
    /// in place. An entry that lands on one already there keeps the more recent position.
    pub fn rename_editor_history(&mut self, folder: &Path, from: &Path, to: &Path) {
        let Some(list) = self.editor_history.get_mut(folder) else {
            return;
        };
        let mut seen = std::collections::HashSet::new();
        *list = list
            .drain(..)
            .map(|p| match p.strip_prefix(from) {
                Ok(rest) if rest.as_os_str().is_empty() => to.to_path_buf(),
                Ok(rest) => to.join(rest),
                Err(_) => p,
            })
            .filter(|p| seen.insert(p.clone()))
            .collect();
    }

    /// `path` was deleted: it and everything under it leave the history.
    pub fn forget_editor_history_under(&mut self, folder: &Path, path: &Path) {
        if let Some(list) = self.editor_history.get_mut(folder) {
            list.retain(|p| !p.starts_with(path));
        }
    }

    /// Quick Open's "Remove from Recently Opened" and deleted files.
    pub fn remove_editor_history(&mut self, folder: &Path, file: &Path) {
        if let Some(list) = self.editor_history.get_mut(folder) {
            list.retain(|p| p != file);
        }
    }
}
