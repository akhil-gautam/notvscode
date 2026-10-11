use nv_fs::{
    CHUNK_SIZE, EolCounts, FileMeta, FsError, LoadState, ReadOptions, decode_reader, load,
    normalize_line_endings, save, save_checked_unless,
};
use nv_text::{Buffer, LineEnding, Rope, SelRange, Selections, UndoGroup};
use std::{
    fs,
    io::Read,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
};

/// A reader that returns at most `step` bytes per call, to split sequences across reads.
struct Trickle<'a> {
    data: &'a [u8],
    step: usize,
}
impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.step.min(buf.len()).min(self.data.len());
        buf[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

/// The text, the encoding id and whether some bytes were not valid in it.
fn decode(bytes: &[u8], step: usize) -> (String, &'static str, bool) {
    let read = decode_reader(
        Trickle { data: bytes, step },
        bytes.len() as u64,
        &ReadOptions::default(),
        &mut |_| {},
    )
    .unwrap();
    (read.rope.to_string(), read.encoding, read.replacements > 0)
}

#[test]
fn utf8_split_across_reads_is_reassembled() {
    let text = "aé😀\r\nb€";
    for step in 1..=4 {
        assert_eq!(
            decode(text.as_bytes(), step),
            (text.to_string(), "utf8", false),
            "step {step}"
        );
    }
}

#[test]
fn bom_is_stripped_and_reported_even_when_split() {
    let bytes = [&[0xEF, 0xBB, 0xBF][..], "hi".as_bytes()].concat();
    for step in 1..=3 {
        assert_eq!(decode(&bytes, step), ("hi".to_string(), "utf8bom", false));
    }
    assert_eq!(
        decode(&[0xEF, 0xBB], 1),
        ("\u{FFFD}".to_string(), "utf8", true)
    );
}

#[test]
fn invalid_utf8_is_lossy_and_unknown() {
    assert_eq!(
        decode(b"a\xFFb", 2),
        ("a\u{FFFD}b".to_string(), "utf8", true)
    );
    assert_eq!(
        decode(b"a\xE2\x82", 8),
        ("a\u{FFFD}".to_string(), "utf8", true),
        "truncated at EOF"
    );
    assert_eq!(decode(b"", 8), (String::new(), "utf8", false));
}

#[test]
fn progress_is_monotone_and_ends_at_total() {
    let data = vec![b'x'; CHUNK_SIZE * 3 + 7];
    let mut seen = Vec::new();
    decode_reader(
        &data[..],
        data.len() as u64,
        &ReadOptions::default(),
        &mut |s| {
            if let LoadState::Loading {
                bytes_done,
                bytes_total,
            } = s
            {
                seen.push((bytes_done, bytes_total));
            }
        },
    )
    .unwrap();
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0));
    assert_eq!(seen.last().unwrap().0, data.len() as u64);
}

#[test]
fn load_detects_line_ending_and_marks_non_utf8_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let crlf = dir.path().join("crlf.txt");
    fs::write(&crlf, "a\r\nb\r\n").unwrap();
    let l = load(&crlf).unwrap();
    assert_eq!(l.meta.line_ending, LineEnding::CrLf);
    assert_eq!(l.meta.encoding, "utf8");
    assert!(!l.meta.read_only);
    assert_eq!(l.rope.to_string(), "a\r\nb\r\n");

    let latin1 = dir.path().join("latin1.txt");
    fs::write(&latin1, b"caf\xE9").unwrap();
    let l = load(&latin1).unwrap();
    assert!(l.meta.read_only);
    assert_eq!(l.meta.encoding, "utf8");
    assert_eq!(l.meta.replacements, 1);
}

#[test]
fn missing_file_is_an_io_error_naming_the_path() {
    let err = load(std::path::Path::new("/definitely/not/here.rs")).unwrap_err();
    assert!(matches!(err, FsError::Io { .. }));
    assert!(err.to_string().contains("/definitely/not/here.rs"));
}

#[test]
fn save_round_trips_bom_and_crlf_and_keeps_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.txt");
    fs::write(&path, [&[0xEF, 0xBB, 0xBF][..], b"x\r\ny"].concat()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let l = load(&path).unwrap();
    assert_eq!(l.meta.encoding, "utf8bom");
    let edited = Rope::from_str("x\r\ny\r\nz");
    save(&path, &edited, &l.meta).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        [&[0xEF, 0xBB, 0xBF][..], b"x\r\ny\r\nz"].concat()
    );
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let leftovers = fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(leftovers, 1, "no temp file left behind");
}

#[test]
fn save_refuses_read_only_and_writes_through_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.txt");
    let link = dir.path().join("link.txt");
    fs::write(&real, "old").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let meta = FileMeta::new_utf8(LineEnding::Lf);
    save(&link, &Rope::from_str("new"), &meta).unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&real).unwrap(), "new");

    let ro = FileMeta {
        read_only: true,
        ..meta
    };
    assert!(matches!(
        save(&real, &Rope::from_str("x"), &ro),
        Err(FsError::ReadOnly(_))
    ));
    assert_eq!(fs::read_to_string(&real).unwrap(), "new");
}

#[test]
fn save_creates_a_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.rs");
    save(
        &path,
        &Rope::from_str("fn main() {}\n"),
        &FileMeta::new_utf8(LineEnding::Lf),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "fn main() {}\n");
    // A new file gets 0666 & ~umask like any file the user creates, not the temp file's 0600.
    let reference = dir.path().join("reference");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(&reference)
        .unwrap();
    let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), mode(&reference));
}

#[test]
fn save_writes_in_place_when_the_directory_is_not_writable() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("locked");
    fs::create_dir(&sub).unwrap();
    let path = sub.join("f.txt");
    fs::write(&path, "old").unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
    let result = save(
        &path,
        &Rope::from_str("new"),
        &FileMeta::new_utf8(LineEnding::Lf),
    );
    let content = fs::read_to_string(&path).unwrap();
    let entries = fs::read_dir(&sub).unwrap().count();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    result.unwrap();
    assert_eq!(content, "new");
    assert_eq!(entries, 1);

    // A new file in that directory cannot be created either way.
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
    let result = save(
        &sub.join("new.txt"),
        &Rope::from_str("x"),
        &FileMeta::new_utf8(LineEnding::Lf),
    );
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(FsError::Io { .. })));
}

#[test]
fn a_save_whose_file_was_renamed_during_the_write_puts_nothing_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let moved = dir.path().join("b.txt");
    fs::write(&path, "old").unwrap();
    let meta = FileMeta::new_utf8(LineEnding::Lf);
    // The rename lands after the temp file is written, with no flag set: the identity check
    // alone must notice that the path no longer names the file the save started from.
    let result = save_checked_unless(&path, &Rope::from_str("new"), &meta, None, false, &|| {
        fs::rename(&path, &moved).unwrap();
        false
    });
    assert!(matches!(result, Err(FsError::Abandoned(_))));
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(&moved).unwrap(), "old");
    let names = fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(names, 1);
}

#[test]
fn a_save_whose_path_now_names_another_file_does_not_overwrite_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let other = dir.path().join("other.txt");
    fs::write(&path, "old").unwrap();
    fs::write(&other, "stranger").unwrap();
    let meta = FileMeta::new_utf8(LineEnding::Lf);
    let result = save_checked_unless(&path, &Rope::from_str("new"), &meta, None, false, &|| {
        fs::rename(&other, &path).unwrap();
        false
    });
    assert!(matches!(result, Err(FsError::Abandoned(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), "stranger");
}

#[test]
fn the_in_place_fallback_honours_abandon_and_leaves_the_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("locked");
    fs::create_dir(&sub).unwrap();
    let path = sub.join("f.txt");
    fs::write(&path, "old").unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
    let meta = FileMeta::new_utf8(LineEnding::Lf);
    let result = save_checked_unless(&path, &Rope::from_str("new"), &meta, None, false, &|| true);
    let content = fs::read_to_string(&path).unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(FsError::Abandoned(_))));
    assert_eq!(content, "old");
}

#[test]
fn load_across_real_chunk_boundaries_keeps_split_crlf_and_multibyte_chars() {
    let mut v: Vec<u8> = Vec::new();
    let pad_to = |v: &mut Vec<u8>, n: usize| v.resize(n, b'a');
    for _ in 0..50 {
        v.extend_from_slice(b"line\r\n");
    }
    v.extend_from_slice(b"lone lf\n"); // mixed: the file is normalized to CRLF
    pad_to(&mut v, CHUNK_SIZE - 1);
    v.extend_from_slice(b"\r\n"); // CRLF split across the first read boundary
    pad_to(&mut v, 2 * CHUNK_SIZE - 1);
    v.extend_from_slice("é".as_bytes()); // 2-byte char split across the second
    pad_to(&mut v, 3 * CHUNK_SIZE - 2);
    v.extend_from_slice("😀".as_bytes()); // 4-byte char split across the third
    v.extend_from_slice(b"\nend\r\n");
    let text = String::from_utf8(v.clone()).unwrap();
    let expected = text.replace("\r\n", "\n").replace('\n', "\r\n");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.txt");
    fs::write(&path, &v).unwrap();
    let l = load(&path).unwrap();
    assert_eq!(l.meta.encoding, "utf8");
    assert_eq!(l.meta.line_ending, LineEnding::CrLf);
    assert!(l.meta.eol_normalized);
    assert_eq!(l.meta.len_bytes, v.len() as u64);
    assert_eq!(l.rope.to_string(), expected);
    assert_eq!(
        EolCounts::of(&l.rope),
        EolCounts {
            crlf: 54,
            cr: 0,
            lf: 0
        }
    );

    // Already-uniform text decoded across the same boundaries is kept as is.
    let read = decode_reader(
        expected.as_bytes(),
        expected.len() as u64,
        &ReadOptions::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(read.encoding, "utf8");
    let (rope, eol, changed) = normalize_line_endings(read.rope);
    assert_eq!((eol, changed), (LineEnding::CrLf, false));
    assert_eq!(rope.to_string(), expected);
}

#[test]
fn mixed_line_endings_normalize_to_the_dominant_one() {
    let norm = |s: &str| {
        let (rope, eol, changed) = normalize_line_endings(Rope::from_str(s));
        (rope.to_string(), eol, changed)
    };
    assert_eq!(norm("a\nb\nc"), ("a\nb\nc".into(), LineEnding::Lf, false));
    assert_eq!(
        norm("a\r\nb\r\n"),
        ("a\r\nb\r\n".into(), LineEnding::CrLf, false)
    );
    assert_eq!(norm(""), ("".into(), LineEnding::Lf, false));
    assert_eq!(
        norm("a\rb\nc\n"),
        ("a\nb\nc\n".into(), LineEnding::Lf, true)
    );
    assert_eq!(
        norm("a\r\nb\r\nc\n"),
        ("a\r\nb\r\nc\r\n".into(), LineEnding::CrLf, true)
    );
    // Lone CR is never kept: CR-only files become CRLF, as in VS Code.
    assert_eq!(
        norm("a\rb\r"),
        ("a\r\nb\r\n".into(), LineEnding::CrLf, true)
    );
    // A tie goes to LF.
    assert_eq!(norm("a\r\nb\n"), ("a\nb\n".into(), LineEnding::Lf, true));
    assert_eq!(
        EolCounts::of(&Rope::from_str("é\r\n\r\r\n\n")),
        EolCounts {
            crlf: 2,
            cr: 1,
            lf: 1
        }
    );
}

#[test]
fn loading_a_mixed_file_normalizes_so_enter_makes_a_real_line_break() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.txt");
    fs::write(&path, "one\rtwo\nthree\n").unwrap();
    let l = load(&path).unwrap();
    assert_eq!(l.rope.to_string(), "one\ntwo\nthree\n");
    assert_eq!(l.meta.line_ending, LineEnding::Lf);
    assert!(l.meta.eol_normalized);

    // Without normalization, "\n" typed right after the lone "\r" would pair up with it
    // into one "\r\n" break and Enter would appear to do nothing.
    for at in [3, 4] {
        let mut b = Buffer::from_rope(l.rope.clone());
        let lines = b.rope().len_lines();
        let cursor = Selections::single(SelRange::cursor(at));
        b.edit(&[(at..at, "\n")], &cursor, UndoGroup::Break)
            .unwrap();
        assert_eq!(b.rope().len_lines(), lines + 1, "Enter at {at}");
    }

    let plain = dir.path().join("plain.txt");
    fs::write(&plain, "a\nb\n").unwrap();
    assert!(!load(&plain).unwrap().meta.eol_normalized);
}

#[test]
fn a_file_that_is_not_a_regular_file_is_an_error_not_a_wait() {
    // Opening a FIFO for reading blocks until a writer comes, so a load of one would never
    // finish. A directory is an error in VS Code too (`validateReadFile`).
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let (tx, rx) = std::sync::mpsc::channel();
    let path = fifo.clone();
    std::thread::spawn(move || tx.send(load(&path).map(|_| ())).unwrap());
    let result = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the load of a FIFO returns");
    let Err(FsError::Io { path, source }) = result else {
        panic!("a FIFO loads: {result:?}")
    };
    assert_eq!(path, fifo);
    assert_eq!(source.kind(), std::io::ErrorKind::InvalidInput);
    // VS Code's disk provider wording (`fileNotRegular`).
    assert_eq!(source.to_string(), "File is not a regular file");

    let Err(FsError::Io { source, .. }) = load(dir.path()) else {
        panic!("a directory loads")
    };
    assert_eq!(source.kind(), std::io::ErrorKind::IsADirectory);
    assert_eq!(source.to_string(), "File is a directory");
}

/// A save that names the stamp it expects refuses to replace a file that changed since
/// (VS Code's `FILE_MODIFIED_SINCE`), and records the stamp of what it wrote.
#[test]
fn a_checked_save_refuses_a_file_that_changed_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "one").unwrap();
    let loaded = nv_fs::load(&path).unwrap();
    let stamp = loaded.stamp.expect("a loaded file has a stamp");
    assert_eq!(Some(stamp), nv_fs::stamp(&path));
    let rope = nv_text::Rope::from_str("mine");
    // Unchanged on disk: it writes, and the new stamp is the file's.
    let written = nv_fs::save_checked(&path, &rope, &loaded.meta, Some(stamp)).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    assert_eq!(written, nv_fs::stamp(&path));
    // Someone else wrote it meanwhile: refused, nothing is lost.
    std::fs::write(&path, "theirs, and longer").unwrap();
    let err = nv_fs::save_checked(&path, &rope, &loaded.meta, written).unwrap_err();
    assert!(matches!(err, nv_fs::FsError::Stale(_)), "{err}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "theirs, and longer"
    );
    // Without an expectation (Overwrite, Save As to a new name) it writes.
    nv_fs::save_checked(&path, &rope, &loaded.meta, None).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    // A file deleted meanwhile is simply written again.
    let stamp = nv_fs::stamp(&path);
    std::fs::remove_file(&path).unwrap();
    nv_fs::save_checked(&path, &rope, &loaded.meta, stamp).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
}

#[test]
fn write_atomic_refuses_a_file_this_user_may_not_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("theirs.txt");
    fs::write(&file, "old\n").expect("write");
    // Others may write it, its owner (this user) may not: the directory would let a rename
    // replace it all the same.
    fs::set_permissions(&file, fs::Permissions::from_mode(0o466)).expect("chmod");
    let err = nv_fs::write_atomic(&file, b"new\n").expect_err("refused");
    assert!(
        matches!(&err, FsError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied),
        "{err:?}"
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("chmod");
    assert_eq!(fs::read_to_string(&file).expect("read"), "old\n");
}

/// A save does not get round a read-only file by renaming over it: replacing a file in Search
/// goes through `save`, and the file system would refuse writing it in place.
#[test]
fn save_refuses_a_file_this_user_may_not_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("locked.txt");
    fs::write(&file, "old\n").expect("write");
    let rope = Rope::from_str("new\n");
    let meta = FileMeta::new_utf8(LineEnding::Lf);
    for mode in [0o444, 0o466] {
        fs::set_permissions(&file, fs::Permissions::from_mode(mode)).expect("chmod");
        for err in [
            save(&file, &rope, &meta).expect_err("refused"),
            nv_fs::save_checked(&file, &rope, &meta, nv_fs::stamp(&file)).expect_err("refused"),
        ] {
            assert!(
                matches!(&err, FsError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied),
                "{mode:o}: {err:?}"
            );
        }
        assert_eq!(fs::read_to_string(&file).expect("read"), "old\n");
    }
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("chmod");
    save(&file, &rope, &meta).expect("writable again");
    assert_eq!(fs::read_to_string(&file).expect("read"), "new\n");
}

/// An Overwrite whose text cannot be written in the encoding is refused before the file is
/// unlocked: its mode is what it was.
#[test]
fn a_refused_overwrite_does_not_change_the_files_mode() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("locked.txt");
    fs::write(&file, "old\n").expect("write");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).expect("chmod");
    let mut meta = FileMeta::new_utf8(LineEnding::Lf);
    meta.encoding = "windows1252";
    let err = save_checked_unless(
        &file,
        &Rope::from_str("\u{65E5}\n"),
        &meta,
        None,
        true,
        &|| false,
    )
    .expect_err("refused");
    assert!(matches!(err, FsError::Unencodable { .. }), "{err:?}");
    let mode = fs::metadata(&file).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o444, "the file was not made writable");
    assert_eq!(fs::read_to_string(&file).expect("read"), "old\n");
    // Text that fits goes through, unlocking the file.
    save_checked_unless(
        &file,
        &Rope::from_str("caf\u{E9}\n"),
        &meta,
        None,
        true,
        &|| false,
    )
    .expect("saved");
    assert_eq!(fs::read(&file).expect("read"), b"caf\xE9\n");
}

#[test]
fn clean_path_resolves_dots_lexically() {
    use nv_fs::clean_path;
    use std::path::Path;
    let c = |p: &str| clean_path(Path::new(p));
    assert_eq!(c("/a/b/../c"), Path::new("/a/c"));
    assert_eq!(c("/a/./b//c/"), Path::new("/a/b/c"));
    assert_eq!(c("/a/b/../../.."), Path::new("/"), "never above the root");
    assert_eq!(c("/.."), Path::new("/"));
    assert_eq!(c("/ws/../u/x.rs"), Path::new("/u/x.rs"));
    // A relative path keeps the `..` it cannot resolve.
    assert_eq!(c("a/../../b"), Path::new("../b"));
    assert_eq!(c("./a"), Path::new("a"));
}
