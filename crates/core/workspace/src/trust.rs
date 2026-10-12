//! Workspace Trust, headless: a port of the bundle's `WorkspaceTrustManagementService`
//! (class `cUe`) without any UI.
//!
//! The store is a list of trusted folders. A path is trusted when a stored entry equals it or
//! is a parent of it; among several the longest decides. A workspace is trusted only if every
//! folder is.
//!
//! **Deviation from VS Code:** entries are absolute, lexically normalised paths (no `file://`,
//! no remote authorities; notvscode has no remotes). Comparison is on whole path components
//! and case-sensitive: `/w/ab` is not inside `/w/a`, and `/W/a` is not `/w/a`. The shell
//! canonicalises paths with `std::fs::canonicalize` before asking, so a case or symlink alias
//! of a trusted folder resolves to the real path or, if the resolution fails, is treated as
//! untrusted. VS Code compares case-insensitively on macOS; ours re-prompts instead of
//! trusting, which is the safe direction.
//!
//! Persistence never fails the load: any JSON value reads as a (possibly empty) store, entries
//! that are not `trusted: true` with an absolute path are dropped, and "cannot decide" is
//! "not trusted".
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Lexically normalise: must be absolute; drops `.`, resolves `..` against the components
/// before it (never above the root), strips a trailing separator. `None` for a relative path.
pub fn normalize(path: &Path) -> Option<PathBuf> {
    path.is_absolute().then(|| nv_fs::clean_path(path))
}

/// The workspace a trust memento belongs to. The bundle keeps `acceptsOutOfWorkspaceFiles`
/// and `isEmptyWorkspaceTrusted` in the `workspaceTrust` memento of WORKSPACE scope (WB
/// 4449519, `getMemento(1, 1)`): each folder has its own, and so does each empty window.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkspaceId {
    /// A folder window, by the folder's canonical path.
    Folder(PathBuf),
    /// A window without a folder, by its backup id.
    EmptyWindow(String),
}

/// One workspace's `workspaceTrust` memento.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Memento {
    /// `acceptsOutOfWorkspaceFiles`: the user chose to open untrusted files in this trusted
    /// workspace.
    accepts_out_of_workspace_files: bool,
    /// `isEmptyWorkspaceTrusted`: the stored decision of an empty window.
    is_empty_workspace_trusted: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    /// Normalised, unique, only `trusted: true`.
    trusted: Vec<PathBuf>,
    /// The workspaces' mementos; one left at its defaults is not kept.
    mementos: BTreeMap<WorkspaceId, Memento>,
}

impl TrustStore {
    /// The key `ws` is stored under: a folder by its normalised path. `None` (nothing is
    /// stored) for a relative folder or an empty window without an id.
    fn slot(ws: &WorkspaceId) -> Option<WorkspaceId> {
        match ws {
            WorkspaceId::Folder(folder) => normalize(folder).map(WorkspaceId::Folder),
            WorkspaceId::EmptyWindow(id) => {
                (!id.is_empty()).then(|| WorkspaceId::EmptyWindow(id.clone()))
            }
        }
    }

    fn memento(&self, ws: &WorkspaceId) -> Memento {
        Self::slot(ws)
            .and_then(|k| self.mementos.get(&k).copied())
            .unwrap_or_default()
    }

    fn update_memento(&mut self, ws: &WorkspaceId, f: impl FnOnce(&mut Memento)) {
        let Some(key) = Self::slot(ws) else { return };
        let mut memento = self.mementos.get(&key).copied().unwrap_or_default();
        f(&mut memento);
        if memento == Memento::default() {
            self.mementos.remove(&key);
        } else {
            self.mementos.insert(key, memento);
        }
    }

    /// `acceptsOutOfWorkspaceFiles` of workspace `ws`.
    pub fn accepts_out_of_workspace_files(&self, ws: &WorkspaceId) -> bool {
        self.memento(ws).accepts_out_of_workspace_files
    }

    pub fn set_accepts_out_of_workspace_files(&mut self, ws: &WorkspaceId, accepts: bool) {
        self.update_memento(ws, |m| m.accepts_out_of_workspace_files = accepts);
    }

    /// `isEmptyWorkspaceTrusted` of the empty window `id`.
    pub fn stored_empty_window_trust(&self, id: &str) -> Option<bool> {
        self.memento(&WorkspaceId::EmptyWindow(id.to_string()))
            .is_empty_workspace_trusted
    }

    /// Keeps the mementos of the workspaces `keep` accepts (the startup prunes those of
    /// folders and empty windows that are gone).
    pub fn retain_workspaces(&mut self, mut keep: impl FnMut(&WorkspaceId) -> bool) {
        self.mementos.retain(|ws, _| keep(ws));
    }

    /// The entry that decides for `path`: the longest stored entry equal to or a parent of it.
    pub fn matching_entry(&self, path: &Path) -> Option<&Path> {
        let path = normalize(path)?;
        self.trusted
            .iter()
            .filter(|entry| path.starts_with(entry))
            .max_by_key(|entry| entry.components().count())
            .map(PathBuf::as_path)
    }

    pub fn is_path_trusted(&self, path: &Path) -> bool {
        self.matching_entry(path).is_some()
    }

    /// `Some(all folders trusted)`, or `None` for a workspace without folders (the caller
    /// applies [`TrustStore::empty_window_trusted`]).
    pub fn is_workspace_trusted(&self, folders: &[PathBuf]) -> Option<bool> {
        if folders.is_empty() {
            return None;
        }
        Some(folders.iter().all(|folder| self.is_path_trusted(folder)))
    }

    /// The empty window `id` (`None`: one not given an id yet): its stored decision, else the
    /// trust of the files it was started with, else the `security.workspace.trust.emptyWindow`
    /// setting (`calculateWorkspaceTrust`, WB 4439115).
    pub fn empty_window_trusted(
        &self,
        id: Option<&str>,
        startup_files_trusted: Option<bool>,
        setting: bool,
    ) -> bool {
        id.and_then(|id| self.stored_empty_window_trust(id))
            .or(startup_files_trusted)
            .unwrap_or(setting)
    }

    /// `setUrisTrust`: adds an entry for each path, or removes the entry equal to it.
    /// Relative paths are ignored.
    pub fn set_paths_trust(&mut self, paths: &[PathBuf], trusted: bool) {
        for path in paths.iter().filter_map(|p| normalize(p)) {
            if trusted {
                if !self.trusted.contains(&path) {
                    self.trusted.push(path);
                }
            } else {
                self.trusted.retain(|entry| *entry != path);
            }
        }
    }

    pub fn trusted_paths(&self) -> Vec<PathBuf> {
        self.trusted.clone()
    }

    /// `setTrustedUris`: replaces the list after normalising (trailing separators go) and
    /// de-duplicating. Relative paths are dropped.
    pub fn set_trusted_paths(&mut self, paths: Vec<PathBuf>) {
        self.trusted.clear();
        for path in paths.iter().filter_map(|p| normalize(p)) {
            if !self.trusted.contains(&path) {
                self.trusted.push(path);
            }
        }
    }

    /// The folder's parent directory differs from the folder (false only at a root).
    pub fn can_set_parent_folder_trust(folder: &Path) -> bool {
        normalize(folder).is_some_and(|f| f.parent().is_some())
    }

    /// `setParentFolderTrust(true)`: trusts `dirname(folder)`.
    pub fn set_parent_folder_trust(&mut self, folder: &Path) {
        if let Some(parent) = normalize(folder).and_then(|f| f.parent().map(Path::to_path_buf)) {
            self.set_paths_trust(&[parent], true);
        }
    }

    /// `canSetWorkspaceTrust`. `forced` is `--disable-workspace-trust` or an environment
    /// override: trust is then not the user's to change. An empty window and an untrusted
    /// workspace are always settable. For a trusted workspace every folder must have an entry
    /// of its own, and none may also be trusted through its parent (the bundle refuses then
    /// too: removing the own entry would change nothing).
    pub fn can_set_workspace_trust(&self, folders: &[PathBuf], forced: Option<bool>) -> bool {
        if forced.is_some() {
            return false;
        }
        if folders.is_empty() {
            return true;
        }
        if self.is_workspace_trusted(folders) != Some(true) {
            return true;
        }
        folders.iter().all(|folder| {
            let Some(own) = normalize(folder) else {
                return false;
            };
            if self.matching_entry(&own) != Some(own.as_path()) {
                return false;
            }
            match own.parent() {
                Some(parent) => !self.is_path_trusted(parent),
                None => true,
            }
        })
    }

    /// `setWorkspaceTrust`: an empty window stores its decision; a folder gets (or loses) its
    /// entry. Becoming untrusted resets that workspace's `acceptsOutOfWorkspaceFiles` (the
    /// bundle's `isTrusted` setter); a folder still trusted through a parent entry leaves it
    /// alone.
    pub fn set_workspace_trust(&mut self, ws: &WorkspaceId, trusted: bool) {
        let now_trusted = match ws {
            WorkspaceId::EmptyWindow(_) => {
                self.update_memento(ws, |m| m.is_empty_workspace_trusted = Some(trusted));
                trusted
            }
            WorkspaceId::Folder(folder) => {
                self.set_paths_trust(std::slice::from_ref(folder), trusted);
                self.is_path_trusted(folder)
            }
        };
        if !now_trusted {
            self.set_accepts_out_of_workspace_files(ws, false);
        }
    }
}

impl Serialize for TrustStore {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let entries: Vec<Value> = self
            .trusted
            .iter()
            .map(|p| json!({"uri": p.to_string_lossy(), "trusted": true}))
            .collect();
        let mut map = Map::new();
        map.insert("uriTrustInfo".into(), Value::Array(entries));
        let workspaces: Vec<Value> = self
            .mementos
            .iter()
            .map(|(ws, m)| {
                let mut entry = Map::new();
                match ws {
                    WorkspaceId::Folder(f) => {
                        entry.insert("folder".into(), json!(f.to_string_lossy()))
                    }
                    WorkspaceId::EmptyWindow(id) => entry.insert("emptyWindow".into(), json!(id)),
                };
                if m.accepts_out_of_workspace_files {
                    entry.insert("acceptsOutOfWorkspaceFiles".into(), Value::Bool(true));
                }
                if let Some(trusted) = m.is_empty_workspace_trusted {
                    entry.insert("isEmptyWorkspaceTrusted".into(), Value::Bool(trusted));
                }
                Value::Object(entry)
            })
            .collect();
        map.insert("workspaces".into(), Value::Array(workspaces));
        Value::Object(map).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TrustStore {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(Self::from_value(&value))
    }
}

impl TrustStore {
    /// Reads leniently: anything that is not an object is an empty store; an entry counts
    /// only as `{"uri": <absolute path string>, "trusted": true}`, and a workspace's memento
    /// only with an absolute `folder` or a non-empty `emptyWindow` id. The top-level
    /// `acceptsOutOfWorkspaceFiles` and `isEmptyWorkspaceTrusted` of earlier versions were one
    /// value for every workspace: they read as unset (the user is asked again).
    fn from_value(value: &Value) -> Self {
        let mut store = TrustStore::default();
        let Some(object) = value.as_object() else {
            return store;
        };
        if let Some(entries) = object.get("uriTrustInfo").and_then(Value::as_array) {
            let paths = entries
                .iter()
                .filter(|e| e.get("trusted").and_then(Value::as_bool) == Some(true))
                .filter_map(|e| e.get("uri").and_then(Value::as_str))
                .map(PathBuf::from)
                .collect();
            store.set_trusted_paths(paths);
        }
        for entry in object
            .get("workspaces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let folder = entry
                .get("folder")
                .and_then(Value::as_str)
                .and_then(|f| normalize(Path::new(f)));
            let empty = entry
                .get("emptyWindow")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty());
            let ws = match (folder, empty) {
                (Some(f), None) => WorkspaceId::Folder(f),
                (None, Some(id)) => WorkspaceId::EmptyWindow(id.to_string()),
                _ => continue,
            };
            let accepts = entry
                .get("acceptsOutOfWorkspaceFiles")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let empty_trusted = entry
                .get("isEmptyWorkspaceTrusted")
                .and_then(Value::as_bool);
            store.update_memento(&ws, |m| {
                m.accepts_out_of_workspace_files = accepts;
                m.is_empty_workspace_trusted = empty_trusted;
            });
        }
        store
    }
}
