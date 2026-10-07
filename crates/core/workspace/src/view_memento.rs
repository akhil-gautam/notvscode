//! What the editors remember about a file once its tab is closed (VS Code's editor view-state
//! memento): the cursor, the scroll position and the folds, per file and group, so that the
//! file comes back where it was. Bounded: the least recently saved file goes first.
use crate::{GroupId, session::ViewState};
use std::path::{Path, PathBuf};

/// The text editor's memento limit (`getEditorMemento(.., 100)`).
pub const MAX_REMEMBERED_FILES: usize = 100;

#[derive(Debug, Default)]
pub struct ViewMemento {
    /// Least recently saved first.
    files: Vec<(PathBuf, Vec<(GroupId, ViewState)>)>,
}

impl ViewMemento {
    /// `state` is what `path` showed in `group` when it closed.
    pub fn save(&mut self, path: PathBuf, group: GroupId, state: ViewState) {
        let mut states = match self.files.iter().position(|(p, _)| *p == path) {
            Some(at) => self.files.remove(at).1,
            None => Vec::new(),
        };
        states.retain(|(g, _)| *g != group);
        states.push((group, state));
        self.files.push((path, states));
        if self.files.len() > MAX_REMEMBERED_FILES {
            self.files.remove(0);
        }
    }

    pub fn get(&self, path: &Path, group: GroupId) -> Option<&ViewState> {
        self.files
            .iter()
            .find(|(p, _)| p == path)
            .and_then(|(_, states)| states.iter().find(|(g, _)| *g == group))
            .map(|(_, s)| s)
    }

    /// A file or folder was deleted.
    pub fn forget_path(&mut self, path: &Path) {
        self.files.retain(|(p, _)| !p.starts_with(path));
    }

    /// A file or folder was renamed: what was remembered follows it (`moveEditorState`).
    pub fn rename(&mut self, from: &Path, to: &Path) {
        for (p, _) in &mut self.files {
            if let Ok(rest) = p.strip_prefix(from) {
                *p = to.join(rest);
            }
        }
    }

    /// A group closed: its entries go.
    pub fn forget_group(&mut self, group: GroupId) {
        for (_, states) in &mut self.files {
            states.retain(|(g, _)| *g != group);
        }
        self.files.retain(|(_, s)| !s.is_empty());
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}
