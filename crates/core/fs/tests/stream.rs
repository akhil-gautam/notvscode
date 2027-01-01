//! Tests for `nv_fs::stream`: streamed open must agree with `load` and VS Code's whole-file
//! line-ending rule, honour `ReadOptions`, apply back-pressure and cancel promptly.

use nv_editor::{Editor, EditorOptions};
use nv_fs::stream::{
    CHUNK, FIRST_WINDOW, STREAM_THRESHOLD, StreamPauseHandle, StreamTail, TailEnd, TailPoll,
    load_streaming, load_streaming_with_pause,
};
use nv_fs::{EolCounts, FsError, Loaded, ReadOptions, SYNTAX_SIZE_LIMIT, load, load_with};
use nv_text::{Buffer, LineEnding, Rope};
use std::{
    fs,
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

/// Longer than what the reader reads at once.
const LONG: usize = 4 * CHUNK;

fn line_filler(line: &str, target: usize) -> String {
    let mut out = String::with_capacity(target + line.len());
    while out.len() < target {
        out.push_str(line);
    }
    out
}

fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut f = fs::File::create(&path).unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
    path
}

/// Reads to the end, returning the text after `head` and the terminal `TailEnd` (panics on
/// `Failed` or on exceeding the deadline). Every batch starts with the one before it, and all
/// but the last end after a line break.
fn drain_ok(head: &Loaded, tail: &mut StreamTail) -> (String, TailEnd) {
    let mut text = text_of(head);
    let head = text.len();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "timed out draining stream");
        match tail.try_next() {
            TailPoll::Batch(rope) => {
                assert!(text.ends_with(['\r', '\n']), "half a line was shown");
                let longer = rope.to_string();
                assert!(longer.starts_with(&text), "the text only grows");
                text = longer;
            }
            TailPoll::Pending => std::thread::sleep(Duration::from_millis(1)),
            TailPoll::Done(end) => return (text.split_off(head), end),
            TailPoll::Failed(e) => panic!("stream failed: {e}"),
        }
    }
}

fn text_of(l: &Loaded) -> String {
    l.rope.to_string()
}

#[test]
fn stream_threshold_is_twenty_mib() {
    assert_eq!(STREAM_THRESHOLD, 20 * 1024 * 1024);
}

#[test]
fn stream_equals_full_load() {
    let dir = tempfile::tempdir().unwrap();
    // 12 MiB so tail has multiple 4 MiB batches; windows shorter than first_window.
    let body = line_filler("fn main() { let x = 1; }\n", 12 * 1024 * 1024);
    let path = write_file(dir.path(), "big.rs", body.as_bytes());
    let full = load(&path).unwrap();

    let s = load_streaming(&path, &ReadOptions::default(), FIRST_WINDOW).unwrap();
    let mut tail = s.tail.expect("a 12 MiB file streams with a tail");
    let head_len_bytes = s.head.meta.len_bytes;
    let head_stamp = s.head.stamp;
    assert!(
        s.head.rope.to_string().ends_with('\n'),
        "head cut after a line break"
    );
    assert_eq!(head_len_bytes, full.meta.len_bytes);
    let head_meta = s.head.meta.clone();
    let head_text = text_of(&s.head);
    let (rest, end) = drain_ok(&s.head, &mut tail);

    assert_eq!(format!("{head_text}{rest}"), text_of(&full));
    assert_eq!(head_meta.encoding, full.meta.encoding);
    assert_eq!(head_meta.len_bytes, full.meta.len_bytes);
    assert_eq!(head_meta.syntax_disabled, full.meta.syntax_disabled);
    assert_eq!(head_meta.line_ending, full.meta.line_ending);
    assert_eq!(end.meta, full.meta);
    assert_eq!(end.line_ending, full.meta.line_ending);
    assert_eq!(end.eol_counts.dominant(), full.meta.line_ending);
    assert_eq!(end.eol_normalized, full.meta.eol_normalized);
    assert_eq!(end.stamp, head_stamp);
    assert!(!end.stamp_changed);
}

fn count_breaks(text: &str) -> EolCounts {
    let mut c = EolCounts::default();
    let mut after_cr = false;
    for b in text.bytes() {
        match b {
            b'\n' if after_cr => {
                c.cr -= 1;
                c.crlf += 1;
            }
            b'\n' => c.lf += 1,
            b'\r' => c.cr += 1,
            _ => {}
        }
        after_cr = b == b'\r';
    }
    c
}

#[test]
fn stream_equals_full_load_mixed_endings_dominant_matches_head() {
    let dir = tempfile::tempdir().unwrap();
    let mut body = line_filler(
        "alpha line with enough characters to be realistic\n",
        2 * 1024 * 1024,
    );
    // Later mixed endings, but LF still dominates.
    body.push_str(&"beta\r\ngamma\n".repeat(300 * 1024));
    body.push_str(&"lone\r".repeat(40 * 1024));
    body.push_str(&"tail\n".repeat(400 * 1024));
    body.push_str("unterminated tail without newline");
    let expected_counts = count_breaks(&body);
    assert_eq!(expected_counts.dominant(), LineEnding::Lf);
    let path = write_file(dir.path(), "mixed.txt", body.as_bytes());
    let full = load(&path).unwrap();
    assert_eq!(full.meta.line_ending, LineEnding::Lf);

    let s = load_streaming(&path, &ReadOptions::default(), 256 * 1024).unwrap();
    let mut tail = s.tail.expect("multi-window file has a tail");
    let head_text = text_of(&s.head);
    let (rest, end) = drain_ok(&s.head, &mut tail);

    assert_eq!(format!("{head_text}{rest}"), text_of(&full));
    assert_eq!(end.line_ending, LineEnding::Lf);
    assert_eq!(end.meta, full.meta);
    assert!(end.eol_normalized);
    assert_eq!(end.eol_counts, expected_counts);
}

#[test]
fn stream_equals_full_load_with_crlf_at_every_boundary() {
    let dir = tempfile::tempdir().unwrap();
    for first_window in [5usize, 6, 7] {
        let path = write_file(dir.path(), "tiny_crlf.txt", "x\r\n".repeat(3000).as_bytes());
        let full = load(&path).unwrap();
        let s = load_streaming(&path, &ReadOptions::default(), first_window).unwrap();
        let head = text_of(&s.head);
        let rest = match s.tail {
            None => String::new(),
            Some(mut t) => drain_ok(&s.head, &mut t).0,
        };
        assert_eq!(
            format!("{head}{rest}"),
            text_of(&full),
            "window {first_window}"
        );
    }

    let big = "x\r\n".repeat(FIRST_WINDOW + 1024);
    let path = write_file(dir.path(), "edge_crlf.txt", big.as_bytes());
    let full = load(&path).unwrap();
    for first_window in [FIRST_WINDOW - 1, FIRST_WINDOW, FIRST_WINDOW + 1] {
        let s = load_streaming(&path, &ReadOptions::default(), first_window).unwrap();
        let head = text_of(&s.head);
        assert!(
            head.ends_with('\n'),
            "window {first_window} ends at a line break"
        );
        let rest = match s.tail {
            None => String::new(),
            Some(mut t) => drain_ok(&s.head, &mut t).0,
        };
        assert_eq!(
            format!("{head}{rest}"),
            text_of(&full),
            "window {first_window}"
        );
    }
}

#[test]
fn whole_file_counts_decide_line_ending_not_the_head() {
    let dir = tempfile::tempdir().unwrap();
    // Head window is pure LF; tail is overwhelmingly CRLF so the whole file's dominant is CRLF.
    let mut body = line_filler("head line endings lf only\n", 512 * 1024);
    body.push_str(&line_filler("tail line endings crlf\r\n", 8 * 1024 * 1024));
    let path = write_file(dir.path(), "crlf_majority.txt", body.as_bytes());
    let full = load(&path).unwrap();
    assert_eq!(full.meta.line_ending, LineEnding::CrLf);
    assert!(full.meta.eol_normalized);

    let s = load_streaming(&path, &ReadOptions::default(), 512 * 1024).unwrap();
    let mut tail = s.tail.expect("tail exists");
    let head_text = text_of(&s.head);
    let head_eol = s.head.meta.line_ending;
    assert_eq!(head_eol, LineEnding::Lf);
    let (rest, end) = drain_ok(&s.head, &mut tail);

    // The reader reports whole-file counts and the whole-file dominant ending.
    assert_eq!(end.eol_counts.dominant(), LineEnding::CrLf);
    assert_eq!(end.line_ending, LineEnding::CrLf);
    assert_eq!(end.meta.line_ending, full.meta.line_ending);
    assert_eq!(end.meta.eol_normalized, full.meta.eol_normalized);
    assert_eq!(end.meta.line_ending, full.meta.line_ending);
    assert_eq!(end.meta.encoding, full.meta.encoding);
    assert_eq!(end.meta.len_bytes, full.meta.len_bytes);
    assert_eq!(end.meta.syntax_disabled, full.meta.syntax_disabled);
    assert_eq!(end.meta.read_only, full.meta.read_only);
    // Batches carry head's ending until the shell reconciles; the shell's final document is load's.
    assert!(!head_text.is_empty());
    assert_eq!(
        format!("{head_text}{rest}").matches("\r\n").count(),
        0,
        "batches are normalised to the head's LF until the shell reconciles"
    );
}

#[test]
fn small_files_have_no_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "small.txt", b"hello\nworld\n");
    let s = load_streaming(&path, &ReadOptions::default(), FIRST_WINDOW).unwrap();
    assert!(s.tail.is_none());
    assert_eq!(text_of(&s.head), text_of(&load(&path).unwrap()));
    assert_eq!(s.head.meta, load(&path).unwrap().meta);
}

#[test]
fn a_utf8_bom_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let body = line_filler("bom line content here\n", 2 * 1024 * 1024);
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(body.as_bytes());
    let path = write_file(dir.path(), "bom.txt", &bytes);
    let s = load_streaming(&path, &ReadOptions::default(), 64 * 1024).unwrap();
    let mut tail = s.tail.expect("2 MiB file with 64 KiB window has a tail");
    assert_eq!(s.head.meta.encoding, "utf8bom");
    let (rest, end) = drain_ok(&s.head, &mut tail);
    let all = format!("{}{rest}", text_of(&s.head));
    assert!(!all.starts_with('\u{FEFF}'));
    assert_eq!(all, text_of(&load(&path).unwrap()));
    assert_eq!(end.meta.encoding, "utf8bom");
    assert_eq!(end.meta, load(&path).unwrap().meta);

    // Explicit utf8 over a BOM resolves to utf8bom (decode_reader rule).
    let opts = ReadOptions {
        explicit: Some("utf8"),
        ..ReadOptions::default()
    };
    let s = load_streaming(&path, &opts, 64 * 1024).unwrap();
    let mut tail = s.tail.expect("tail");
    let (rest, end) = drain_ok(&s.head, &mut tail);
    assert_eq!(end.meta.encoding, "utf8bom");
    assert_eq!(
        format!("{}{rest}", text_of(&s.head)),
        text_of(&load(&path).unwrap())
    );
}

#[test]
fn a_utf16_file_falls_back_to_load() {
    let dir = tempfile::tempdir().unwrap();
    let text = "fn main() {}\r\n".repeat(100_000);
    let mut bytes = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let path = write_file(dir.path(), "utf16.txt", &bytes);
    let full = load(&path).unwrap();
    assert_eq!(full.meta.encoding, "utf16le");
    let s = load_streaming(&path, &ReadOptions::default(), FIRST_WINDOW).unwrap();
    assert!(s.tail.is_none());
    assert_eq!(text_of(&s.head), text_of(&full));
    assert_eq!(s.head.meta, full.meta);
}

#[test]
fn configured_non_utf8_encoding_falls_back_even_with_ascii_head() {
    let dir = tempfile::tempdir().unwrap();
    // First window pure ASCII, later windows have 0xE9 bytes (é in windows1252).
    let mut bytes = line_filler("plain ascii line\n", 2 * 1024 * 1024).into_bytes();
    for _ in 0..50_000 {
        bytes.extend_from_slice(b"caf\xe9 line\r\n");
    }
    let path = write_file(dir.path(), "latin.txt", &bytes);
    let opts = ReadOptions {
        explicit: None,
        configured: "windows1252",
        auto_guess: false,
        candidates: &[],
    };
    let full = load_with(&path, &opts, &mut |_| {}).unwrap();
    assert_eq!(full.meta.encoding, "windows1252");
    assert_eq!(full.meta.replacements, 0);

    let s = load_streaming(&path, &opts, FIRST_WINDOW).unwrap();
    assert!(
        s.tail.is_none(),
        "configured windows1252 must never be streamed as UTF-8"
    );
    assert_eq!(s.head.meta.encoding, "windows1252");
    assert_eq!(text_of(&s.head), text_of(&full));
    assert_eq!(s.head.meta, full.meta);

    // Explicit Reopen with Encoding wins the same way.
    let opts2 = ReadOptions {
        explicit: Some("windows1252"),
        configured: "utf8",
        auto_guess: false,
        candidates: &[],
    };
    let full2 = load_with(&path, &opts2, &mut |_| {}).unwrap();
    let s2 = load_streaming(&path, &opts2, FIRST_WINDOW).unwrap();
    assert!(s2.tail.is_none());
    assert_eq!(s2.head.meta, full2.meta);
    assert_eq!(text_of(&s2.head), text_of(&full2));
}

#[test]
fn auto_guess_encoding_is_honoured() {
    let dir = tempfile::tempdir().unwrap();
    // Heavy cp1252 text (lots of accented bytes) so chardetng guesses windows1252.
    let mut bytes = Vec::new();
    for _ in 0..120_000 {
        bytes.extend_from_slice(b"caf\xe9 r\xe9sum\xe9 na\xefve \xe4\xf6\xfc \xe0\xe8\xec\n");
    }
    let path = write_file(dir.path(), "guess.txt", &bytes);
    let opts = ReadOptions {
        explicit: None,
        configured: "utf8",
        auto_guess: true,
        candidates: &[],
    };
    let full = load_with(&path, &opts, &mut |_| {}).unwrap();
    let s = load_streaming(&path, &opts, 64 * 1024).unwrap();
    assert_eq!(s.head.meta.encoding, full.meta.encoding);
    assert_eq!(text_of(&s.head), text_of(&full));
    assert_eq!(s.head.meta, full.meta);
}

/// `load` guesses from the first 64 KiB only: bytes past them must not change the answer.
#[test]
fn the_encoding_is_guessed_from_the_same_bytes_as_load() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = line_filler("plain ascii line\n", 100 * 1024).into_bytes();
    for _ in 0..200_000 {
        // Shift_JIS for "日本語のテキスト".
        bytes.extend_from_slice(
            b"\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x83\x65\x83\x4c\x83\x58\x83\x67\n",
        );
    }
    let path = write_file(dir.path(), "late_guess.txt", &bytes);
    let opts = ReadOptions {
        explicit: None,
        configured: "utf8",
        auto_guess: true,
        candidates: &[],
    };
    let full = load_with(&path, &opts, &mut |_| {}).unwrap();
    let s = load_streaming(&path, &opts, FIRST_WINDOW).unwrap();
    assert!(s.tail.is_none());
    assert_eq!(s.head.meta, full.meta);
    assert_eq!(text_of(&s.head), text_of(&full));
}

#[test]
fn a_tail_line_longer_than_a_batch_arrives_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut body = line_filler("short line\r\n", 200 * 1024);
    body.push_str(&"x".repeat(2 * LONG + 12_345));
    body.push_str("\r\n");
    body.push_str(&line_filler("after the long one\r\n", LONG + 777));
    body.push_str(&"y".repeat(LONG + 5));
    let path = write_file(dir.path(), "long_tail_line.txt", body.as_bytes());
    let full = load(&path).unwrap();
    let s = load_streaming(&path, &ReadOptions::default(), 64 * 1024).unwrap();
    let mut text = text_of(&s.head);
    let (rest, end) = drain_ok(&s.head, &mut s.tail.expect("tail"));
    text.push_str(&rest);
    assert!(text == text_of(&full), "streamed text differs from load");
    assert_eq!(end.meta, full.meta);
}

#[test]
fn invalid_utf8_late_fails_the_stream_with_an_offset() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = line_filler("valid utf8 line content\n", 2 * 1024 * 1024).into_bytes();
    let bad_offset = bytes.len();
    bytes.push(0xFF);
    bytes.extend_from_slice(b"more valid text after bad byte\n");
    let path = write_file(dir.path(), "bad_utf8.txt", &bytes);
    let s = load_streaming(&path, &ReadOptions::default(), 256 * 1024).unwrap();
    let mut tail = s.tail.expect("tail");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline);
        match tail.next_blocking() {
            TailPoll::Batch(_) => {}
            TailPoll::Pending => std::thread::sleep(Duration::from_millis(1)),
            TailPoll::Failed(e) => {
                assert!(
                    e.to_string().contains(&format!("byte {bad_offset}")),
                    "error names the byte offset {bad_offset}: {e}"
                );
                break;
            }
            TailPoll::Done(_) => panic!("invalid tail UTF-8 must fail, not finish cleanly"),
        }
    }

    // Truncated multi-byte sequence at EOF fails too (no lossy replacement in a stream).
    let mut bytes = line_filler("another valid utf8 line\n", 512 * 1024).into_bytes();
    let cut_offset = bytes.len();
    bytes.extend_from_slice(&[0xE2, 0x82]);
    let path2 = write_file(dir.path(), "bad_eof.txt", &bytes);
    let s = load_streaming(&path2, &ReadOptions::default(), 64 * 1024).unwrap();
    let mut tail = s.tail.expect("tail");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline);
        match tail.next_blocking() {
            TailPoll::Batch(_) => {}
            TailPoll::Pending => std::thread::sleep(Duration::from_millis(1)),
            TailPoll::Failed(e) => {
                assert!(e.to_string().contains(&format!("byte {cut_offset}")), "{e}");
                break;
            }
            TailPoll::Done(_) => panic!("truncated UTF-8 at EOF must fail"),
        }
    }
}

#[test]
fn a_line_longer_than_the_window_is_not_split() {
    let dir = tempfile::tempdir().unwrap();
    let line = "x".repeat(3 * 1024 * 1024);
    let path = write_file(dir.path(), "one_line.txt", line.as_bytes());
    let s = load_streaming(&path, &ReadOptions::default(), FIRST_WINDOW).unwrap();
    assert_eq!(text_of(&s.head), line);
    assert!(s.tail.is_none());

    // A long line followed by more lines: head grows to the first line break after the window.
    let mut multi = "a".repeat(1500 * 1024);
    multi.push('\n');
    multi.push_str(&line_filler("next line\n", 2 * 1024 * 1024));
    let path2 = write_file(dir.path(), "long_then_more.txt", multi.as_bytes());
    let full = load(&path2).unwrap();
    let s = load_streaming(&path2, &ReadOptions::default(), 1024 * 1024).unwrap();
    let mut head = text_of(&s.head);
    assert!(head.ends_with('\n') && head.len() >= 1500 * 1024);
    if let Some(mut t) = s.tail {
        let (rest, _) = drain_ok(&s.head, &mut t);
        head.push_str(&rest);
    }
    assert_eq!(head, text_of(&full));
}

#[test]
fn progress_reaches_the_total() {
    let dir = tempfile::tempdir().unwrap();
    let body = line_filler("progress line content\n", 10 * 1024 * 1024);
    let path = write_file(dir.path(), "progress.txt", body.as_bytes());
    let len = body.len() as u64;
    let s = load_streaming(&path, &ReadOptions::default(), 256 * 1024).unwrap();
    let mut tail = s.tail.expect("tail");
    assert_eq!(tail.progress().1, len);
    let (_, end) = drain_ok(&s.head, &mut tail);
    assert!(!end.stamp_changed);
    assert_eq!(tail.progress(), (len, len));
    assert!(tail.reader_finished());
}

/// The reader does not wait for the window: whoever looks late gets the whole text at once,
/// not the parts one by one.
#[test]
fn a_late_look_gets_the_newest_text() {
    let dir = tempfile::tempdir().unwrap();
    let body = line_filler("read ahead test line abcdefghijklm\n", 32 * 1024 * 1024);
    let path = write_file(dir.path(), "ahead.txt", body.as_bytes());
    let s = load_streaming(&path, &ReadOptions::default(), 256 * 1024).unwrap();
    let mut tail = s.tail.expect("tail");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !tail.reader_finished() {
        assert!(Instant::now() < deadline, "the reader waits for the window");
        std::thread::sleep(Duration::from_millis(1));
    }
    let TailPoll::Batch(whole) = tail.try_next() else {
        panic!("the text comes before the end");
    };
    assert!(whole.to_string() == body);
    assert!(matches!(tail.try_next(), TailPoll::Done(_)));
    assert!(matches!(tail.try_next(), TailPoll::Pending));
}

/// Every break and every character may fall between two reads.
#[test]
fn breaks_and_characters_split_between_reads_survive() {
    let dir = tempfile::tempdir().unwrap();
    for (name, piece) in [
        ("crlf", "ab\r\n"),
        ("wide", "\u{1F600}\r\n"),
        ("mixed", "é\r\n\r"),
    ] {
        for shift in 0..7 {
            let mut body = "x".repeat(shift);
            body.push_str(&line_filler(piece, 3 * CHUNK));
            let path = write_file(dir.path(), name, body.as_bytes());
            let full = load(&path).unwrap();
            let s = load_streaming(&path, &ReadOptions::default(), 64 * 1024).unwrap();
            let (rest, end) = drain_ok(&s.head, &mut s.tail.expect("tail"));
            assert!(
                format!("{}{rest}", text_of(&s.head)) == text_of(&full),
                "{name} moved by {shift}"
            );
            assert_eq!(end.meta, full.meta, "{name} moved by {shift}");
            assert_eq!(end.eol_counts.crlf, body.matches("\r\n").count());
        }
    }
}

#[test]
fn cancel_stops_the_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sparse200m.bin");
    {
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(&line_filler("sparse line\n", 1024 * 1024).into_bytes())
            .unwrap();
        f.set_len(200 * 1024 * 1024).unwrap();
        f.sync_all().unwrap();
    }
    let s = load_streaming(&path, &ReadOptions::default(), 128 * 1024).unwrap();
    let tail = s.tail.expect("tail");
    let start = Instant::now();
    tail.cancel();
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "cancel took too long"
    );

    // Plain drop (e.g. a closed tab) tells the thread to stop and returns at once.
    let s2 = load_streaming(&path, &ReadOptions::default(), 128 * 1024).unwrap();
    let tail2 = s2.tail.expect("tail");
    let start = Instant::now();
    drop(tail2);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "drop took too long"
    );
}

fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn truncation_while_streaming_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let body = line_filler("truncation target line content here\n", 24 * 1024 * 1024);
    let path = write_file(dir.path(), "trunc.txt", body.as_bytes());
    let gate = StreamPauseHandle::default();
    gate.pause_before_batch(0);
    let s = load_streaming_with_pause(&path, &ReadOptions::default(), 128 * 1024, gate.clone())
        .unwrap();
    let mut tail = s.tail.expect("tail");
    wait_until("stream paused before first tail batch", || gate.is_paused());

    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(4096)
        .unwrap();
    gate.resume();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(Instant::now() < deadline);
        match tail.next_blocking() {
            TailPoll::Batch(_) | TailPoll::Pending => {}
            TailPoll::Failed(_) => break,
            TailPoll::Done(end) => {
                assert!(end.stamp_changed, "truncated file reported stamp_changed");
                break;
            }
        }
    }
}

#[test]
fn vanishing_and_external_change_during_stream_never_panic() {
    let dir = tempfile::tempdir().unwrap();
    // Vanish while paused.
    let body = line_filler("vanishing file line content here\n", 16 * 1024 * 1024);
    let path = write_file(dir.path(), "vanish.txt", body.as_bytes());
    let gate = StreamPauseHandle::default();
    gate.pause_before_batch(0);
    let s = load_streaming_with_pause(&path, &ReadOptions::default(), 128 * 1024, gate.clone())
        .unwrap();
    let mut tail = s.tail.expect("tail");
    wait_until("paused", || gate.is_paused());
    fs::remove_file(&path).unwrap();
    gate.resume();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(Instant::now() < deadline);
        match tail.next_blocking() {
            TailPoll::Batch(_) | TailPoll::Pending => {}
            TailPoll::Failed(_) => break,
            TailPoll::Done(end) => {
                assert!(end.stamp_changed);
                break;
            }
        }
    }

    // Rewritten (same inode replaced in place) while paused.
    let path2 = write_file(dir.path(), "rewrite.txt", body.as_bytes());
    let gate2 = StreamPauseHandle::default();
    gate2.pause_before_batch(1);
    let s2 = load_streaming_with_pause(&path2, &ReadOptions::default(), 128 * 1024, gate2.clone())
        .unwrap();
    let mut tail2 = s2.tail.expect("tail");
    wait_until("paused at batch 1", || gate2.is_paused());
    assert!(gate2.is_paused());
    fs::write(&path2, b"replacement contents\n").unwrap();
    gate2.resume();
    wait_until("not paused after resume", || !gate2.is_paused());
    let mut finished = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !finished && Instant::now() < deadline {
        match tail2.next_blocking() {
            TailPoll::Batch(_) | TailPoll::Pending => {}
            TailPoll::Failed(_) => finished = true,
            TailPoll::Done(end) => {
                assert!(end.stamp_changed);
                finished = true;
            }
        }
    }
    assert!(finished);
}

#[test]
fn pause_and_resume_delivers_whole_text() {
    let dir = tempfile::tempdir().unwrap();
    let body = line_filler(
        "pause resume line with enough text here\n",
        20 * 1024 * 1024,
    );
    let path = write_file(dir.path(), "pause.txt", body.as_bytes());
    let full = load(&path).unwrap();
    let gate = StreamPauseHandle::default();
    gate.pause_before_batch(2);
    let s = load_streaming_with_pause(&path, &ReadOptions::default(), 256 * 1024, gate.clone())
        .unwrap();
    let mut tail = s.tail.expect("tail");
    wait_until("paused before batch 2", || gate.is_paused());
    gate.resume();
    let mut all = text_of(&s.head);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline);
        match tail.next_blocking() {
            TailPoll::Batch(b) => all = b.to_string(),
            TailPoll::Pending => std::thread::sleep(Duration::from_millis(1)),
            TailPoll::Done(_) => break,
            TailPoll::Failed(e) => panic!("unexpected failure {e}"),
        }
    }
    assert_eq!(all, text_of(&full));
}

#[test]
fn refuses_directories_and_fifos_like_load() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("adir");
    fs::create_dir(&d).unwrap();
    match load_streaming(&d, &ReadOptions::default(), FIRST_WINDOW) {
        Err(FsError::Io { source, .. }) => assert_eq!(source.to_string(), "File is a directory"),
        Err(e) => panic!("unexpected error {e}"),
        Ok(_) => panic!("directory must be refused"),
    }
    match load(&d).unwrap_err() {
        FsError::Io { source, .. } => assert_eq!(source.to_string(), "File is a directory"),
        e => panic!("{e}"),
    }

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let fifo = dir.path().join("pipe");
        let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        let rc = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
        assert_eq!(rc, 0);
        let start = Instant::now();
        match load_streaming(&fifo, &ReadOptions::default(), FIRST_WINDOW) {
            Err(FsError::Io { source, .. }) => {
                assert_eq!(source.to_string(), "File is not a regular file")
            }
            Err(e) => panic!("unexpected error {e}"),
            Ok(_) => panic!("fifo must be refused"),
        }
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "fifo open blocked"
        );
    }
}

/// Env-gated 1 GiB gate test (never run unless `NV_PERF_1GB_FILE` is set by the perf job).
#[test]
fn time_to_head_is_independent_of_file_size() {
    let Some(path) = std::env::var_os("NV_PERF_1GB_FILE").map(std::path::PathBuf::from) else {
        eprintln!("skipped: set NV_PERF_1GB_FILE to the 1 GiB fixture");
        return;
    };
    let start = Instant::now();
    let s = load_streaming(&path, &ReadOptions::default(), FIRST_WINDOW).unwrap();
    let elapsed = start.elapsed();
    assert!(s.tail.is_some(), "1 GiB fixture must stream");
    assert!(
        elapsed < Duration::from_secs(1),
        "time to head {elapsed:?} exceeds 1 s"
    );
}

/// Env-gated 1 GiB find test (T23-09: `Buffer::from_rope` + `Editor::new`, no DSL copies).
#[test]
fn find_works_on_a_1gb_rope() {
    let Some(path) = std::env::var_os("NV_PERF_1GB_FILE").map(std::path::PathBuf::from) else {
        eprintln!("skipped: set NV_PERF_1GB_FILE to the 1 GiB fixture");
        return;
    };
    let s = load_streaming(&path, &ReadOptions::default(), FIRST_WINDOW).unwrap();
    let mut tail = s.tail.expect("1 GiB fixture must stream");
    let mut rope: Rope = s.head.rope;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        assert!(Instant::now() < deadline, "feeding 1 GiB rope timed out");
        match tail.next_blocking() {
            TailPoll::Batch(longer) => rope = longer,
            TailPoll::Pending => std::thread::sleep(Duration::from_millis(1)),
            TailPoll::Done(_) => break,
            TailPoll::Failed(e) => panic!("1 GiB stream failed: {e}"),
        }
    }
    let start = Instant::now();
    let mut ed = Editor::new(Buffer::from_rope(rope), None, EditorOptions::default());
    ed.set_find_search("fn ");
    let matches = ed.find_matches();
    assert!(!matches.is_empty());
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn syntax_disabled_matches_full_load_for_sparse_large_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sparse_syntax.bin");
    {
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(&line_filler("syntax disabled head line\n", 512 * 1024).into_bytes())
            .unwrap();
        f.set_len(SYNTAX_SIZE_LIMIT + 1024).unwrap();
    }
    let full = load(&path).unwrap();
    assert!(full.meta.syntax_disabled);
    let s = load_streaming(&path, &ReadOptions::default(), 256 * 1024).unwrap();
    let mut tail = s.tail.expect("tail");
    assert_eq!(s.head.meta.syntax_disabled, full.meta.syntax_disabled);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < deadline);
        match tail.next_blocking() {
            TailPoll::Batch(_) => {}
            TailPoll::Pending => std::thread::sleep(Duration::from_millis(1)),
            TailPoll::Done(end) => {
                assert_eq!(end.meta.syntax_disabled, full.meta.syntax_disabled);
                assert_eq!(end.meta.len_bytes, SYNTAX_SIZE_LIMIT + 1024);
                break;
            }
            TailPoll::Failed(e) => panic!("sparse utf8 failed: {e}"),
        }
    }
}
