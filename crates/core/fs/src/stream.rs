//! Streaming open for large UTF-8 files: the first window is read synchronously and
//! returned at once, and a reader thread builds the text of the whole file behind it. Every
//! time that text has doubled it hands over what it has, and the whole at the end. What it
//! hands over shares its memory with what comes later, so the reader never waits for the
//! window and the window never copies text.
//!
//! Streaming only happens when [`crate::decode_reader`]'s encoding resolution on the head
//! (`files.encoding`, explicit encoding, BOM, guessing) resolves to `utf8` or `utf8bom`;
//! anything else is loaded whole with [`crate::load_with`] (`tail: None`). Line endings of the
//! document come from whole-file `EolCounts`, as `load` and VS Code's
//! `PieceTreeTextBufferFactory` do; the text is normalised to the head's ending until the
//! reader reports the whole-file ending in [`TailEnd`].

use crate::{
    CHUNK_SIZE, DiskStamp, EolCounts, FileMeta, FsError, Loaded, ReadOptions, SYNTAX_SIZE_LIMIT,
    count_eol_bytes, load_with, normalize_to, open_regular_file, resolve_head_encoding, stamp,
};
use nv_text::{LineEnding, Rope, RopeBuilder};
use std::{
    borrow::Cow,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Bytes read before the first rope is returned.
pub const FIRST_WINDOW: usize = 1024 * 1024;
/// Files at least this large are candidates for streaming (matches
/// `nv_editor::large_file::LARGE_FILE_SIZE_THRESHOLD`, 20 MiB).
pub const STREAM_THRESHOLD: u64 = 20 * 1024 * 1024;
/// Bytes the reader thread reads per `read` call (1 MiB).
#[doc(hidden)]
pub const CHUNK: usize = 1024 * 1024;
/// A text longer than this is handed over before the end only when the rest will take a while:
/// making a part presentable takes time that a fast disk needs for the rest of the file.
const EAGER: u64 = 64 * 1024 * 1024;
const A_WHILE: Duration = Duration::from_millis(500);
/// More parts than a file can have: each is twice as long as the one before.
const PARTS: usize = 64;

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
    /// The text from the start of the file up to a line break further down than the last one,
    /// or up to its end.
    Batch(Rope),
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
    /// What came after a batch that was asked for.
    next: Option<TailPoll>,
}

impl StreamTail {
    /// Non-blocking poll for the newest batch or the terminal event.
    pub fn try_next(&mut self) -> TailPoll {
        let mut newest = match self.next.take() {
            Some(next) => next,
            None => self.receive(),
        };
        // A batch holds everything the ones before it did.
        while let TailPoll::Batch(_) = newest {
            match self.receive() {
                TailPoll::Pending => break,
                next @ TailPoll::Batch(_) => newest = next,
                end => {
                    self.next = Some(end);
                    break;
                }
            }
        }
        newest
    }

    fn receive(&mut self) -> TailPoll {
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
            match self.try_next() {
                TailPoll::Pending => {}
                poll => return poll,
            }
            if self.terminal_seen || self.cancel.load(Ordering::SeqCst) {
                return TailPoll::Pending;
            }
            match self.rx.recv_timeout(Duration::from_millis(20)) {
                Ok(batch @ TailPoll::Batch(_)) => return batch,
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

    /// `(file bytes read and built so far, total file bytes)`; `(total, total)` after `Done` on an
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

/// The reader thread: builds the text and hands it over.
struct Reader {
    path: PathBuf,
    tx: SyncSender<TailPoll>,
    cancel: Arc<AtomicBool>,
    pause: Arc<StreamPause>,
    bytes_done: Arc<AtomicU64>,
    head_eol: LineEnding,
    /// Breaks of the whole file so far, as they are in the file.
    counts: EolCounts,
    text: RopeBuilder,
    /// Bytes of the file that are in `text`.
    built: u64,
    /// `text` is handed over when it holds this much of the file.
    due: u64,
    total: u64,
    began: Instant,
    batch_index: usize,
}

impl Reader {
    fn send(&self, msg: TailPoll) -> bool {
        send_cancellable(&self.tx, msg, &self.cancel)
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn hand_over(&mut self, text: Rope) -> bool {
        if !self.pause.wait_before(self.batch_index, &self.cancel)
            || !self.send(TailPoll::Batch(text))
        {
            return false;
        }
        self.batch_index += 1;
        self.due = self.built * 2;
        true
    }

    /// At the speed so far.
    fn time_left(&self) -> Duration {
        let left = self.total.saturating_sub(self.built) as f64 / self.built.max(1) as f64;
        self.began.elapsed().mul_f64(left)
    }

    /// Adds the file's next bytes. `false` when the thread must stop.
    fn add(&mut self, text: &str) -> bool {
        let after = self.built + text.len() as u64;
        // Cut after a line break, so that no row on screen is half a line.
        let cut = (after >= self.due && (after <= EAGER || self.time_left() >= A_WHILE))
            .then(|| memchr::memrchr(b'\n', text.as_bytes()))
            .flatten()
            .map(|at| at + 1);
        if let Some(cut) = cut {
            self.append(&text[..cut]);
            let so_far = self.text.clone().finish();
            if !self.hand_over(so_far) {
                return false;
            }
            self.append(&text[cut..]);
        } else {
            self.append(text);
        }
        !self.cancelled()
    }

    fn append(&mut self, text: &str) {
        let mut counts = EolCounts::default();
        count_eol_bytes(text.as_bytes(), &mut false, &mut counts);
        self.text.append(&normalize_to(text, counts, self.head_eol));
        self.counts.crlf += counts.crlf;
        self.counts.cr += counts.cr;
        self.counts.lf += counts.lf;
        self.built += text.len() as u64;
        self.bytes_done.store(self.built, Ordering::SeqCst);
    }

    /// Reads the file to its end, `start` being the bytes already read from it. `None` when
    /// the thread must stop: it was cancelled, or `Failed` is sent.
    fn read_all(&mut self, file: &mut fs::File, start: Vec<u8>) -> Option<()> {
        // `buf[..held]` is read and not in the text yet.
        let mut held = start.len();
        let mut buf = start;
        buf.resize(held + CHUNK, 0);
        let mut eof = false;
        loop {
            let (text, bad) = match std::str::from_utf8(&buf[..held]) {
                Ok(text) => (text, false),
                Err(e) => {
                    let valid = std::str::from_utf8(&buf[..e.valid_up_to()]).unwrap_or_default();
                    (valid, e.error_len().is_some() || eof)
                }
            };
            // A `\r` at the end may be half of a `\r\n`.
            let text = if eof || bad {
                text
            } else {
                text.strip_suffix('\r').unwrap_or(text)
            };
            let used = text.len();
            if !text.is_empty() && !self.add(text) {
                return None;
            }
            if bad {
                let offset = self.built;
                let err = io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid UTF-8 at byte {offset} while streaming"),
                );
                self.send(TailPoll::Failed(FsError::io(&self.path, err)));
                return None;
            }
            if eof {
                return Some(());
            }
            buf.copy_within(used..held, 0);
            held -= used;
            if self.cancelled() {
                return None;
            }
            match read_chunk(file, &mut buf[held..]) {
                Ok(n) => {
                    eof = n == 0;
                    held += n;
                }
                Err(e) => {
                    self.send(TailPoll::Failed(FsError::io(&self.path, e)));
                    return None;
                }
            }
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
    let head_norm = normalize_to(head_str, head_counts, head_eol);
    let head_mixed = matches!(head_norm, Cow::Owned(_));
    let head_rope = Rope::from_str(&head_norm);
    let mut text = RopeBuilder::new();
    text.append(&head_norm);
    drop(head_norm);

    let leftover = head_buf[cut..].to_vec();
    drop(head_buf);

    let (tx, rx) = std::sync::mpsc::sync_channel::<TailPoll>(PARTS);
    let cancel = Arc::new(AtomicBool::new(false));
    let bytes_done = Arc::new(AtomicU64::new(cut as u64));
    let pause = pause_handle.inner.clone();

    let mut reader = Reader {
        path: path.to_path_buf(),
        tx,
        cancel: cancel.clone(),
        pause: pause.clone(),
        bytes_done: bytes_done.clone(),
        head_eol,
        counts: head_counts,
        text,
        built: cut as u64,
        due: cut as u64 * 2,
        total,
        began: Instant::now(),
        batch_index: 0,
    };
    let handle = thread::Builder::new()
        .name("nv_fs-stream".to_string())
        .spawn(move || {
            if reader.read_all(&mut file, leftover).is_none() {
                return;
            }
            let whole = std::mem::take(&mut reader.text).finish();
            if !reader.hand_over(whole) {
                return;
            }
            let counts = reader.counts;
            let dominant = counts.dominant();
            let eol_normalized = match dominant {
                LineEnding::CrLf => counts.cr + counts.lf > 0,
                _ => counts.cr + counts.crlf > 0,
            };
            let stamp_changed = stamp(&reader.path) != before || reader.built != total;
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
            reader.send(TailPoll::Done(end));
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
            next: None,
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
            next: None,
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
