//! The write ordering's bookkeeping. Alone in its binary: the ordering is process-wide, and
//! other tests' writes in flight would keep entries alive.
use nv_workspace::backup::{BackupKey, BackupMeta, BackupStore, ordering_entries_for_test};
use std::path::PathBuf;

#[test]
fn the_ordering_forgets_a_path_once_no_write_is_in_flight() {
    let d = tempfile::tempdir().unwrap();
    let s = BackupStore::new(d.path().join("Backups"));
    for i in 0..50 {
        let key = BackupKey::File(PathBuf::from(format!("/work/f{i}.txt")));
        s.write("w", &key, &BackupMeta::default(), "x").unwrap();
        s.discard("w", &key);
    }
    s.discard_window_except("w", &[]);
    assert_eq!(
        ordering_entries_for_test(),
        0,
        "one entry for every backup ever written"
    );
    // While a write is in flight a discard is remembered, and forgotten when it ends.
    let key = BackupKey::Untitled(1);
    let other = s.clone();
    s.write_with("w", &key, &BackupMeta::default(), 1, |w| {
        other.discard("w", &key);
        assert!(ordering_entries_for_test() > 0);
        std::io::Write::write_all(w, b"x")
    })
    .unwrap();
    assert_eq!(ordering_entries_for_test(), 0);
}
