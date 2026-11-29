//! The test fuse for the system Trash (P7-TRASH-FUSE). With `NV_TEST_NO_REAL_TRASH=1` (forced
//! for every `cargo` run by both `.cargo/config.toml` files), [`crate::move_to_trash`] never
//! reaches the real Trash: macOS `NSFileManager.trashItemAtURL` puts an item in the real
//! user's `~/.Trash` whatever `HOME` says, so the gate's isolated HOME does not protect it.
//!
//! Armed, a path under the temp directory (by real path) is renamed into a per-process fake
//! Trash under the temp directory, and any other path is refused with an error. Nothing lifts
//! the fuse: no test may use the real Trash, and the static guard
//! (`workspace/tests/trash_guard.rs`) fails on any source that names the variable or the
//! `trash` crate outside the files allowed to.
use crate::OpError;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// The variable that arms the fuse (only the exact value `1` does).
pub const NO_REAL_TRASH_VAR: &str = "NV_TEST_NO_REAL_TRASH";

/// Where each diverted item went, by its real path before the move.
static DIVERTED: Mutex<Option<HashMap<PathBuf, PathBuf>>> = Mutex::new(None);
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// The fuse is armed: [`NO_REAL_TRASH_VAR`] is exactly `1`.
pub fn trash_fuse_armed() -> bool {
    arms(std::env::var_os(NO_REAL_TRASH_VAR).as_deref())
}

fn arms(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// This process's fake Trash: `<temp>/nv-test-trash/<pid>`.
pub fn fake_trash_dir() -> PathBuf {
    std::env::temp_dir()
        .join("nv-test-trash")
        .join(std::process::id().to_string())
}

/// Where the fuse put `original` (the path given to `move_to_trash`, in any spelling of its
/// folder), if it did.
pub fn fake_trash_location(original: &Path) -> Option<PathBuf> {
    let key = real_path(original);
    DIVERTED.lock().ok()?.as_ref()?.get(&key).cloned()
}

/// `path` by real path: its folder resolved (macOS: `/var` is `/private/var`), its own name
/// kept, so a symlink is the link itself (the item the Trash would take).
fn real_path(path: &Path) -> PathBuf {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => real(parent).join(name),
        _ => real(path),
    }
}

/// `path` is inside the temp directory, by real path, compared component by component.
fn under_temp_dir(path: &Path) -> bool {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return false;
    }
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
    let real = real_path(path);
    real != temp && real.starts_with(&temp)
}

/// The armed fuse's `move_to_trash`: a path under the temp directory goes into
/// [`fake_trash_dir`]; any other path is refused, and nothing is moved.
pub(crate) fn divert(path: &Path) -> Result<(), OpError> {
    let refuse = |message: String| OpError::Trash {
        path: path.to_path_buf(),
        message,
    };
    if !under_temp_dir(path) {
        return Err(refuse(format!(
            "{NO_REAL_TRASH_VAR}=1: the test Trash takes only paths under the temp directory"
        )));
    }
    let original = real_path(path);
    std::fs::symlink_metadata(&original).map_err(|e| refuse(e.to_string()))?;
    let slot = fake_trash_dir().join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&slot).map_err(|e| refuse(e.to_string()))?;
    let name = original.file_name().unwrap_or(original.as_os_str());
    let to = slot.join(name);
    std::fs::rename(&original, &to).map_err(|e| refuse(e.to_string()))?;
    if let Ok(mut map) = DIVERTED.lock() {
        map.get_or_insert_with(HashMap::new).insert(original, to);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_value_1_arms_the_fuse() {
        use std::ffi::OsStr;
        assert!(arms(Some(OsStr::new("1"))));
        for value in ["0", "", "true", " 1", "1 ", "01"] {
            assert!(!arms(Some(OsStr::new(value))), "{value:?} armed the fuse");
        }
        assert!(!arms(None));
    }

    #[test]
    fn only_paths_inside_the_temp_dir_are_under_it() {
        let d = tempfile::tempdir().unwrap();
        assert!(under_temp_dir(&d.path().join("a.txt")));
        assert!(
            !under_temp_dir(&std::env::temp_dir()),
            "the temp dir itself"
        );
        assert!(!under_temp_dir(Path::new("/Users/x/a.txt")));
        assert!(!under_temp_dir(Path::new("relative.txt")));
        assert!(!under_temp_dir(&d.path().join("../../../../Users/x")));
        let temp = std::env::temp_dir();
        let sibling = format!("{}-evil/a", temp.to_string_lossy().trim_end_matches('/'));
        assert!(!under_temp_dir(Path::new(&sibling)), "{sibling}");
    }
}
