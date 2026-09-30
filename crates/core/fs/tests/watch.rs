//! The directory watcher on the real file system (FSEvents on macOS): batches of changed
//! paths after a quiet period, recursive or not, and silence after the handle is dropped.
use nv_fs::watch::{WatchBatch, Watcher};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

const DEBOUNCE: Duration = Duration::from_millis(50);
/// FSEvents delivers within a second or two on a loaded machine.
const WAIT: Duration = Duration::from_secs(10);

fn tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    // FSEvents reports canonical paths (/private/var/… for /var/…).
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn watch(path: &Path, recursive: bool) -> (Watcher, mpsc::Receiver<WatchBatch>) {
    let (tx, rx) = mpsc::channel();
    let w = Watcher::new(path, recursive, DEBOUNCE, move |batch| {
        let _ = tx.send(batch);
    })
    .unwrap();
    // Give FSEvents a moment to start its stream before the test touches files.
    std::thread::sleep(Duration::from_millis(300));
    (w, rx)
}

/// Collect batches until one mentions `want` (or time runs out).
fn wait_for(rx: &mpsc::Receiver<WatchBatch>, want: &Path) -> Vec<PathBuf> {
    let deadline = std::time::Instant::now() + WAIT;
    let mut seen = Vec::new();
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(batch) => {
                seen.extend(batch.paths);
                if seen.iter().any(|p| p == want) {
                    return seen;
                }
            }
            Err(_) => break,
        }
    }
    panic!("no event for {} (saw {seen:?})", want.display());
}

#[test]
fn creating_a_file_reports_its_path() {
    let (_d, dir) = tempdir();
    let (_w, rx) = watch(&dir, true);
    let file = dir.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    wait_for(&rx, &file);
}

#[test]
fn recursive_watch_sees_nested_changes_and_renames() {
    let (_d, dir) = tempdir();
    std::fs::create_dir_all(dir.join("src/deep")).unwrap();
    let (_w, rx) = watch(&dir, true);
    let nested = dir.join("src/deep/lib.rs");
    std::fs::write(&nested, "fn main() {}").unwrap();
    wait_for(&rx, &nested);
    let renamed = dir.join("src/deep/main.rs");
    std::fs::rename(&nested, &renamed).unwrap();
    wait_for(&rx, &renamed);
}

#[test]
fn bursts_are_debounced_into_deduplicated_batches() {
    let (_d, dir) = tempdir();
    let (_w, rx) = watch(&dir, true);
    let file = dir.join("burst.txt");
    for i in 0..20 {
        std::fs::write(&file, i.to_string()).unwrap();
    }
    let seen = wait_for(&rx, &file);
    let count = seen.iter().filter(|p| **p == file).count();
    assert_eq!(count, 1, "one entry per path per batch: {seen:?}");
}

#[test]
fn non_recursive_watch_ignores_subdirectories() {
    let (_d, dir) = tempdir();
    std::fs::create_dir(dir.join("sub")).unwrap();
    let (_w, rx) = watch(&dir, false);
    std::fs::write(dir.join("sub/inner.txt"), "x").unwrap();
    let top = dir.join("top.txt");
    std::fs::write(&top, "x").unwrap();
    let mut seen = wait_for(&rx, &top);
    // A nested event could arrive in a later batch: keep listening for a while.
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        if let Ok(batch) = rx.recv_timeout(left) {
            seen.extend(batch.paths);
        }
    }
    assert!(
        !seen.iter().any(|p| p.ends_with("sub/inner.txt")),
        "nested change leaked: {seen:?}"
    );
}

#[test]
fn a_watch_through_a_symlink_reports_paths_under_the_given_folder() {
    // FSEvents reports canonical paths; the watch is asked for through a symlink (like
    // /tmp → /private/tmp or a symlinked project folder).
    let (_d, dir) = tempdir();
    std::fs::create_dir_all(dir.join("real/sub")).unwrap();
    let link = dir.join("link");
    std::os::unix::fs::symlink(dir.join("real"), &link).unwrap();
    for recursive in [false, true] {
        let (_w, rx) = watch(&link, recursive);
        let top = link.join(format!("top-{recursive}.txt"));
        std::fs::write(&top, "x").unwrap();
        wait_for(&rx, &top);
        if recursive {
            let nested = link.join("sub/inner.txt");
            std::fs::write(&nested, "x").unwrap();
            wait_for(&rx, &nested);
        }
    }
}

#[test]
fn a_dropped_watcher_goes_quiet() {
    let (_d, dir) = tempdir();
    let (w, rx) = watch(&dir, true);
    drop(w);
    std::fs::write(dir.join("late.txt"), "x").unwrap();
    // The debounce thread ends with the watcher, so the channel disconnects.
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {
                assert!(std::time::Instant::now() < deadline, "still delivering");
            }
        }
    }
}

#[test]
fn watching_a_missing_directory_is_an_error() {
    let (_d, dir) = tempdir();
    let missing = dir.join("nope");
    assert!(Watcher::new(&missing, true, DEBOUNCE, |_| {}).is_err());
}
