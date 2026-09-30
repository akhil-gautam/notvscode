//! Explorer file operations (`vs/workbench/contrib/files/browser/fileActions`): name
//! validation with VS Code's messages, new file/folder (a name with `/` creates the
//! folders on the way), rename, move by drag and drop, delete to the Trash or permanently.
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    /// Shown, but the operation may proceed.
    Warning,
}

/// Why a name typed into the explorer's inline box is not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    StartsWithSlash,
    Exists(String),
    Invalid(String),
    Whitespace,
}

impl NameProblem {
    /// VS Code's message (Markdown `**` kept, as VS Code renders it in the input's hover).
    pub fn message(&self) -> String {
        match self {
            NameProblem::Empty => "A file or folder name must be provided.".into(),
            NameProblem::StartsWithSlash => {
                "A file or folder name cannot start with a slash.".into()
            }
            NameProblem::Exists(n) => format!(
                "A file or folder **{n}** already exists at this location. Please choose a different name."
            ),
            NameProblem::Invalid(n) => format!(
                "The name **{}** is not valid as a file or folder name. Please choose a different name.",
                n.replace('*', "\\*")
            ),
            NameProblem::Whitespace => {
                "Leading or trailing whitespace detected in file or folder name.".into()
            }
        }
    }

    pub fn severity(&self) -> Severity {
        match self {
            NameProblem::Whitespace => Severity::Warning,
            _ => Severity::Error,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("{}", .0.message())]
    Name(NameProblem),
    #[error(
        "A file or folder with the name '{name}' already exists in the destination folder. Do you want to replace it?"
    )]
    Conflict { name: String, target: PathBuf },
    #[error("Unable to move/copy when source '{}' is parent of target '{}'.", .source_path.display(), .target.display())]
    IntoItself {
        source_path: PathBuf,
        target: PathBuf,
    },
    #[error("{}: {source}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{}: {message}", .path.display())]
    Trash { path: PathBuf, message: String },
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> OpError + '_ {
    move |source| OpError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// VS Code `isValidBasename` on macOS/Linux.
fn valid_basename(name: &str) -> bool {
    !(name.trim().is_empty()
        || name.contains(['/', '\\', '\0'])
        || name == "."
        || name == ".."
        || name.len() > 255)
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// VS Code `validateFileName` for a name typed in folder `parent`; `renaming` is the entry
/// being renamed (its own name, in any case, is not a conflict). `None` = acceptable.
pub fn validate_name(parent: &Path, name: &str, renaming: Option<&Path>) -> Option<NameProblem> {
    let name = name.trim_end_matches(['/', '\\']);
    if name.trim().is_empty() {
        return Some(NameProblem::Empty);
    }
    if name.starts_with(['/', '\\']) {
        return Some(NameProblem::StartsWithSlash);
    }
    let parts: Vec<&str> = name.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let target = parent.join(name);
    let unchanged = renaming.is_some_and(|r| r.file_name().is_some_and(|n| n == name));
    if !unchanged
        && std::fs::symlink_metadata(&target).is_ok()
        && !renaming.is_some_and(|r| same_file(r, &target))
    {
        return Some(NameProblem::Exists(name.to_string()));
    }
    if parts.iter().any(|p| !valid_basename(p)) {
        return Some(NameProblem::Invalid(name.to_string()));
    }
    if parts.iter().any(|p| p.trim() != *p) {
        return Some(NameProblem::Whitespace);
    }
    None
}

fn check(parent: &Path, name: &str, renaming: Option<&Path>) -> Result<PathBuf, OpError> {
    match validate_name(parent, name, renaming) {
        Some(p) if p.severity() == Severity::Error => Err(OpError::Name(p)),
        _ => Ok(parent.join(name.trim_end_matches(['/', '\\']))),
    }
}

/// `explorer.newFile`: create an empty file (and any folders in the name).
pub fn create_file(parent: &Path, name: &str) -> Result<PathBuf, OpError> {
    let path = check(parent, name, None)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io_err(&path))?;
    Ok(path)
}

/// `explorer.newFolder`.
pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf, OpError> {
    let path = check(parent, name, None)?;
    std::fs::create_dir_all(&path).map_err(io_err(&path))?;
    Ok(path)
}

/// `renameFile`: a new name in the same folder (a case-only change is allowed).
pub fn rename(from: &Path, new_name: &str) -> Result<PathBuf, OpError> {
    let parent = from.parent().unwrap_or(Path::new("/"));
    std::fs::symlink_metadata(from).map_err(io_err(from))?;
    let to = check(parent, new_name, Some(from))?;
    if to == from {
        return Ok(to);
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    std::fs::rename(from, &to).map_err(io_err(from))?;
    Ok(to)
}

/// Drop `from` onto folder `target` (explorer drag and drop). An entry of the same name in
/// `target` is a [`OpError::Conflict`] unless `overwrite`; a folder cannot move into
/// itself. Moving into its current folder does nothing.
pub fn move_into(from: &Path, target: &Path, overwrite: bool) -> Result<PathBuf, OpError> {
    let name = from
        .file_name()
        .ok_or_else(|| io_err(from)(io::Error::from(io::ErrorKind::InvalidInput)))?;
    if target.starts_with(from) {
        return Err(OpError::IntoItself {
            source_path: from.to_path_buf(),
            target: target.to_path_buf(),
        });
    }
    let to = target.join(name);
    if from.parent() == Some(target) {
        return Ok(to);
    }
    if std::fs::symlink_metadata(&to).is_ok() {
        if !overwrite {
            return Err(OpError::Conflict {
                name: name.to_string_lossy().into_owned(),
                target: target.to_path_buf(),
            });
        }
        delete_permanently(&to)?;
    }
    std::fs::rename(from, &to).map_err(io_err(from))?;
    Ok(to)
}

/// `deleteFile`: remove a file or a folder with its contents.
pub fn delete_permanently(path: &Path) -> Result<(), OpError> {
    let meta = std::fs::symlink_metadata(path).map_err(io_err(path))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .map_err(io_err(path))
}

/// `moveFileToTrash`. On macOS through `NSFileManager.trashItemAtURL` (no Finder
/// automation prompt, no sound).
pub fn move_to_trash(path: &Path) -> Result<(), OpError> {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path).map_err(|e| OpError::Trash {
        path: path.to_path_buf(),
        message: e.to_string(),
    })
}
