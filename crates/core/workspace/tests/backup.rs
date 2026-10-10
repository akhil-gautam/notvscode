//! Hot exit backups: atomic writes, truncation-safe reads, pruning, containment.
use nv_workspace::backup::{BackupKey, BackupMeta, BackupStore};
use std::path::PathBuf;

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
fn prune_unreferenced_removes_other_windows_but_keeps_listed() {
    let (d, s) = store();
    for w in ["keep", "old1", "old2"] {
        s.write(w, &key(), &meta(1), "x").unwrap();
    }
    s.prune_unreferenced(&["keep".to_string()]);
    assert!(s.read("keep", &key()).is_some());
    assert!(!d.path().join("Backups/old1").exists());
    assert!(!d.path().join("Backups/old2").exists());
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
