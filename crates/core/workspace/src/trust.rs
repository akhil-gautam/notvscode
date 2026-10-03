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
use std::path::{Component, Path, PathBuf};

/// Lexically normalise: must be absolute; drops `.`, resolves `..` against the components
/// before it (never above the root), strips a trailing separator. `None` for a relative path.
pub fn normalize(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // `pop` refuses to remove the root, so `/..` stays `/`.
                out.pop();
            }
            Component::Normal(name) => out.push(name),
        }
    }
    Some(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    /// Normalised, unique, only `trusted: true`.
    trusted: Vec<PathBuf>,
    /// `acceptsOutOfWorkspaceFiles`: the user chose to open untrusted files in this trusted
    /// workspace.
    pub accepts_out_of_workspace_files: bool,
    /// `isEmptyWorkspaceTrusted`: the stored decision for a window without a folder.
    pub is_empty_workspace_trusted: Option<bool>,
}

impl TrustStore {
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

    /// An empty window: the stored decision, else the trust of the files it was started
    /// with, else the `security.workspace.trust.emptyWindow` setting.
    pub fn empty_window_trusted(&self, startup_files_trusted: Option<bool>, setting: bool) -> bool {
        self.is_empty_workspace_trusted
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

    /// `setWorkspaceTrust`: the empty window stores its decision; folders get (or lose)
    /// entries. Becoming untrusted resets `accepts_out_of_workspace_files` (the bundle's
    /// `isTrusted` setter); a folder still trusted through a parent entry leaves it alone.
    pub fn set_workspace_trust(&mut self, folders: &[PathBuf], trusted: bool) {
        if folders.is_empty() {
            self.is_empty_workspace_trusted = Some(trusted);
        } else {
            self.set_paths_trust(folders, trusted);
        }
        let now_trusted = self
            .is_workspace_trusted(folders)
            .unwrap_or_else(|| self.is_empty_workspace_trusted.unwrap_or(false));
        if !now_trusted {
            self.accepts_out_of_workspace_files = false;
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
        map.insert(
            "acceptsOutOfWorkspaceFiles".into(),
            Value::Bool(self.accepts_out_of_workspace_files),
        );
        if let Some(trusted) = self.is_empty_workspace_trusted {
            map.insert("isEmptyWorkspaceTrusted".into(), Value::Bool(trusted));
        }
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
    /// only as `{"uri": <absolute path string>, "trusted": true}`.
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
        store.accepts_out_of_workspace_files = object
            .get("acceptsOutOfWorkspaceFiles")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        store.is_empty_workspace_trusted = object
            .get("isEmptyWorkspaceTrusted")
            .and_then(Value::as_bool);
        store
    }
}
