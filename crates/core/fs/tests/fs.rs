use nv_fs::{
    CHUNK_SIZE, Encoding, EolCounts, FileMeta, FsError, LoadState, decode_reader, load,
    normalize_line_endings, save,
};
use nv_text::{Buffer, LineEnding, Rope, SelRange, Selections, UndoGroup};
use std::{fs, io::Read, os::unix::fs::PermissionsExt};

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

fn decode(bytes: &[u8], step: usize) -> (String, Encoding) {
    let (rope, enc) = decode_reader(
        Trickle { data: bytes, step },
        bytes.len() as u64,
        &mut |_| {},
    )
    .unwrap();
    (rope.to_string(), enc)
}

#[test]
fn utf8_split_across_reads_is_reassembled() {
    let text = "aé😀\r\nb€";
    for step in 1..=4 {
        assert_eq!(
            decode(text.as_bytes(), step),
            (text.to_string(), Encoding::Utf8),
            "step {step}"
        );
    }
}

#[test]
fn bom_is_stripped_and_reported_even_when_split() {
    let bytes = [&[0xEF, 0xBB, 0xBF][..], "hi".as_bytes()].concat();
    for step in 1..=3 {
        assert_eq!(decode(&bytes, step), ("hi".to_string(), Encoding::Utf8Bom));
    }
    assert_eq!(
        decode(&[0xEF, 0xBB], 1),
        ("\u{FFFD}".to_string(), Encoding::Unknown)
    );
}

#[test]
fn invalid_utf8_is_lossy_and_unknown() {
    assert_eq!(
        decode(b"a\xFFb", 2),
        ("a\u{FFFD}b".to_string(), Encoding::Unknown)
    );
    assert_eq!(
        decode(b"a\xE2\x82", 8),
        ("a\u{FFFD}".to_string(), Encoding::Unknown),
        "truncated at EOF"
    );
    assert_eq!(decode(b"", 8), (String::new(), Encoding::Utf8));
}

#[test]
fn progress_is_monotone_and_ends_at_total() {
    let data = vec![b'x'; CHUNK_SIZE * 3 + 7];
    let mut seen = Vec::new();
    decode_reader(&data[..], data.len() as u64, &mut |s| {
        if let LoadState::Loading {
            bytes_done,
            bytes_total,
        } = s
        {
            seen.push((bytes_done, bytes_total));
        }
    })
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
    assert_eq!(l.meta.encoding, Encoding::Utf8);
    assert!(!l.meta.read_only);
    assert_eq!(l.rope.to_string(), "a\r\nb\r\n");

    let latin1 = dir.path().join("latin1.txt");
    fs::write(&latin1, b"caf\xE9").unwrap();
    let l = load(&latin1).unwrap();
    assert!(l.meta.read_only);
    assert_eq!(l.meta.encoding, Encoding::Unknown);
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
    assert_eq!(l.meta.encoding, Encoding::Utf8Bom);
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
