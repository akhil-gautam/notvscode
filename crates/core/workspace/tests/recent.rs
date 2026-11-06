//! Recently opened folders and files, and Quick Open's editor history, persisted in
//! `storage.json`.
use nv_workspace::{MAX_EDITOR_HISTORY, MAX_RECENT, Storage};
use std::path::PathBuf;

#[test]
fn most_recent_first_without_duplicates() {
    let mut s = Storage::default();
    s.add_recent_folder(PathBuf::from("/a"));
    s.add_recent_folder(PathBuf::from("/b"));
    s.add_recent_folder(PathBuf::from("/a"));
    assert_eq!(s.recent_folders, [PathBuf::from("/a"), PathBuf::from("/b")]);
    s.add_recent_file(PathBuf::from("/a/x.rs"));
    s.add_recent_file(PathBuf::from("/a/y.rs"));
    assert_eq!(s.recent_files[0], PathBuf::from("/a/y.rs"));
    for i in 0..MAX_RECENT + 10 {
        s.add_recent_file(PathBuf::from(format!("/f{i}")));
    }
    assert_eq!(s.recent_files.len(), MAX_RECENT);
    s.add_editor_history(&PathBuf::from("/a"), PathBuf::from("/a/x.rs"));
    s.clear_recent();
    assert!(s.recent_files.is_empty() && s.recent_folders.is_empty());
    assert!(s.editor_history(&PathBuf::from("/a")).is_empty());
}

#[test]
fn editor_history_is_per_folder_and_capped() {
    let mut s = Storage::default();
    let ws = PathBuf::from("/ws");
    s.add_editor_history(&ws, PathBuf::from("/ws/a"));
    s.add_editor_history(&ws, PathBuf::from("/ws/b"));
    s.add_editor_history(&ws, PathBuf::from("/ws/a"));
    assert_eq!(
        s.editor_history(&ws),
        [PathBuf::from("/ws/a"), PathBuf::from("/ws/b")]
    );
    assert!(s.editor_history(&PathBuf::from("/other")).is_empty());
    for i in 0..MAX_EDITOR_HISTORY + 5 {
        s.add_editor_history(&ws, PathBuf::from(format!("/ws/{i}")));
    }
    assert_eq!(s.editor_history(&ws).len(), MAX_EDITOR_HISTORY);
    s.remove_editor_history(
        &ws,
        &PathBuf::from(format!("/ws/{}", MAX_EDITOR_HISTORY + 4)),
    );
    assert_eq!(s.editor_history(&ws).len(), MAX_EDITOR_HISTORY - 1);
}

#[test]
fn storage_round_trips_through_a_file_and_tolerates_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/storage.json");
    let mut s = Storage::default();
    s.add_recent_folder(PathBuf::from("/proj"));
    s.add_editor_history(&PathBuf::from("/proj"), PathBuf::from("/proj/main.rs"));
    s.save(&path).unwrap();
    let back = Storage::load(&path);
    assert_eq!(back, s);
    std::fs::write(&path, "{ not json").unwrap();
    assert_eq!(Storage::load(&path), Storage::default());
    assert_eq!(
        Storage::load(&dir.path().join("missing.json")),
        Storage::default()
    );
}

/// History follows the files: a rename or move rewrites the entry (and everything under a
/// moved folder) in place, a delete drops it and everything under it.
#[test]
fn editor_history_follows_renames_moves_and_deletes() {
    let mut s = Storage::default();
    let ws = PathBuf::from("/ws");
    for f in [
        "/ws/c.rs",
        "/ws/src/b.rs",
        "/ws/src/deep/a.rs",
        "/ws/srcx/z.rs",
    ] {
        s.add_editor_history(&ws, PathBuf::from(f));
    }
    // Most recent first: srcx/z, src/deep/a, src/b, c.
    s.rename_editor_history(&ws, &PathBuf::from("/ws/src"), &PathBuf::from("/ws/lib"));
    assert_eq!(
        s.editor_history(&ws),
        [
            PathBuf::from("/ws/srcx/z.rs"),
            PathBuf::from("/ws/lib/deep/a.rs"),
            PathBuf::from("/ws/lib/b.rs"),
            PathBuf::from("/ws/c.rs"),
        ]
    );
    // A rename onto a path already in the history keeps the more recent position once.
    s.rename_editor_history(
        &ws,
        &PathBuf::from("/ws/c.rs"),
        &PathBuf::from("/ws/lib/b.rs"),
    );
    assert_eq!(s.editor_history(&ws).len(), 3);
    s.forget_editor_history_under(&ws, &PathBuf::from("/ws/lib"));
    assert_eq!(s.editor_history(&ws), [PathBuf::from("/ws/srcx/z.rs")]);
}

/// The history is kept for the folders still in the recent list, so it cannot grow with every
/// folder ever opened.
#[test]
fn editor_history_does_not_outlive_the_recent_folders() {
    use nv_workspace::MAX_RECENT;
    let mut s = Storage::default();
    for i in 0..MAX_RECENT + 20 {
        let folder = PathBuf::from(format!("/f{i}"));
        s.add_recent_folder(folder.clone());
        s.add_editor_history(&folder, folder.join("a.rs"));
    }
    assert!(s.editor_history(&PathBuf::from("/f0")).is_empty());
    assert!(
        !s.editor_history(&PathBuf::from(format!("/f{}", MAX_RECENT + 19)))
            .is_empty()
    );
    assert!(s.editor_history_folders() <= MAX_RECENT + 1);
}

/// FW-11: the git extension's `confirmBranchPublish` round-trips under its own key, and only
/// a boolean counts.
#[test]
fn confirm_branch_publish_is_kept_under_the_extension_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("storage.json");
    let mut s = Storage::default();
    s.git_confirm_branch_publish = Some(false);
    s.save(&path).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"confirmBranchPublish\": false")
    );
    assert_eq!(Storage::load(&path), s);
    std::fs::write(&path, r#"{"confirmBranchPublish": "no"}"#).unwrap();
    assert_eq!(Storage::load(&path).git_confirm_branch_publish, None);
    assert!(
        !Storage::default()
            .to_json()
            .unwrap()
            .contains("confirmBranchPublish")
    );
}
