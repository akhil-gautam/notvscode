//! Explorer file operations with VS Code's name validation and messages.
use nv_workspace::{
    NameProblem, OpError, Severity, create_file, create_folder, delete_permanently, move_into,
    rename, validate_name,
};
use std::path::Path;

fn tmp() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().canonicalize().unwrap();
    (d, p)
}

#[test]
fn name_validation_uses_vs_code_messages() {
    let (_d, dir) = tmp();
    std::fs::write(dir.join("taken.txt"), "").unwrap();
    let check = |name: &str| validate_name(&dir, name, None);
    assert_eq!(
        check("").unwrap().message(),
        "A file or folder name must be provided."
    );
    assert_eq!(check("   ").unwrap(), NameProblem::Empty);
    assert_eq!(
        check("/abs").unwrap().message(),
        "A file or folder name cannot start with a slash."
    );
    assert_eq!(
        check("taken.txt").unwrap().message(),
        "A file or folder **taken.txt** already exists at this location. Please choose a different name."
    );
    assert_eq!(
        check("a/../b").unwrap().message(),
        "The name **a/../b** is not valid as a file or folder name. Please choose a different name."
    );
    assert_eq!(
        check("x*.txt").map(|p| p.message()),
        None,
        "`*` is a valid name on macOS"
    );
    let ws = check(" pad.txt").unwrap();
    assert_eq!(
        ws.message(),
        "Leading or trailing whitespace detected in file or folder name."
    );
    assert_eq!(ws.severity(), Severity::Warning);
    assert_eq!(check("taken.txt").unwrap().severity(), Severity::Error);
    assert_eq!(check("fresh.txt"), None);
    assert_eq!(check("nested/dir/fresh.txt"), None);
    assert_eq!(
        check(&"x".repeat(256)),
        Some(NameProblem::Invalid("x".repeat(256)))
    );
}

#[test]
fn renaming_to_the_same_name_or_only_its_case_is_allowed() {
    let (_d, dir) = tmp();
    let file = dir.join("Main.rs");
    std::fs::write(&file, "").unwrap();
    assert_eq!(validate_name(&dir, "Main.rs", Some(&file)), None);
    // APFS is case-insensitive: "main.rs" finds the same file, which is not a conflict.
    assert_eq!(validate_name(&dir, "main.rs", Some(&file)), None);
    let renamed = rename(&file, "main.rs", &dir).unwrap();
    assert_eq!(renamed, dir.join("main.rs"));
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["main.rs"]);
}

#[test]
fn create_file_and_folder_make_missing_parents() {
    let (_d, dir) = tmp();
    let f = create_file(&dir, "src/bin/tool.rs").unwrap();
    assert_eq!(f, dir.join("src/bin/tool.rs"));
    assert!(f.is_file());
    let d = create_folder(&dir, "assets/icons").unwrap();
    assert!(d.is_dir());
    assert!(matches!(
        create_file(&dir, "src/bin/tool.rs"),
        Err(OpError::Name(NameProblem::Exists(_)))
    ));
    assert!(matches!(
        create_folder(&dir, ""),
        Err(OpError::Name(NameProblem::Empty))
    ));
    // A whitespace warning does not block the operation.
    assert!(create_file(&dir, "trailing ").is_ok());
}

#[test]
fn rename_keeps_the_parent_and_refuses_to_overwrite() {
    let (_d, dir) = tmp();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    std::fs::write(dir.join("b.txt"), "b").unwrap();
    assert!(matches!(
        rename(&dir.join("a.txt"), "b.txt", &dir),
        Err(OpError::Name(NameProblem::Exists(_)))
    ));
    let c = rename(&dir.join("a.txt"), "c.txt", &dir).unwrap();
    assert_eq!(std::fs::read_to_string(c).unwrap(), "a");
    assert!(matches!(
        rename(&dir.join("missing.txt"), "d.txt", &dir),
        Err(OpError::Io { .. })
    ));
}

#[test]
fn move_into_a_folder_reports_conflicts_and_cycles() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("dst")).unwrap();
    std::fs::create_dir_all(dir.join("src/inner")).unwrap();
    std::fs::write(dir.join("f.txt"), "1").unwrap();
    std::fs::write(dir.join("dst/f.txt"), "old").unwrap();
    let conflict = move_into(&dir.join("f.txt"), &dir.join("dst"), false, &dir).unwrap_err();
    assert_eq!(
        conflict.to_string(),
        "A file or folder with the name 'f.txt' already exists in the destination folder. Do you want to replace it?"
    );
    assert!(matches!(conflict, OpError::Conflict { .. }));
    let moved = move_into(&dir.join("f.txt"), &dir.join("dst"), true, &dir).unwrap();
    assert_eq!(std::fs::read_to_string(moved).unwrap(), "1");
    assert!(matches!(
        move_into(&dir.join("src"), &dir.join("src/inner"), false, &dir),
        Err(OpError::IntoItself { .. })
    ));
    // Moving into its own parent is a no-op.
    assert_eq!(
        move_into(&dir.join("src"), &dir, false, &dir).unwrap(),
        dir.join("src")
    );
    let moved_dir = move_into(&dir.join("src"), &dir.join("dst"), false, &dir).unwrap();
    assert!(moved_dir.join("inner").is_dir());
}

#[test]
fn delete_permanently_removes_files_and_folders() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("d/e")).unwrap();
    std::fs::write(dir.join("d/e/f"), "").unwrap();
    std::fs::write(dir.join("g"), "").unwrap();
    delete_permanently(&dir.join("d"), &dir).unwrap();
    delete_permanently(&dir.join("g"), &dir).unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
    assert!(delete_permanently(Path::new("/definitely/not/here"), &dir).is_err());
}

/// Under the test fuse (P7-TRASH-FUSE) the file goes to the fake Trash, never the user's.
#[test]
fn move_to_trash_moves_the_file_out() {
    let (_d, dir) = tmp();
    let f = dir.join("nv-workspace-trash-test.txt");
    std::fs::write(&f, "").unwrap();
    nv_workspace::move_to_trash(&f, &dir).unwrap();
    assert!(!f.exists());
    assert!(nv_workspace::trash_fuse::fake_trash_location(&f).is_some_and(|p| p.exists()));
}

#[test]
fn move_over_a_folder_that_contains_the_source_is_refused_and_keeps_the_tree() {
    // Dropping `b/a/b` onto the root with Replace would replace `b`, which holds the source.
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("b/a/b")).unwrap();
    std::fs::write(dir.join("b/a/b/src.txt"), "src").unwrap();
    std::fs::write(dir.join("b/keep.txt"), "keep").unwrap();
    let err = move_into(&dir.join("b/a/b"), &dir, true, &dir).unwrap_err();
    assert!(matches!(err, OpError::ReplacesAncestor { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        format!(
            "Unable to move/copy '{}' into '{}' since a file would replace the folder it is contained in.",
            dir.join("b/a/b").display(),
            dir.join("b").display()
        )
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("b/keep.txt")).unwrap(),
        "keep"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("b/a/b/src.txt")).unwrap(),
        "src"
    );
}

#[test]
fn a_failed_move_with_replace_keeps_the_replaced_entry() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("ro")).unwrap();
    std::fs::create_dir_all(dir.join("dst")).unwrap();
    std::fs::write(dir.join("ro/f.txt"), "new").unwrap();
    std::fs::write(dir.join("dst/f.txt"), "old").unwrap();
    // A read-only source folder: the entry cannot be unlinked from it, so the rename fails.
    std::fs::set_permissions(dir.join("ro"), std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(dir.join("ro/probe"), "").is_ok() {
        return; // root ignores the mode, so nothing can make the rename fail here
    }
    let result = move_into(&dir.join("ro/f.txt"), &dir.join("dst"), true, &dir);
    std::fs::set_permissions(dir.join("ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(OpError::Io { .. })), "{result:?}");
    assert_eq!(
        std::fs::read_to_string(dir.join("dst/f.txt")).unwrap(),
        "old"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("ro/f.txt")).unwrap(),
        "new"
    );
    let left: Vec<String> = std::fs::read_dir(dir.join("dst"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["f.txt"], "no set-aside copy is left behind");
}

#[test]
fn move_with_replace_replaces_a_folder_and_leaves_no_set_aside_copy() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("src/pkg")).unwrap();
    std::fs::create_dir_all(dir.join("dst/pkg/old")).unwrap();
    std::fs::write(dir.join("src/pkg/new.txt"), "n").unwrap();
    let moved = move_into(&dir.join("src/pkg"), &dir.join("dst"), true, &dir).unwrap();
    assert!(moved.join("new.txt").is_file());
    assert!(!moved.join("old").exists());
    let left: Vec<String> = std::fs::read_dir(dir.join("dst"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["pkg"]);
}

#[test]
fn the_workspace_folder_and_its_ancestors_are_never_deleted_moved_or_renamed() {
    let (_d, dir) = tmp();
    let ws = dir.join("ws");
    std::fs::create_dir_all(ws.join("sub")).unwrap();
    std::fs::write(ws.join("keep.txt"), "keep").unwrap();
    fn is_root<T>(r: Result<T, OpError>) -> bool {
        matches!(r, Err(OpError::WorkspaceRoot { .. }))
    }
    for p in [&ws, &dir] {
        assert!(is_root(delete_permanently(p, &ws)), "{p:?}");
        assert!(is_root(nv_workspace::move_to_trash(p, &ws)), "{p:?}");
        assert!(is_root(rename(p, "other", &ws)), "{p:?}");
        assert!(is_root(move_into(p, &ws.join("sub"), true, &ws)), "{p:?}");
    }
    // The same folder spelled differently (a trailing `.` component) is still the root.
    assert!(is_root(delete_permanently(&ws.join("."), &ws)));
    assert_eq!(
        delete_permanently(&ws, &ws).unwrap_err().to_string(),
        format!(
            "The workspace folder '{}' cannot be deleted, moved or renamed.",
            ws.display()
        )
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("keep.txt")).unwrap(),
        "keep"
    );
    // Entries inside the workspace are fine.
    delete_permanently(&ws.join("keep.txt"), &ws).unwrap();
}

mod copy {
    use super::tmp;
    use nv_workspace::{OpError, copy_into, increment_file_name};

    #[test]
    fn a_name_grows_a_copy_suffix_then_a_counter_like_vs_codes_simple_naming() {
        for (name, dir, want) in [
            ("file.txt", false, "file copy.txt"),
            ("file copy.txt", false, "file copy 2.txt"),
            ("file copy 2.txt", false, "file copy 3.txt"),
            ("file copy 9.txt", false, "file copy 10.txt"),
            ("src", true, "src copy"),
            ("src copy", true, "src copy 2"),
            (".gitignore", false, ".gitignore copy"),
            ("a.tar.gz", false, "a.tar copy.gz"),
            ("Makefile", false, "Makefile copy"),
            // A folder's dots are not an extension.
            ("v1.2", true, "v1.2 copy"),
            // " copy" alone is not "<something> copy".
            (" copy", false, " copy copy"),
        ] {
            assert_eq!(increment_file_name(name, dir), want, "{name}");
        }
    }

    #[test]
    fn a_copy_lands_in_the_target_under_its_own_name() {
        let (_d, dir) = tmp();
        std::fs::create_dir(dir.join("dest")).unwrap();
        std::fs::write(dir.join("a.txt"), "hello").unwrap();
        let to = copy_into(&dir.join("a.txt"), &dir.join("dest")).unwrap();
        assert_eq!(to, dir.join("dest/a.txt"));
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "hello");
        assert!(dir.join("a.txt").exists(), "the original stays");
    }

    #[test]
    fn a_copy_beside_the_original_or_onto_a_taken_name_never_overwrites() {
        let (_d, dir) = tmp();
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        let first = copy_into(&dir.join("a.txt"), &dir).unwrap();
        assert_eq!(first, dir.join("a copy.txt"));
        std::fs::write(&first, "edited").unwrap();
        let second = copy_into(&dir.join("a.txt"), &dir).unwrap();
        assert_eq!(second, dir.join("a copy 2.txt"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "edited");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
    }

    #[test]
    fn a_folder_is_copied_with_everything_in_it() {
        let (_d, dir) = tmp();
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/deep/x.rs"), "x").unwrap();
        std::fs::write(dir.join("src/y.rs"), "y").unwrap();
        std::fs::create_dir(dir.join("dest")).unwrap();
        std::fs::create_dir(dir.join("dest/src")).unwrap();
        let to = copy_into(&dir.join("src"), &dir.join("dest")).unwrap();
        assert_eq!(to, dir.join("dest/src copy"));
        assert_eq!(std::fs::read_to_string(to.join("deep/x.rs")).unwrap(), "x");
        assert_eq!(std::fs::read_to_string(to.join("y.rs")).unwrap(), "y");
    }

    #[test]
    fn a_folder_cannot_be_copied_into_itself() {
        let (_d, dir) = tmp();
        std::fs::create_dir_all(dir.join("src/inner")).unwrap();
        assert!(matches!(
            copy_into(&dir.join("src"), &dir.join("src/inner")),
            Err(OpError::PasteIntoAncestor)
        ));
        assert_eq!(
            OpError::PasteIntoAncestor.to_string(),
            "File to paste is an ancestor of the destination folder"
        );
        assert!(!dir.join("src/inner/src").exists());
    }

    #[test]
    fn a_missing_source_is_an_error_and_leaves_nothing_behind() {
        let (_d, dir) = tmp();
        std::fs::create_dir(dir.join("dest")).unwrap();
        assert!(copy_into(&dir.join("gone.txt"), &dir.join("dest")).is_err());
        assert_eq!(std::fs::read_dir(dir.join("dest")).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_copied_as_a_symlink() {
        let (_d, dir) = tmp();
        std::fs::write(dir.join("t.txt"), "t").unwrap();
        std::os::unix::fs::symlink("t.txt", dir.join("l")).unwrap();
        std::fs::create_dir(dir.join("dest")).unwrap();
        let to = copy_into(&dir.join("l"), &dir.join("dest")).unwrap();
        assert!(std::fs::symlink_metadata(&to).unwrap().is_symlink());
    }
}

/// A rename that fails after the folders for its new name were made takes them away again.
#[test]
fn a_failed_rename_leaves_no_empty_folders() {
    let (_d, dir) = tmp();
    std::fs::create_dir(dir.join("a")).unwrap();
    // `a` cannot move into itself: the rename fails after `a/b` would have been made.
    let err = rename(&dir.join("a"), "a/b/c", &dir.join("elsewhere"));
    assert!(err.is_err());
    assert!(
        dir.join("a").read_dir().unwrap().next().is_none(),
        "a/b left"
    );
    // Folders that existed before stay.
    std::fs::create_dir_all(dir.join("keep/inner")).unwrap();
    std::fs::write(dir.join("f.txt"), "").unwrap();
    std::fs::write(dir.join("keep/inner/f.txt"), "").unwrap();
    assert!(rename(&dir.join("f.txt"), "keep/inner/f.txt", &dir).is_err());
    assert!(dir.join("keep/inner").is_dir());
}

/// A copy of a folder with a FIFO in it skips the FIFO instead of blocking on it; a FIFO
/// copied by itself is refused.
#[test]
fn copying_skips_fifos_and_refuses_a_lone_one() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.txt"), "a").unwrap();
    let fifo = dir.join("src/pipe");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    std::fs::create_dir_all(dir.join("dst")).unwrap();
    let to = nv_workspace::copy_into(&dir.join("src"), &dir.join("dst")).unwrap();
    assert_eq!(std::fs::read_to_string(to.join("a.txt")).unwrap(), "a");
    assert!(!to.join("pipe").exists());
    assert!(nv_workspace::copy_into(&fifo, &dir.join("dst")).is_err());
    assert!(!dir.join("dst/pipe").exists());
}

/// A move across volumes (`EXDEV`) falls back to copy then delete.
#[test]
fn a_cross_device_move_copies_then_deletes() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("from/sub")).unwrap();
    std::fs::write(dir.join("from/sub/a.txt"), "a").unwrap();
    std::fs::create_dir_all(dir.join("to")).unwrap();
    let exdev = std::io::Error::from_raw_os_error(libc::EXDEV);
    assert!(nv_workspace::is_cross_device(&exdev));
    assert!(!nv_workspace::is_cross_device(&std::io::Error::from(
        std::io::ErrorKind::NotFound
    )));
    nv_workspace::move_across_devices(&dir.join("from"), &dir.join("to/from")).unwrap();
    assert!(!dir.join("from").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("to/from/sub/a.txt")).unwrap(),
        "a"
    );
}

fn exdev(_: &std::path::Path, _: &std::path::Path) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::EXDEV))
}

fn fifo(path: &std::path::Path) {
    let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

/// `move_into` falls back to copy then delete when the rename crosses volumes.
#[test]
fn move_into_copies_then_deletes_on_exdev() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("src/sub")).unwrap();
    std::fs::write(dir.join("src/sub/a.txt"), "a").unwrap();
    std::fs::create_dir_all(dir.join("dst")).unwrap();
    let to = nv_workspace::move_into_via(&dir.join("src"), &dir.join("dst"), false, &dir, &exdev)
        .unwrap();
    assert_eq!(to, dir.join("dst/src"));
    assert!(!dir.join("src").exists());
    assert_eq!(std::fs::read_to_string(to.join("sub/a.txt")).unwrap(), "a");
}

/// A cross-volume move of a folder holding a FIFO would delete the FIFO with the source:
/// it refuses, keeps the whole source and leaves no copy.
#[test]
fn a_cross_device_move_of_a_folder_with_a_fifo_keeps_the_source() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.txt"), "a").unwrap();
    fifo(&dir.join("src/pipe"));
    std::fs::create_dir_all(dir.join("dst")).unwrap();
    let err = nv_workspace::move_into_via(&dir.join("src"), &dir.join("dst"), false, &dir, &exdev)
        .unwrap_err();
    assert!(matches!(err, nv_workspace::OpError::Io { .. }), "{err:?}");
    assert_eq!(std::fs::read_to_string(dir.join("src/a.txt")).unwrap(), "a");
    assert!(
        std::fs::symlink_metadata(dir.join("src/pipe")).is_ok(),
        "the FIFO is still there"
    );
    assert!(!dir.join("dst/src").exists(), "no half copy is left");
}

/// A copy that fails halfway (an unreadable file) leaves the source whole and removes the
/// copy; a replaced entry is put back.
#[test]
fn a_failed_cross_device_move_leaves_the_source_and_the_replaced_entry() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.txt"), "a").unwrap();
    std::fs::write(dir.join("src/b.txt"), "b").unwrap();
    std::fs::set_permissions(
        dir.join("src/b.txt"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("dst/src")).unwrap();
    std::fs::write(dir.join("dst/src/old.txt"), "old").unwrap();
    let result =
        nv_workspace::move_into_via(&dir.join("src"), &dir.join("dst"), true, &dir, &exdev);
    std::fs::set_permissions(
        dir.join("src/b.txt"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(dir.join("src/a.txt")).unwrap(), "a");
    assert_eq!(std::fs::read_to_string(dir.join("src/b.txt")).unwrap(), "b");
    assert_eq!(
        std::fs::read_to_string(dir.join("dst/src/old.txt")).unwrap(),
        "old",
        "the replaced entry is back"
    );
    assert!(!dir.join("dst/src/a.txt").exists());
}

/// A save that lands on the source while it is being copied would be deleted with it: the
/// move notices the source changed, keeps it and the copy, and reports an error.
#[test]
fn a_cross_device_move_keeps_both_when_the_source_changed_during_the_copy() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("from/sub")).unwrap();
    std::fs::write(dir.join("from/sub/a.txt"), "a").unwrap();
    std::fs::create_dir_all(dir.join("to")).unwrap();
    let edit = || std::fs::write(dir.join("from/sub/a.txt"), "edited").unwrap();
    let err =
        nv_workspace::move_across_devices_with(&dir.join("from"), &dir.join("to/from"), &edit)
            .unwrap_err();
    assert!(matches!(err, nv_workspace::OpError::Io { .. }), "{err:?}");
    assert_eq!(
        std::fs::read_to_string(dir.join("from/sub/a.txt")).unwrap(),
        "edited",
        "the edit is not deleted"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("to/from/sub/a.txt")).unwrap(),
        "a",
        "the copy stays"
    );
}

/// Same for a file replaced by a write-and-rename (what a save does): same size, new inode.
#[test]
fn a_cross_device_move_keeps_both_when_the_source_was_replaced_during_the_copy() {
    let (_d, dir) = tmp();
    std::fs::create_dir_all(dir.join("to")).unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    let replace = || {
        std::fs::write(dir.join("tmp"), "b").unwrap();
        std::fs::rename(dir.join("tmp"), dir.join("a.txt")).unwrap();
    };
    let result =
        nv_workspace::move_across_devices_with(&dir.join("a.txt"), &dir.join("to/a.txt"), &replace);
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "b");
    assert_eq!(std::fs::read_to_string(dir.join("to/a.txt")).unwrap(), "a");
}
