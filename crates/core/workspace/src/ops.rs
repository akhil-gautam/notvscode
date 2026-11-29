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
    /// VS Code nls 17980 (`fileToPasteAncestor`): a folder copied into a folder inside it.
    #[error("File to paste is an ancestor of the destination folder")]
    PasteIntoAncestor,
    /// VS Code nls 3227: `target` (the entry that would be replaced) holds `source_path`.
    #[error("Unable to move/copy '{}' into '{}' since a file would replace the folder it is contained in.", .source_path.display(), .target.display())]
    ReplacesAncestor {
        source_path: PathBuf,
        target: PathBuf,
    },
    /// The folder open in the explorer (or one that contains it) is never changed by an
    /// explorer operation; VS Code disables these actions on a root.
    #[error("The workspace folder '{}' cannot be deleted, moved or renamed.", .path.display())]
    WorkspaceRoot { path: PathBuf },
    /// A replace-move failed (`source`) and the replaced entry, set aside under a hidden
    /// name so the move could not lose it, could not be renamed back (`restore`).
    #[error("Unable to move '{}': {source}. The file or folder it was to replace could not be put back at '{}' ({restore}) and is kept as '{}'.", .source_path.display(), .target.display(), .aside.display())]
    ReplacedEntryKept {
        source_path: PathBuf,
        target: PathBuf,
        aside: PathBuf,
        #[source]
        source: io::Error,
        restore: io::Error,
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

/// `rename(2)` that fails with [`io::ErrorKind::AlreadyExists`] instead of replacing an
/// entry at `to`, atomically (`renamex_np(RENAME_EXCL)` on macOS, `renameat2(RENAME_NOREPLACE)`
/// on Linux), so an entry created after a check is never overwritten.
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let c = |p: &Path| {
            CString::new(p.as_os_str().as_bytes())
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
        };
        let (f, t) = (c(from)?, c(to)?);
        // SAFETY: both arguments are valid NUL-terminated strings that outlive the call.
        #[cfg(target_os = "macos")]
        let rc = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
        // SAFETY: as above; AT_FDCWD resolves relative paths like rename(2).
        #[cfg(target_os = "linux")]
        let rc = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                f.as_ptr(),
                libc::AT_FDCWD,
                t.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        // A file system without the flag: fall back to the check below.
        if !matches!(err.raw_os_error(), Some(libc::EINVAL | libc::ENOTSUP)) {
            return Err(err);
        }
    }
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    std::fs::rename(from, to)
}

/// Rename `path` to an unused hidden sibling name, to be deleted once a replacement is in
/// place or renamed back if it is not.
fn set_aside(path: &Path) -> Result<PathBuf, OpError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    for n in 0..100 {
        let aside = path.with_file_name(format!(".{name}.nv-replace-{}-{n}", std::process::id()));
        match rename_no_replace(path, &aside) {
            Ok(()) => return Ok(aside),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = e,
            Err(e) => return Err(io_err(path)(e)),
        }
    }
    Err(io_err(path)(last))
}

/// After moving `from` to `to` failed with `err`, rename the entry [`set_aside`] from `to`
/// back. If that fails as well the entry stays at `aside`, and the error says so.
fn restore_aside(from: &Path, to: &Path, aside: &Path, err: io::Error) -> OpError {
    match rename_no_replace(aside, to) {
        Ok(()) => io_err(from)(err),
        Err(restore) => {
            tracing::error!(aside = %aside.display(), %restore, "could not restore the replaced entry");
            OpError::ReplacedEntryKept {
                source_path: from.to_path_buf(),
                target: to.to_path_buf(),
                aside: aside.to_path_buf(),
                source: err,
                restore,
            }
        }
    }
}

/// VS Code `isEqualOrParent(path, ancestor)`, by file identity as well as by name so that a
/// different case on case-insensitive APFS (or a symlinked spelling) still counts.
fn is_equal_or_parent(path: &Path, ancestor: &Path) -> bool {
    path.starts_with(ancestor) || path.ancestors().any(|a| same_file(a, ancestor))
}

/// Refuse to change `path` when it is the workspace folder or one of its ancestors.
fn guard_root(path: &Path, workspace: &Path) -> Result<(), OpError> {
    if is_equal_or_parent(workspace, path) {
        return Err(OpError::WorkspaceRoot {
            path: path.to_path_buf(),
        });
    }
    Ok(())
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

/// `renameFile`: a new name in the same folder (a case-only change is allowed). `workspace`
/// is the folder open in the explorer, which is never renamed.
pub fn rename(from: &Path, new_name: &str, workspace: &Path) -> Result<PathBuf, OpError> {
    guard_root(from, workspace)?;
    let parent = from.parent().unwrap_or(Path::new("/"));
    std::fs::symlink_metadata(from).map_err(io_err(from))?;
    let to = check(parent, new_name, Some(from))?;
    if to == from {
        return Ok(to);
    }
    // The folders a name like `a/b/c.txt` needs, deepest first: removed again (when still
    // empty) if the rename fails.
    let mut made: Vec<PathBuf> = Vec::new();
    if let Some(dir) = to.parent() {
        made = dir
            .ancestors()
            .take_while(|a| std::fs::symlink_metadata(a).is_err())
            .map(Path::to_path_buf)
            .collect();
        if let Err(e) = std::fs::create_dir_all(dir) {
            remove_empty_dirs(&made);
            return Err(io_err(dir)(e));
        }
    }
    // A case-only rename is the same entry on case-insensitive APFS, which RENAME_EXCL
    // would refuse.
    let renamed = if same_file(from, &to) {
        std::fs::rename(from, &to).map_err(io_err(from))
    } else {
        rename_no_replace(from, &to).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => OpError::Name(NameProblem::Exists(
                new_name.trim_end_matches(['/', '\\']).to_string(),
            )),
            _ => io_err(from)(e),
        })
    };
    if let Err(e) = renamed {
        remove_empty_dirs(&made);
        return Err(e);
    }
    Ok(to)
}

/// Remove the folders in `dirs` (deepest first) that are empty; others stay.
fn remove_empty_dirs(dirs: &[PathBuf]) {
    for dir in dirs {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

/// Drop `from` onto folder `target` (explorer drag and drop). An entry of the same name in
/// `target` is a [`OpError::Conflict`] unless `overwrite`; a folder cannot move into
/// itself, and the workspace folder never moves. Moving into its current folder does nothing.
pub fn move_into(
    from: &Path,
    target: &Path,
    overwrite: bool,
    workspace: &Path,
) -> Result<PathBuf, OpError> {
    move_into_via(from, target, overwrite, workspace, &rename_no_replace)
}

/// [`move_into`] with the rename it tries first given, so a test can make it fail with
/// `EXDEV`.
#[doc(hidden)]
pub fn move_into_via(
    from: &Path,
    target: &Path,
    overwrite: bool,
    workspace: &Path,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<PathBuf, OpError> {
    guard_root(from, workspace)?;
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
    let conflict = || OpError::Conflict {
        name: name.to_string_lossy().into_owned(),
        target: target.to_path_buf(),
    };
    let mut aside = None;
    if std::fs::symlink_metadata(&to).is_ok() {
        if !overwrite {
            return Err(conflict());
        }
        // Replacing a folder that holds the source would delete the source with it.
        if is_equal_or_parent(from, &to) {
            return Err(OpError::ReplacesAncestor {
                source_path: from.to_path_buf(),
                target: to,
            });
        }
        guard_root(&to, workspace)?;
        // Set the replaced entry aside rather than deleting it, so a failed move loses nothing.
        aside = Some(set_aside(&to)?);
    }
    let moved = match rename(from, &to) {
        Err(e) if is_cross_device(&e) => move_across_devices(from, &to).map_err(|e| match e {
            OpError::Io { source, .. } => source,
            other => io::Error::other(other.to_string()),
        }),
        other => other,
    };
    if let Err(e) = moved {
        return Err(match &aside {
            Some(aside) => restore_aside(from, &to, aside, e),
            None if e.kind() == io::ErrorKind::AlreadyExists => conflict(),
            None => io_err(from)(e),
        });
    }
    if let Some(aside) = aside
        && let Err(err) = remove_entry(&aside)
    {
        tracing::warn!(aside = %aside.display(), %err, "moved, but the replaced entry was not deleted");
    }
    Ok(to)
}

/// The error of a rename between volumes (`EXDEV`).
pub fn is_cross_device(err: &io::Error) -> bool {
    err.raw_os_error() == Some(libc::EXDEV)
}

/// What VS Code does when a move crosses volumes: copy, then delete the source. A failed
/// copy leaves the source alone and removes what was copied. A folder holding something
/// that cannot be copied (a FIFO, socket or device) is not moved at all: deleting the
/// source would delete that too, so the copy is removed and the source stays.
pub fn move_across_devices(from: &Path, to: &Path) -> Result<(), OpError> {
    move_across_devices_with(from, to, &|| {})
}

/// What an entry looked like when [`snapshot`] saw it: if any of it differs later, someone
/// wrote to the source while it was being copied.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    kind: u8,
    len: u64,
    mtime: Option<std::time::SystemTime>,
    dev: u64,
    ino: u64,
}

/// Every entry at and under `path` with what identifies it (type, size, modification time,
/// device and inode), in name order.
fn snapshot(path: &Path, out: &mut Vec<(PathBuf, Seen)>) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    let kind = if meta.is_dir() {
        0
    } else if meta.is_symlink() {
        1
    } else {
        2
    };
    out.push((
        path.to_path_buf(),
        Seen {
            kind,
            len: meta.len(),
            mtime: meta.modified().ok(),
            dev: meta.dev(),
            ino: meta.ino(),
        },
    ));
    if meta.is_dir() {
        let mut names: Vec<_> = std::fs::read_dir(path)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<_>>()?;
        names.sort();
        for name in names {
            snapshot(&path.join(name), out)?;
        }
    }
    Ok(())
}

/// [`move_across_devices`] with `after_copy` run once the copy is made and before the
/// source is looked at again, so a test can write to the source in that gap.
#[doc(hidden)]
pub fn move_across_devices_with(
    from: &Path,
    to: &Path,
    after_copy: &dyn Fn(),
) -> Result<(), OpError> {
    let meta = std::fs::symlink_metadata(from).map_err(io_err(from))?;
    let mut before = Vec::new();
    snapshot(from, &mut before).map_err(io_err(from))?;
    let mut skipped = Vec::new();
    match copy_entry(from, to, &meta, &mut skipped) {
        Ok(()) => {}
        Err(CopyError::Exists) => {
            return Err(io_err(to)(io::Error::from(io::ErrorKind::AlreadyExists)));
        }
        Err(CopyError::Skip) => {
            return Err(io_err(from)(io::Error::from(io::ErrorKind::Unsupported)));
        }
        Err(CopyError::Io(path, err)) => {
            let _ = remove_entry(to);
            return Err(io_err(&path)(err));
        }
    }
    if let Some(first) = skipped.first() {
        let _ = remove_entry(to);
        return Err(io_err(first)(io::Error::from(io::ErrorKind::Unsupported)));
    }
    after_copy();
    // Deleting the source deletes whatever was written to it since the copy read it (a save
    // of an open editor, say). If anything differs, keep it and the copy, and say so.
    let mut after = Vec::new();
    if snapshot(from, &mut after).is_err() || after != before {
        return Err(io_err(from)(io::Error::other(
            "it changed while it was being moved, so both copies were kept",
        )));
    }
    remove_entry(from)
}

/// VS Code's `explorer.incrementalNaming: "simple"` (`incrementFileName`): the name a
/// pasted copy gets when `name` is taken: `a.txt` → `a copy.txt` → `a copy 2.txt` → ...
/// A folder's name has no extension.
pub fn increment_file_name(name: &str, is_dir: bool) -> String {
    // `extname`: from the last dot, unless the dot starts the name.
    let ext_at = if is_dir {
        None
    } else {
        name.rfind('.').filter(|i| *i > 0)
    };
    let (stem, ext) = match ext_at {
        Some(i) => name.split_at(i),
        None => (name, ""),
    };
    // `/^(.+ copy)( \d+)?$/`
    let counted = stem.rsplit_once(' ').and_then(|(base, n)| {
        let n = n
            .parse::<u64>()
            .ok()
            .filter(|_| n.bytes().all(|b| b.is_ascii_digit()))?;
        (base.len() > " copy".len() && base.ends_with(" copy")).then_some((base, n))
    });
    let grown = match counted {
        Some((base, n)) if n >= 1 << 30 => format!("{base} {n} copy"),
        Some((base, 0)) => base.to_string(),
        Some((base, n)) => format!("{base} {}", n + 1),
        None if stem.len() > " copy".len() && stem.ends_with(" copy") => format!("{stem} 2"),
        None => format!("{stem} copy"),
    };
    format!("{grown}{ext}")
}

/// Copy `source` into folder `target` (explorer paste of a copied entry), as far as
/// possible without touching anything that exists: when `target` already has an entry of that
/// name the copy is named by [`increment_file_name`]. A folder is copied with its contents, a
/// symlink as a symlink. A failed copy leaves nothing behind.
pub fn copy_into(source: &Path, target: &Path) -> Result<PathBuf, OpError> {
    let name = source
        .file_name()
        .ok_or_else(|| io_err(source)(io::Error::from(io::ErrorKind::InvalidInput)))?
        .to_string_lossy()
        .into_owned();
    let meta = std::fs::symlink_metadata(source).map_err(io_err(source))?;
    if meta.is_dir() && is_equal_or_parent(target, source) {
        return Err(OpError::PasteIntoAncestor);
    }
    let mut candidate = name;
    for _ in 0..10_000 {
        let to = target.join(&candidate);
        if std::fs::symlink_metadata(&to).is_ok() {
            candidate = increment_file_name(&candidate, meta.is_dir());
            continue;
        }
        match copy_entry(source, &to, &meta, &mut Vec::new()) {
            Ok(()) => return Ok(to),
            // Created by someone between the check and the copy: take the next name.
            Err(CopyError::Exists) => candidate = increment_file_name(&candidate, meta.is_dir()),
            Err(CopyError::Skip) => {
                return Err(io_err(source)(io::Error::from(io::ErrorKind::Unsupported)));
            }
            Err(CopyError::Io(path, err)) => {
                // Nothing was at `to` a moment ago: whatever is there now is half a copy.
                let _ = remove_entry(&to);
                return Err(io_err(&path)(err));
            }
        }
    }
    Err(io_err(source)(io::Error::from(
        io::ErrorKind::AlreadyExists,
    )))
}

enum CopyError {
    /// Something already has the copy's name (the top-level entry only).
    Exists,
    /// Not a file, folder or link (a FIFO, socket or device): opening it could block.
    Skip,
    Io(PathBuf, io::Error),
}

/// Copy `from` to `to`, creating `to` exclusively: [`CopyError::Exists`] if it is taken.
/// Entries inside a folder that cannot be copied are left out and added to `skipped`.
fn copy_entry(
    from: &Path,
    to: &Path,
    meta: &std::fs::Metadata,
    skipped: &mut Vec<PathBuf>,
) -> Result<(), CopyError> {
    let fail = |path: &Path| {
        let path = path.to_path_buf();
        move |e: io::Error| CopyError::Io(path, e)
    };
    let created = |e: io::Error| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            CopyError::Exists
        } else {
            CopyError::Io(to.to_path_buf(), e)
        }
    };
    if meta.is_symlink() {
        let link = std::fs::read_link(from).map_err(fail(from))?;
        std::os::unix::fs::symlink(link, to).map_err(created)
    } else if meta.is_dir() {
        std::fs::create_dir(to).map_err(created)?;
        for entry in std::fs::read_dir(from).map_err(fail(from))? {
            let entry = entry.map_err(fail(from))?;
            let path = entry.path();
            let inner = std::fs::symlink_metadata(&path).map_err(fail(&path))?;
            copy_nested(&path, &to.join(entry.file_name()), &inner, skipped)?;
        }
        std::fs::set_permissions(to, meta.permissions()).map_err(fail(to))
    } else if !meta.is_file() {
        Err(CopyError::Skip)
    } else {
        let mut src = std::fs::File::open(from).map_err(fail(from))?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)
            .map_err(created)?;
        io::copy(&mut src, &mut dst).map_err(fail(to))?;
        dst.set_permissions(meta.permissions()).map_err(fail(to))
    }
}

/// An entry inside a copied folder: a name clash there is an error, not a reason to rename.
fn copy_nested(
    from: &Path,
    to: &Path,
    meta: &std::fs::Metadata,
    skipped: &mut Vec<PathBuf>,
) -> Result<(), CopyError> {
    match copy_entry(from, to, meta, skipped) {
        Err(CopyError::Exists) => Err(CopyError::Io(
            to.to_path_buf(),
            io::Error::from(io::ErrorKind::AlreadyExists),
        )),
        // Left out of the copy.
        Err(CopyError::Skip) => {
            skipped.push(from.to_path_buf());
            Ok(())
        }
        other => other,
    }
}

/// `deleteFile`: remove a file or a folder with its contents (never the workspace folder).
pub fn delete_permanently(path: &Path, workspace: &Path) -> Result<(), OpError> {
    guard_root(path, workspace)?;
    remove_entry(path)
}

fn remove_entry(path: &Path) -> Result<(), OpError> {
    let meta = std::fs::symlink_metadata(path).map_err(io_err(path))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .map_err(io_err(path))
}

/// `moveFileToTrash`. On macOS through `NSFileManager.trashItemAtURL` (no Finder
/// automation prompt, no sound). Never the workspace folder. Under the test fuse
/// (`NV_TEST_NO_REAL_TRASH=1`, see [`crate::trash_fuse`]) the real Trash is never called.
pub fn move_to_trash(path: &Path, workspace: &Path) -> Result<(), OpError> {
    guard_root(path, workspace)?;
    if crate::trash_fuse::trash_fuse_armed() {
        return crate::trash_fuse::divert(path);
    }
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

#[cfg(test)]
mod tests {
    use super::{OpError, rename_no_replace, restore_aside};
    use std::io;

    /// A replace-move failed and something appeared at the target before the replaced
    /// entry could be renamed back: the error tells the user where the entry is kept.
    #[test]
    fn a_failed_restore_names_where_the_replaced_entry_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("src/f.txt"), d.path().join("dst/f.txt"));
        let aside = d.path().join("dst/.f.txt.nv-replace-1-0");
        std::fs::create_dir_all(d.path().join("dst")).unwrap();
        std::fs::write(&aside, "old").unwrap();
        std::fs::write(&to, "appeared").unwrap();
        let err = restore_aside(&from, &to, &aside, io::Error::other("move failed"));
        assert!(
            matches!(&err, OpError::ReplacedEntryKept { aside: a, .. } if *a == aside),
            "{err:?}"
        );
        let message = err.to_string();
        assert!(message.contains(&aside.display().to_string()), "{message}");
        assert!(message.contains("move failed"), "{message}");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "appeared");
        // When the rename back works, the error is the move's own.
        std::fs::remove_file(&to).unwrap();
        let err = restore_aside(&from, &to, &aside, io::Error::other("move failed"));
        assert!(matches!(err, OpError::Io { .. }), "{err:?}");
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "old");
    }

    #[test]
    fn rename_no_replace_refuses_an_entry_that_appeared_at_the_target() {
        let d = tempfile::tempdir().unwrap();
        let (a, b, e) = (d.path().join("a"), d.path().join("b"), d.path().join("e"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        std::fs::create_dir(&e).unwrap();
        // Plain rename(2) would silently replace both a file and an empty folder.
        for to in [&b, &e] {
            let err = rename_no_replace(&a, to).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::AlreadyExists, "{to:?}");
        }
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
        assert!(e.is_dir());
        rename_no_replace(&a, &d.path().join("c")).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("c")).unwrap(), "a");
    }
}
