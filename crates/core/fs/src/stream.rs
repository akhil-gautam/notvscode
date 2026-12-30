//! Streaming open for large UTF-8 files: the first window is read synchronously and
//! returned at once, and a reader thread sends the rest over a bounded channel.
//!
//! Streaming only happens when [`crate::decode_reader`]'s encoding resolution on the head
//! (`files.encoding`, explicit encoding, BOM, guessing) resolves to `utf8` or `utf8bom`;
//! anything else is loaded whole with [`crate::load_with`] (`tail: None`). Line endings of the
//! document come from whole-file `EolCounts`, as `load` and VS Code's
//! `PieceTreeTextBufferFactory` do; batches are normalised to the head's ending until the
//! reader reports the whole-file ending in [`TailEnd`].

use crate::{
    CHUNK_SIZE, DiskStamp, EolCounts, FileMeta, FsError, Loaded, ReadOptions, SYNTAX_SIZE_LIMIT,
    count_eol_bytes, load_with, open_regular_file, resolve_head_encoding, stamp,
};
use nv_text::{LineEnding, Rope};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Bytes read before the first rope is returned.
pub const FIRST_WINDOW: usize = 1024 * 1024;
/// Files at least this large are candidates for streaming (matches
/// `nv_editor::large_file::LARGE_FILE_SIZE_THRESHOLD`, 20 MiB).
pub const STREAM_THRESHOLD: u64 = 20 * 1024 * 1024;
/// Target byte size of a tail batch (cut after a `\n`, so batches never split a line or CRLF).
pub const BATCH: usize = 4 * 1024 * 1024;
/// Bytes the reader thread reads per `read` call (1 MiB).
#[doc(hidden)]
pub const CHUNK: usize = 1024 * 1024;

const SEND_RETRY: Duration = Duration::from_millis(3);

/// What a streaming open produces: `head` at once and the tail receiver (or `None` when the
/// whole file was loaded the old way).
pub struct Streamed {
    pub head: Loaded,
    /// `None` when the whole file fitted in the window, its cut reached EOF, or its encoding
    /// was not UTF-8 (in which case `head` is the full [`load_with`] result).
    pub tail: Option<StreamTail>,
}

/// The terminal summary of a tail stream.
#[derive(Debug)]
pub struct TailEnd {
    /// Whole-file `\r\n`, lone `\r` and lone `\n` counts (raw file breaks before normalising).
    pub eol_counts: EolCounts,
    /// `eol_counts.dominant()`, the ending `load` gives the file.
    pub line_ending: LineEnding,
    /// Whether any break in the whole file differed from `line_ending` (as `load`'s
    /// `meta.eol_normalized`).
    pub eol_normalized: bool,
    /// The file's stamp at the end differs from the stamp before the first read (or the byte
    /// count read did not equal the initial file length).
    pub stamp_changed: bool,
    /// Complete metadata for the finished document (`len_bytes` is the file's byte length).
    pub meta: FileMeta,
    /// Stamp taken before the first read (`head.stamp`).
    pub stamp: Option<DiskStamp>,
}

pub enum TailPoll {
    Batch(String),
    Pending,
    Done(TailEnd),
    Failed(FsError),
}

pub struct StreamTail {
    path: PathBuf,
    rx: Receiver<TailPoll>,
    cancel: Arc<AtomicBool>,
    bytes_done: Arc<AtomicU64>,
    total: u64,
    handle: Option<JoinHandle<()>>,
    pause: Arc<StreamPause>,
    terminal_seen: bool,
}

impl StreamTail {
    /// Non-blocking poll for the next batch or terminal event.
    pub fn try_next(&mut self) -> TailPoll {
        if self.terminal_seen {
            return TailPoll::Pending;
        }
        match self.rx.try_recv() {
            Ok(TailPoll::Batch(s)) => TailPoll::Batch(s),
            Ok(other) => {
                self.terminal_seen = true;
                other
            }
            Err(TryRecvError::Empty) => TailPoll::Pending,
            Err(TryRecvError::Disconnected) => {
                self.terminal_seen = true;
                self.reader_died()
            }
        }
    }

    /// The reader ended without `Done` or `Failed` (it panicked).
    fn reader_died(&self) -> TailPoll {
        TailPoll::Failed(FsError::io(
            &self.path,
            io::Error::other("stream channel closed before its end"),
        ))
    }

    /// Waits for and returns the next non-`Pending` poll. Returns promptly when cancelled.
    pub fn next_blocking(&mut self) -> TailPoll {
        loop {
            if self.terminal_seen || self.cancel.load(Ordering::SeqCst) {
                return TailPoll::Pending;
            }
            match self.rx.recv_timeout(Duration::from_millis(20)) {
                Ok(TailPoll::Batch(s)) => return TailPoll::Batch(s),
                Ok(other) => {
                    self.terminal_seen = true;
                    return other;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.terminal_seen = true;
                    return self.reader_died();
                }
            }
        }
    }

    /// `(bytes delivered so far, total file bytes)`; `(total, total)` after `Done` on an
    /// unchanged file.
    pub fn progress(&self) -> (u64, u64) {
        (self.bytes_done.load(Ordering::SeqCst), self.total)
    }

    /// Stops the reader thread and waits for it to end.
    pub fn cancel(mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    #[doc(hidden)]
    pub fn reader_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// Test seam: hold the reader thread before a given tail batch index until resumed.
    #[doc(hidden)]
    pub fn pause_handle(&self) -> StreamPauseHandle {
        StreamPauseHandle {
            inner: self.pause.clone(),
        }
    }
}

impl Drop for StreamTail {
    /// Tells the reader to stop without waiting for it: a closed tab drops its stream on the
    /// UI thread, and a read on a stuck network drive may never return.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct PauseInner {
    before_batch: Option<usize>,
    paused: bool,
}

#[derive(Default)]
struct StreamPause {
    inner: Mutex<PauseInner>,
    cv: Condvar,
}

impl StreamPause {
    fn lock(&self) -> MutexGuard<'_, PauseInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `true` to continue, `false` to stop (cancelled while paused). Pauses before the first
    /// batch with index `>=` the armed target (arming after the thread started may already
    /// have passed batches with smaller indices).
    fn wait_before(&self, batch: usize, cancel: &AtomicBool) -> bool {
        let mut state = self.lock();
        if state.before_batch.is_none_or(|target| batch < target) {
            return true;
        }
        state.paused = true;
        self.cv.notify_all();
        while state.before_batch.is_some_and(|target| batch >= target)
            && !cancel.load(Ordering::SeqCst)
        {
            let (next, _) = self
                .cv
                .wait_timeout(state, Duration::from_millis(10))
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
        }
        state.paused = false;
        !cancel.load(Ordering::SeqCst)
    }
}

/// Handle for holding a running stream before a chosen tail batch in tests. Can be
/// pre-armed and passed to [`load_streaming_with_pause`] so the reader never passes it.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct StreamPauseHandle {
    inner: Arc<StreamPause>,
}

impl StreamPauseHandle {
    /// Pause the reader thread before the next batch it sends whose index is `>= index`.
    pub fn pause_before_batch(&self, index: usize) {
        let mut state = self.inner.lock();
        state.before_batch = Some(index);
        state.paused = false;
    }

    pub fn resume(&self) {
        let mut state = self.inner.lock();
        state.before_batch = None;
        state.paused = false;
        self.inner.cv.notify_all();
    }

    pub fn is_paused(&self) -> bool {
        let state = self.inner.lock();
        state.paused && state.before_batch.is_some()
    }
}

/// `text` with every `\r\n` and lone `\r` turned into `eol` (the same rule as
/// `normalize_line_endings`, on a `&str`).
fn normalize_str_to(text: &str, eol: LineEnding) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut after_cr = false;
    for c in text.chars() {
        match c {
            '\n' if after_cr => {}
            '\n' | '\r' => out.push_str(eol.as_str()),
            c => out.push(c),
        }
        after_cr = c == '\r';
    }
    out
}

fn read_chunk(file: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match file.read(buf) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn send_cancellable(tx: &SyncSender<TailPoll>, mut msg: TailPoll, cancel: &AtomicBool) -> bool {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        match tx.try_send(msg) {
            Ok(()) => return true,
            Err(TrySendError::Full(m)) => {
                msg = m;
                thread::sleep(SEND_RETRY);
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

struct StreamCtx<'a> {
    path: &'a Path,
    tx: &'a SyncSender<TailPoll>,
    cancel: &'a AtomicBool,
    pause: &'a StreamPause,
    bytes_done: &'a AtomicU64,
    head_eol: LineEnding,
    batch_index: usize,
    /// How much of the line buffer's start is known to hold no `\n`, so that a very long
    /// line is searched once and not again with every chunk read.
    searched: usize,
}

impl StreamCtx<'_> {
    fn send_batch(&mut self, piece: &str) -> bool {
        let raw_len = piece.len() as u64;
        if !self.pause.wait_before(self.batch_index, self.cancel) {
            return false;
        }
        let norm = normalize_str_to(piece, self.head_eol);
        if !send_cancellable(self.tx, TailPoll::Batch(norm), self.cancel) {
            return false;
        }
        self.batch_index += 1;
        self.bytes_done.fetch_add(raw_len, Ordering::SeqCst);
        true
    }

    /// Cuts every complete line break bounded batch from `line_buf` and sends them.
    fn emit_batches(&mut self, line_buf: &mut String) -> bool {
        loop {
            let bytes = line_buf.as_bytes();
            let near = self.searched.min(BATCH)..BATCH.min(bytes.len());
            let far = self.searched.max(BATCH).min(bytes.len());
            let cut = match bytes[near.clone()].iter().rposition(|&b| b == b'\n') {
                Some(p) => near.start + p + 1,
                None => match bytes[far..].iter().position(|&b| b == b'\n') {
                    Some(p) => far + p + 1,
                    None => {
                        self.searched = bytes.len();
                        break;
                    }
                },
            };
            self.searched = 0;
            let rest = line_buf.split_off(cut);
            let piece = std::mem::replace(line_buf, rest);
            if !self.send_batch(&piece) {
                return false;
            }
        }
        true
    }
}

/// Validates `raw` as UTF-8 and appends valid text to `line_buf`. On malformed UTF-8 (or an
/// incomplete sequence left at EOF) sends `Failed` carrying the byte offset and returns false.
/// Returns `None` when the thread must stop (`Failed` already sent).
fn decode_into_lines(
    ctx: &mut StreamCtx<'_>,
    raw: &mut Vec<u8>,
    raw_offset: &mut u64,
    line_buf: &mut String,
    eof: bool,
) -> Option<()> {
    if raw.is_empty() {
        return Some(());
    }
    match std::str::from_utf8(raw) {
        Ok(s) => {
            line_buf.push_str(s);
            *raw_offset += raw.len() as u64;
            raw.clear();
            Some(())
        }
        Err(e) => {
            let valid = e.valid_up_to();
            if let Ok(prefix) = std::str::from_utf8(&raw[..valid]) {
                line_buf.push_str(prefix);
            }
            raw.drain(..valid);
            *raw_offset += valid as u64;
            let malformed = e.error_len().is_some() || eof;
            if malformed {
                let offset = *raw_offset;
                let err = FsError::io(
                    ctx.path,
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("invalid UTF-8 at byte {offset} while streaming"),
                    ),
                );
                let _ = send_cancellable(ctx.tx, TailPoll::Failed(err), ctx.cancel);
                return None;
            }
            Some(())
        }
    }
}

/// Loads `path` and streams its tail when its resolved encoding is `utf8` or `utf8bom`.
/// `head.rope` holds the first window cut after a line break, normalised to the head's ending,
/// and `head.meta.len_bytes` is the file's byte length. Otherwise `head` is the complete
/// `load_with` result and `tail` is `None`.
pub fn load_streaming(
    path: &Path,
    options: &ReadOptions,
    first_window: usize,
) -> Result<Streamed, FsError> {
    load_streaming_with_pause(path, options, first_window, StreamPauseHandle::default())
}

/// [`load_streaming`] using a caller-supplied pause handle (pre-armed before the reader
/// thread starts, so an early gate cannot be missed). For tests.
#[doc(hidden)]
pub fn load_streaming_with_pause(
    path: &Path,
    options: &ReadOptions,
    first_window: usize,
    pause_handle: StreamPauseHandle,
) -> Result<Streamed, FsError> {
    let fallback = |path: &Path| -> Result<Streamed, FsError> {
        Ok(Streamed {
            head: load_with(path, options, &mut |_| {})?,
            tail: None,
        })
    };
    let before = stamp(path);
    let (mut file, total) = open_regular_file(path).map_err(|e| FsError::io(path, e))?;
    let window = first_window.max(1);
    let min_read = window.max(crate::encoding::GUESS_BYTES);

    let mut head_buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; CHUNK_SIZE];
    let mut reached_eof = false;
    loop {
        if head_buf.len() >= min_read {
            break;
        }
        let n = read_chunk(&mut file, &mut chunk).map_err(|e| FsError::io(path, e))?;
        if n == 0 {
            reached_eof = true;
            break;
        }
        head_buf.extend_from_slice(&chunk[..n]);
    }

    // Head cut in file byte coordinates: after the last `\n` within `window`, or after the
    // first `\n` past `window` when the first window holds no line break.
    let win_len = window.min(head_buf.len());
    let mut cut = head_buf[..win_len]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|p| p + 1);
    if cut.is_none() && !head_buf.is_empty() {
        let mut searched = win_len;
        while cut.is_none() && !reached_eof {
            let n = read_chunk(&mut file, &mut chunk).map_err(|e| FsError::io(path, e))?;
            if n == 0 {
                reached_eof = true;
                break;
            }
            head_buf.extend_from_slice(&chunk[..n]);
            cut = head_buf[searched..]
                .iter()
                .position(|&b| b == b'\n')
                .map(|p| searched + p + 1);
            searched = head_buf.len();
        }
    }

    let Some(cut) = cut else {
        drop(file);
        return fallback(path);
    };
    if cut == 0 || (reached_eof && cut == head_buf.len()) {
        drop(file);
        return fallback(path);
    }

    // The same bytes `decode_reader` decides from, so that both name the same encoding.
    let resolve_len = head_buf.len().min(crate::encoding::GUESS_BYTES);
    let more = !reached_eof && (total == 0 || total > resolve_len as u64);
    let (encoding_id, bom_len) = resolve_head_encoding(&head_buf[..resolve_len], more, options);
    if encoding_id != "utf8" && encoding_id != "utf8bom" {
        drop(file);
        return fallback(path);
    }
    let bom_len = bom_len.min(cut);
    let Ok(head_str) = std::str::from_utf8(&head_buf[bom_len..cut]) else {
        drop(file);
        return fallback(path);
    };

    let mut prev_cr = false;
    let mut head_counts = EolCounts::default();
    count_eol_bytes(&head_buf[bom_len..cut], &mut prev_cr, &mut head_counts);
    let head_eol = head_counts.dominant();
    let head_norm = normalize_str_to(head_str, head_eol);
    let head_mixed = head_norm != head_str;
    let head_rope = Rope::from_str(&head_norm);

    let leftover = head_buf[cut..].to_vec();
    drop(head_buf);
    let mut counts = head_counts;
    count_eol_bytes(&leftover, &mut prev_cr, &mut counts);

    let (tx, rx) = std::sync::mpsc::sync_channel::<TailPoll>(2);
    let cancel = Arc::new(AtomicBool::new(false));
    let bytes_done = Arc::new(AtomicU64::new(cut as u64));
    let pause = pause_handle.inner.clone();

    let thread_path = path.to_path_buf();
    let thread_cancel = cancel.clone();
    let thread_done = bytes_done.clone();
    let thread_pause = pause.clone();
    let handle = thread::Builder::new()
        .name("nv_fs-stream".to_string())
        .spawn(move || {
            let mut counts = counts;
            let mut prev_cr = prev_cr;
            let mut read_bytes = cut as u64 + leftover.len() as u64;
            let mut raw = leftover;
            let mut raw_offset = cut as u64;
            let mut line_buf = String::new();
            let mut ctx = StreamCtx {
                path: &thread_path,
                tx: &tx,
                cancel: &thread_cancel,
                pause: &thread_pause,
                bytes_done: &thread_done,
                head_eol,
                batch_index: 0,
                searched: 0,
            };
            if decode_into_lines(&mut ctx, &mut raw, &mut raw_offset, &mut line_buf, false)
                .is_none()
                || !ctx.emit_batches(&mut line_buf)
            {
                return;
            }

            let mut buf = vec![0u8; CHUNK];
            loop {
                if ctx.cancel.load(Ordering::SeqCst) {
                    return;
                }
                let n = match read_chunk(&mut file, &mut buf) {
                    Ok(n) => n,
                    Err(e) => {
                        let _ = send_cancellable(
                            ctx.tx,
                            TailPoll::Failed(FsError::io(ctx.path, e)),
                            ctx.cancel,
                        );
                        return;
                    }
                };
                if n == 0 {
                    break;
                }
                read_bytes += n as u64;
                count_eol_bytes(&buf[..n], &mut prev_cr, &mut counts);
                raw.extend_from_slice(&buf[..n]);
                if decode_into_lines(&mut ctx, &mut raw, &mut raw_offset, &mut line_buf, false)
                    .is_none()
                {
                    return;
                }
                if !ctx.emit_batches(&mut line_buf) {
                    return;
                }
            }

            // EOF: any bytes left in `raw` are an incomplete UTF-8 sequence at EOF.
            if decode_into_lines(&mut ctx, &mut raw, &mut raw_offset, &mut line_buf, true).is_none()
            {
                return;
            }
            if !ctx.emit_batches(&mut line_buf) {
                return;
            }
            if !line_buf.is_empty() {
                let piece = std::mem::take(&mut line_buf);
                if !ctx.send_batch(&piece) {
                    return;
                }
            }
            let dominant = counts.dominant();
            let eol_normalized = match dominant {
                LineEnding::CrLf => counts.cr + counts.lf > 0,
                _ => counts.cr + counts.crlf > 0,
            };
            let stamp_now = stamp(&thread_path);
            let stamp_changed = stamp_now != before || read_bytes != total;
            if !stamp_changed {
                thread_done.store(total, Ordering::SeqCst);
            }
            let end = TailEnd {
                eol_counts: counts,
                line_ending: dominant,
                eol_normalized,
                stamp_changed,
                meta: FileMeta {
                    encoding: encoding_id,
                    line_ending: dominant,
                    read_only: false,
                    replacements: 0,
                    syntax_disabled: total > SYNTAX_SIZE_LIMIT,
                    len_bytes: total,
                    eol_normalized,
                },
                stamp: before,
            };
            let _ = send_cancellable(ctx.tx, TailPoll::Done(end), ctx.cancel);
        })
        .map_err(|e| FsError::io(path, e))?;

    let head = Loaded {
        rope: head_rope,
        meta: FileMeta {
            encoding: encoding_id,
            line_ending: head_eol,
            read_only: false,
            replacements: 0,
            syntax_disabled: total > SYNTAX_SIZE_LIMIT,
            len_bytes: total,
            eol_normalized: head_mixed,
        },
        stamp: before,
    };
    Ok(Streamed {
        head,
        tail: Some(StreamTail {
            path: path.to_path_buf(),
            rx,
            cancel,
            bytes_done,
            total,
            handle: Some(handle),
            pause,
            terminal_seen: false,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn tail_over(rx: Receiver<TailPoll>, handle: Option<JoinHandle<()>>) -> StreamTail {
        StreamTail {
            path: PathBuf::from("dead.txt"),
            rx,
            cancel: Arc::default(),
            bytes_done: Arc::default(),
            total: 1,
            handle,
            pause: Arc::default(),
            terminal_seen: false,
        }
    }

    #[test]
    fn a_reader_that_dies_is_a_failure_not_an_endless_wait() {
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        let mut tail = tail_over(rx, None);
        assert!(matches!(tail.try_next(), TailPoll::Pending));
        drop(tx);
        assert!(matches!(tail.try_next(), TailPoll::Failed(_)));
        assert!(matches!(tail.try_next(), TailPoll::Pending));
    }

    #[test]
    fn dropping_a_tail_does_not_wait_for_a_stuck_read() {
        let (_tx, rx) = std::sync::mpsc::sync_channel(2);
        let (release, stuck) = std::sync::mpsc::channel::<()>();
        let handle = thread::spawn(move || {
            let _ = stuck.recv_timeout(Duration::from_secs(5));
        });
        let tail = tail_over(rx, Some(handle));
        let cancel = tail.cancel.clone();
        let start = Instant::now();
        drop(tail);
        assert!(start.elapsed() < Duration::from_secs(1), "drop waited");
        assert!(cancel.load(Ordering::SeqCst), "the reader is told to stop");
        let _ = release.send(());
    }
}
