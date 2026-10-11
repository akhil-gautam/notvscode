//! Hot exit backups: atomic writes, truncation-safe reads, pruning, containment.
use nv_workspace::backup::{BackupKey, BackupMeta, BackupStore, Move, folder_dir};
use std::path::{Path, PathBuf};

fn store() -> (tempfile::TempDir, BackupStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = BackupStore::new(dir.path().join("Backups"));
    (dir, s)
}

fn meta(version: u64) -> BackupMeta {
    BackupMeta {
        resource: "/work/a.txt".into(),
        version_id: version,
        mtime_ms: Some(1_700_000_000_123),
        language: Some("plaintext".into()),
        encoding: Some("utf8".into()),
        folder: None,
    }
}

fn key() -> BackupKey {
    BackupKey::File(PathBuf::from("/work/a.txt"))
}

#[test]
fn write_then_read_round_trips_content_and_meta() {
    let (_d, s) = store();
    let text = "héllo\nwörld \u{1F600}\n\nno final newline";
    s.write("w1", &key(), &meta(7), text).unwrap();
    let (m, content) = s.read("w1", &key()).expect("a backup");
    assert_eq!(m, meta(7));
    assert_eq!(content, text);
    assert_eq!(s.list("w1"), [key()]);
    // Untitled keys round trip too, and an empty text.
    s.write("w1", &BackupKey::Untitled(3), &meta(1), "")
        .unwrap();
    assert_eq!(s.read("w1", &BackupKey::Untitled(3)).unwrap().1, "");
    assert_eq!(s.read("w1", &BackupKey::Untitled(4)), None);
}

#[test]
fn a_truncated_backup_is_ignored_and_the_file_on_disk_wins() {
    let (d, s) = store();
    s.write("w1", &key(), &meta(2), "one\ntwo\nthree \u{e9}\n")
        .unwrap();
    let file = std::fs::read_dir(d.path().join("Backups/w1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let whole = std::fs::read(&file).unwrap();
    for cut in 0..whole.len() {
        std::fs::write(&file, &whole[..cut]).unwrap();
        assert_eq!(
            s.read("w1", &key()),
            None,
            "a prefix of {cut} bytes reads as absent"
        );
    }
    std::fs::write(&file, &whole).unwrap();
    assert!(s.read("w1", &key()).is_some());
    // A cut file is dropped by the next listing.
    std::fs::write(&file, &whole[..whole.len() - 3]).unwrap();
    assert_eq!(s.list("w1"), Vec::<BackupKey>::new());
    assert!(!file.exists(), "removed");
}

#[test]
fn a_write_that_fails_midway_leaves_the_previous_backup_intact() {
    let (d, s) = store();
    s.write("w1", &key(), &meta(1), "old text\n").unwrap();
    let failed = s.write_with("w1", &key(), &meta(2), 100, |w| {
        w.write_all(b"half of the new te")?;
        Err(std::io::Error::other("disk full"))
    });
    assert!(failed.is_err());
    let (m, content) = s.read("w1", &key()).unwrap();
    assert_eq!((m.version_id, content.as_str()), (1, "old text\n"));
    let names: Vec<_> = std::fs::read_dir(d.path().join("Backups/w1"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 1, "no temp file left: {names:?}");
    // A body of the wrong length is a failure too.
    let wrong = s.write_with("w1", &key(), &meta(3), 5, |w| w.write_all(b"abc"));
    assert!(wrong.is_err());
    assert_eq!(s.read("w1", &key()).unwrap().0.version_id, 1);
}

#[test]
fn discard_removes_the_file_and_the_empty_directory() {
    let (d, s) = store();
    s.write("w1", &key(), &meta(1), "x").unwrap();
    s.write("w1", &BackupKey::Untitled(1), &meta(1), "y")
        .unwrap();
    s.discard("w1", &key());
    assert_eq!(s.read("w1", &key()), None);
    assert!(
        d.path().join("Backups/w1").exists(),
        "another backup remains"
    );
    s.discard("w1", &BackupKey::Untitled(1));
    assert!(
        !d.path().join("Backups/w1").exists(),
        "the empty folder goes"
    );
    s.discard("w1", &key());
}

#[test]
fn startup_pruning_removes_only_folders_without_a_whole_backup() {
    let (d, s) = store();
    // Windows that are not coming back this launch keep their unsaved text: nothing
    // refers to them, and nothing is deleted for that.
    for w in ["one", "two", &folder_dir(Path::new("/work/proj"))] {
        s.write(w, &key(), &meta(1), "unsaved").unwrap();
    }
    // A folder with nothing whole in it (an empty one, or a write cut short) goes.
    std::fs::create_dir_all(d.path().join("Backups/hollow")).unwrap();
    s.write("cut", &key(), &meta(1), "0123456789").unwrap();
    let cut = d.path().join("Backups/cut");
    let file = std::fs::read_dir(&cut)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, &bytes[..bytes.len() - 3]).unwrap();
    s.prune_empty();
    for w in ["one", "two", &folder_dir(Path::new("/work/proj"))] {
        assert!(s.read(w, &key()).is_some(), "{w} keeps its backup");
    }
    assert!(!d.path().join("Backups/hollow").exists());
    assert!(
        !cut.exists(),
        "a folder holding only a cut-short write goes"
    );
}

#[test]
fn empty_windows_are_found_by_their_ids_and_folder_windows_by_the_folder() {
    let (_d, s) = store();
    let proj = folder_dir(Path::new("/work/proj"));
    assert!(proj.starts_with("folder-"));
    assert_ne!(proj, folder_dir(Path::new("/work/other")));
    for w in ["1a2b-3c", "ffee-0", proj.as_str()] {
        s.write(w, &key(), &meta(1), "x").unwrap();
    }
    assert_eq!(s.empty_window_ids(), ["1a2b-3c", "ffee-0"]);
}

#[test]
fn discarding_a_window_keeps_the_backups_that_were_not_brought_back() {
    let (_d, s) = store();
    let other = BackupKey::Untitled(2);
    s.write("w", &key(), &meta(1), "a").unwrap();
    s.write("w", &other, &meta(1), "b").unwrap();
    s.discard_window_except("w", std::slice::from_ref(&other));
    assert_eq!(s.list("w"), std::slice::from_ref(&other));
    s.discard_window_except("w", &[]);
    assert!(s.list("w").is_empty());
}

#[test]
fn two_writers_of_one_key_never_share_a_temp_file_and_the_newer_one_wins() {
    let (d, s) = store();
    // The inner write starts and ends while the outer one is half way: with one temp name
    // per key it would truncate the outer's file and rename it away. The outer is the older
    // write, so when it finishes it does not land over the newer one.
    let inner = s.clone();
    s.write_with("w", &key(), &meta(1), 5, |w| {
        w.write_all(b"ab")?;
        inner.write("w", &key(), &meta(2), "inner")?;
        w.write_all(b"cde")
    })
    .expect("the outer write is not disturbed");
    let (m, text) = s.read("w", &key()).unwrap();
    assert_eq!((m.version_id, text.as_str()), (2, "inner"));
    let strays: Vec<_> = std::fs::read_dir(d.path().join("Backups/w"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "tmp"))
        .collect();
    assert!(strays.is_empty(), "{strays:?}");
}

// R1-5: an older write never lands after a newer one, nor after the backup was discarded.

#[test]
fn a_write_that_started_before_a_discard_never_lands_after_it() {
    let (_d, s) = store();
    s.write("w", &key(), &meta(1), "old").unwrap();
    let other = s.clone();
    s.write_with("w", &key(), &meta(2), 3, |w| {
        // The document was saved while this write was in flight: its backup is discarded.
        other.discard("w", &key());
        w.write_all(b"new")
    })
    .unwrap();
    assert_eq!(s.read("w", &key()), None, "the late write left a ghost");
    // A write that starts after the discard lands.
    s.write("w", &key(), &meta(3), "again").unwrap();
    assert_eq!(s.read("w", &key()).unwrap().1, "again");
}

#[test]
fn a_write_that_started_before_the_folders_removal_never_lands_after_it() {
    let (_d, s) = store();
    s.write("w", &key(), &meta(1), "old").unwrap();
    let other = s.clone();
    s.write_with("w", &key(), &meta(2), 3, |w| {
        other.discard_window_except("w", &[]);
        w.write_all(b"new")
    })
    .unwrap();
    assert!(s.list("w").is_empty(), "the late write left a ghost");
}

/// Sets when every backup in `window`'s folder was written, `secs` seconds ago.
fn written_ago(root: &Path, window: &str, secs: u64) {
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    for entry in std::fs::read_dir(root.join(window)).unwrap().flatten() {
        let file = std::fs::File::options()
            .write(true)
            .open(entry.path())
            .unwrap();
        file.set_modified(when).unwrap();
    }
}

#[test]
fn a_backup_moves_between_folders() {
    let (_d, s) = store();
    s.write("old", &key(), &meta(1), "text").unwrap();
    assert_eq!(
        s.move_key("old", "new", &key(), &|_| false),
        Move::Moved(key())
    );
    assert_eq!(s.read("new", &key()).unwrap().1, "text");
    assert_eq!(s.read("old", &key()), None);
    assert_eq!(
        s.move_key("old", "new", &key(), &|_| false),
        Move::Stayed,
        "nothing left"
    );
}

// R3-2: when both folders hold a backup of the key, the newer text is the one that stays, so
// a relaunch after a crash brings back the newer text and nothing is left where no window
// reads it.

#[test]
fn a_moved_backup_newer_than_the_other_folders_replaces_it() {
    let (d, s) = store();
    let root = d.path().join("Backups");
    s.write("new", &key(), &meta(1), "older").unwrap();
    written_ago(&root, "new", 60);
    s.write("old", &key(), &meta(2), "newer").unwrap();
    assert_eq!(
        s.move_key("old", "new", &key(), &|_| false),
        Move::Moved(key())
    );
    assert_eq!(s.read("new", &key()).unwrap().1, "newer");
    assert_eq!(s.read("old", &key()), None);
    assert!(!root.join("old").exists(), "the emptied folder goes");
}

#[test]
fn a_moved_backup_older_than_the_other_folders_gives_way_to_it() {
    let (d, s) = store();
    let root = d.path().join("Backups");
    s.write("old", &key(), &meta(1), "older").unwrap();
    written_ago(&root, "old", 60);
    s.write("new", &key(), &meta(2), "newer").unwrap();
    assert_eq!(
        s.move_key("old", "new", &key(), &|_| false),
        Move::Superseded
    );
    assert_eq!(s.read("new", &key()).unwrap().1, "newer");
    assert_eq!(s.read("old", &key()), None, "no older copy is left behind");
    assert!(!root.join("old").exists(), "the emptied folder goes");
}

#[test]
fn an_untitled_backup_never_replaces_another_documents_of_the_same_number() {
    let (_d, s) = store();
    let one = BackupKey::Untitled(1);
    s.write("old", &one, &meta(1), "mine").unwrap();
    s.write("new", &one, &meta(1), "theirs").unwrap();
    s.write("new", &BackupKey::Untitled(2), &meta(1), "third")
        .unwrap();
    // The numbers are documents, not versions of one: both texts stay, the moved one under
    // a number the folder does not use.
    assert_eq!(
        s.move_key("old", "new", &one, &|_| false),
        Move::Moved(BackupKey::Untitled(3))
    );
    assert_eq!(s.read("new", &one).unwrap().1, "theirs");
    assert_eq!(s.read("new", &BackupKey::Untitled(2)).unwrap().1, "third");
    let (m, text) = s.read("new", &BackupKey::Untitled(3)).unwrap();
    assert_eq!((m.resource.as_str(), text.as_str()), ("untitled:3", "mine"));
    assert!(s.list("old").is_empty());
}

#[test]
fn backups_never_leave_the_root() {
    let (d, s) = store();
    let evil = BackupKey::File(PathBuf::from("../../../escape/../x"));
    s.write("../../w", &evil, &meta(1), "x").unwrap();
    assert!(s.read("../../w", &evil).is_some());
    let mut found = Vec::new();
    fn walk(p: &std::path::Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), out);
            } else {
                out.push(e.path());
            }
        }
    }
    walk(d.path(), &mut found);
    assert_eq!(found.len(), 1);
    assert!(
        found[0].starts_with(d.path().join("Backups")),
        "{:?}",
        found[0]
    );
    assert!(!found[0].to_string_lossy().contains(".."));
}

// R2-2 (c): a listing does not delete the temp file of a write in progress.

#[test]
fn listing_leaves_the_temp_file_of_a_write_in_progress() {
    let (_d, s) = store();
    let lister = s.clone();
    s.write_with("w", &key(), &meta(1), 3, |w| {
        w.write_all(b"ab")?;
        // Another part of the app lists the folder while this write is half way.
        assert!(lister.list("w").is_empty());
        w.write_all(b"c")
    })
    .unwrap();
    assert_eq!(
        s.read("w", &key()).unwrap().1,
        "abc",
        "the listing removed the write's temp file"
    );
}

#[test]
fn startup_housekeeping_removes_the_temp_files_of_writes_that_never_finished() {
    let (d, s) = store();
    s.write("w", &key(), &meta(1), "kept").unwrap();
    let stray = d.path().join("Backups/w/file-0.1-2.tmp");
    std::fs::write(&stray, "half").unwrap();
    s.prune_empty();
    assert!(!stray.exists());
    assert_eq!(s.read("w", &key()).unwrap().1, "kept");
}

// P7C-FWA-6 (R1-6): MAIN 493494 `validateFolders` converts the backups of a folder that no
// longer exists into an empty window's (`convertToEmptyWindowBackup`).

#[test]
fn the_backups_of_a_folder_that_is_gone_become_an_empty_windows() {
    let (d, s) = store();
    let proj = d.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let dir = folder_dir(&proj);
    let in_proj = BackupMeta {
        folder: Some(proj.to_string_lossy().into_owned()),
        ..meta(1)
    };
    s.write(&dir, &key(), &in_proj, "unsaved").unwrap();
    s.write(&dir, &BackupKey::Untitled(2), &in_proj, "scratch")
        .unwrap();
    // A folder that is there keeps its backups where they are.
    assert!(s.rehome_gone_folders().is_empty());
    assert_eq!(s.list(&dir).len(), 2);
    assert!(s.empty_window_ids().is_empty());
    // Gone (renamed, moved, deleted): an empty window has them now.
    std::fs::remove_dir(&proj).unwrap();
    let ids = s.rehome_gone_folders();
    assert_eq!(s.empty_window_ids(), ids);
    let [id] = &ids[..] else {
        panic!("one empty window: {ids:?}")
    };
    assert!(!id.starts_with("folder-"));
    assert_eq!(s.read(id, &key()).unwrap().1, "unsaved");
    assert_eq!(s.read(id, &BackupKey::Untitled(2)).unwrap().1, "scratch");
    assert!(s.list(&dir).is_empty());
    assert!(!d.path().join("Backups").join(&dir).exists());
}

#[test]
fn a_backup_folder_whose_folder_no_backup_names_stays() {
    let (d, s) = store();
    let gone = d.path().join("gone");
    // Written before backups named their folder, or moved in from another window.
    s.write(&folder_dir(&gone), &key(), &meta(1), "unsaved")
        .unwrap();
    // A backup naming another folder than the one its backup folder is of says nothing.
    let other = BackupMeta {
        folder: Some(d.path().join("other").to_string_lossy().into_owned()),
        ..meta(1)
    };
    s.write(&folder_dir(&gone), &BackupKey::Untitled(1), &other, "x")
        .unwrap();
    assert!(s.rehome_gone_folders().is_empty());
    assert_eq!(s.list(&folder_dir(&gone)).len(), 2);
}

// P7C-FWA-7 (R4-2): a moved untitled backup never takes the number of an open untitled
// document (whose own backup would be written over it), even when the other folder holds no
// backup of that number.

#[test]
fn a_moved_untitled_backup_avoids_the_numbers_of_open_documents() {
    let (_d, s) = store();
    let one = BackupKey::Untitled(1);
    s.write("old", &one, &meta(1), "mine").unwrap();
    s.write("new", &BackupKey::Untitled(2), &meta(1), "theirs")
        .unwrap();
    let open = [1, 3];
    assert_eq!(
        s.move_key("old", "new", &one, &|n| open.contains(&n)),
        Move::Moved(BackupKey::Untitled(4))
    );
    let (m, text) = s.read("new", &BackupKey::Untitled(4)).unwrap();
    assert_eq!((m.resource.as_str(), text.as_str()), ("untitled:4", "mine"));
    assert_eq!(s.read("new", &one), None);
    assert!(s.list("old").is_empty());
}
