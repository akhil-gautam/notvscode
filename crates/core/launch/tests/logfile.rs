//! The rolling log file (plan 7E Task 2, pre-audit T2-01..T2-04).
use nv_launch::logfile::{LOG_FILE, RollingFile, line_prefix_is_vscode_pattern, subscriber};
use std::{fs, io::Write, path::Path};

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap_or_default()
}

#[test]
fn open_creates_dir_and_appends() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("x/y");
    let mut f = RollingFile::open(&dir, 1000, 3).unwrap();
    f.write_all(b"one\n").unwrap();
    f.write_all(b"two\n").unwrap();
    f.flush().unwrap();
    drop(f);
    assert_eq!(read(&dir, LOG_FILE), "one\ntwo\n");
    let mut f = RollingFile::open(&dir, 1000, 3).unwrap();
    f.write_all(b"three\n").unwrap();
    assert_eq!(
        read(&dir, LOG_FILE),
        "one\ntwo\nthree\n",
        "reopening appends"
    );
}

#[test]
fn rotates_before_exceeding_max() {
    let tmp = tempfile::tempdir().unwrap();
    let mut f = RollingFile::open(tmp.path(), 100, 3).unwrap();
    let a = "a".repeat(60);
    let b = "b".repeat(60);
    f.write_all(a.as_bytes()).unwrap();
    f.write_all(b.as_bytes()).unwrap();
    assert_eq!(read(tmp.path(), &format!("{LOG_FILE}.1")), a);
    assert_eq!(read(tmp.path(), LOG_FILE), b);
}

/// T2-02: the count starts at the size the file already has, so the log does not grow past
/// the limit across launches.
#[test]
fn reopen_counts_the_existing_size() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join(LOG_FILE), "x".repeat(90)).unwrap();
    let mut f = RollingFile::open(tmp.path(), 100, 3).unwrap();
    f.write_all(&[b'y'; 20]).unwrap();
    assert_eq!(read(tmp.path(), &format!("{LOG_FILE}.1")), "x".repeat(90));
    assert_eq!(read(tmp.path(), LOG_FILE), "y".repeat(20));
}

#[test]
fn keeps_only_keep_rotated_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mut f = RollingFile::open(tmp.path(), 10, 3).unwrap();
    // Seven writes of 10 bytes: six rotations.
    for i in 0..7u8 {
        f.write_all(&[b'0' + i; 10]).unwrap();
    }
    for n in 1..=3 {
        assert!(
            tmp.path().join(format!("{LOG_FILE}.{n}")).exists(),
            ".{n} exists"
        );
    }
    assert!(!tmp.path().join(format!("{LOG_FILE}.4")).exists());
    assert_eq!(read(tmp.path(), LOG_FILE), "6".repeat(10));
    assert_eq!(read(tmp.path(), &format!("{LOG_FILE}.1")), "5".repeat(10));
    assert_eq!(
        read(tmp.path(), &format!("{LOG_FILE}.3")),
        "3".repeat(10),
        ".3 holds the oldest surviving content"
    );
}

#[test]
fn an_oversize_single_write_is_not_split() {
    let tmp = tempfile::tempdir().unwrap();
    let mut f = RollingFile::open(tmp.path(), 10, 3).unwrap();
    f.write_all(&[b'z'; 25]).unwrap();
    assert_eq!(read(tmp.path(), LOG_FILE), "z".repeat(25));
    assert!(!tmp.path().join(format!("{LOG_FILE}.1")).exists());
}

#[test]
fn unwritable_dir_is_an_error_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("plain");
    fs::write(&file, "x").unwrap();
    assert!(RollingFile::open(&file, 100, 3).is_err());
}

/// T2-03: two writers on one directory (a second process that rotates) lose no line.
#[test]
fn two_writers_on_one_dir_lose_no_line() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = RollingFile::open(tmp.path(), 100, 50).unwrap();
    let mut b = RollingFile::open(tmp.path(), 100, 50).unwrap();
    let mut written = Vec::new();
    for i in 0..40 {
        let line = format!("line {i:03} {}\n", "-".repeat(17));
        let w = if i % 2 == 0 { &mut a } else { &mut b };
        w.write_all(line.as_bytes()).unwrap();
        written.push(line);
    }
    let mut all = String::new();
    for entry in fs::read_dir(tmp.path()).unwrap() {
        all.push_str(&fs::read_to_string(entry.unwrap().path()).unwrap());
    }
    for line in &written {
        assert_eq!(all.matches(line.as_str()).count(), 1, "{line:?} once");
    }
    // Neither writer kept appending to a file the other rotated away: oldest to newest, the
    // files hold the lines in the order they were written.
    let rotated = fs::read_dir(tmp.path()).unwrap().count() - 1;
    let mut in_order = String::new();
    for n in (1..=rotated).rev() {
        in_order.push_str(&read(tmp.path(), &format!("{LOG_FILE}.{n}")));
    }
    in_order.push_str(&read(tmp.path(), LOG_FILE));
    assert_eq!(in_order, written.concat());
    assert!(read(tmp.path(), LOG_FILE).len() <= 100);
}

#[test]
fn subscriber_writes_events_in_vscodes_line_pattern() {
    let tmp = tempfile::tempdir().unwrap();
    let sub = subscriber(tmp.path(), "info").unwrap();
    tracing::subscriber::with_default(sub, || {
        tracing::info!("hello");
        tracing::warn!("careful");
        tracing::debug!("hidden");
    });
    let text = read(tmp.path(), LOG_FILE);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(line_prefix_is_vscode_pattern(lines[0]), "{text}");
    assert!(lines[0].ends_with(" [info] hello"), "{text}");
    assert!(lines[1].ends_with(" [warning] careful"), "{text}");
    assert!(!text.contains('\u{1b}'), "no ANSI in the file: {text:?}");

    let tmp = tempfile::tempdir().unwrap();
    let sub = subscriber(tmp.path(), "debug").unwrap();
    tracing::subscriber::with_default(sub, || tracing::debug!(n = 3, "shown"));
    let text = read(tmp.path(), LOG_FILE);
    assert!(text.trim_end().ends_with(" [debug] shown n=3"), "{text}");
}

#[test]
fn the_pattern_check_matches_vscodes_lines() {
    assert!(line_prefix_is_vscode_pattern(
        "2026-10-02 14:15:00.123 [info] x"
    ));
    assert!(!line_prefix_is_vscode_pattern(
        "2026-10-02T14:15:00Z INFO x"
    ));
    assert!(!line_prefix_is_vscode_pattern(
        "2026-10-02 14:15:00 [info] x"
    ));
}
