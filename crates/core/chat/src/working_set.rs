//! The working set above the chat input: every file the agent changed that the user has not
//! kept or undone, with its `+added -removed` counts.
use nv_review::ReviewSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: PathBuf,
    /// The file name, as the working set lists it.
    pub name: String,
    /// The folder, relative to the workspace when inside it.
    pub folder: String,
    pub added: usize,
    pub removed: usize,
    pub created: bool,
    pub deleted: bool,
}

/// The pending files of `review`, in the order the agent first changed them.
pub fn changed_files(review: &ReviewSet, workspace: &Path) -> Vec<ChangedFile> {
    review
        .pending()
        .map(|f| {
            let (added, removed) = f.stats();
            let name = f
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parent = f.path.parent().unwrap_or(Path::new(""));
            let folder = parent
                .strip_prefix(workspace)
                .unwrap_or(parent)
                .to_string_lossy()
                .into_owned();
            ChangedFile {
                path: f.path.clone(),
                name,
                folder,
                added,
                removed,
                created: f.created(),
                deleted: f.deleted(),
            }
        })
        .collect()
}

/// The working set's title: `chatEditingSession.oneFile` / `.manyFiles`.
pub fn title(count: usize) -> String {
    if count == 1 {
        "1 file changed".to_string()
    } else {
        format!("{count} files changed")
    }
}

/// Totals over `files` for the header's `+N -M`.
pub fn totals(files: &[ChangedFile]) -> (usize, usize) {
    files
        .iter()
        .fold((0, 0), |(a, r), f| (a + f.added, r + f.removed))
}
