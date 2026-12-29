//! A JSON-RPC 2.0 peer over newline-delimited streams: a child process's stdio, or any
//! `Read`/`Write` pair.
//!
//! Three threads per peer: the reader parses stdout line by line and routes each message, the
//! writer owns stdin behind an unbounded channel (callers never block on a full pipe), and for
//! a child process a third keeps the tail of stderr. A child leads its own process group
//! ([`nv_process`]); killing it kills what it started. Dropping the last [`Peer`] shuts the
//! child down as [`Peer::shutdown`] does.
//!
//! What the other side sends is bounded: a line longer than [`MAX_LINE_BYTES`] is dropped
//! (and counted as malformed), and the events channel holds at most [`EVENTS_CAPACITY`]
//! messages, so a flood waits in the pipe until the consumer catches up.
use crate::message::{Message, RequestId, RpcError};
use futures::channel::oneshot;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    io::{self, BufRead, BufReader, Read, Write},
    pin::Pin,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
        mpsc,
    },
    task::{Context, Poll},
    thread,
    time::{Duration, Instant},
};

/// How much of the child's stderr is kept for error reports.
pub const STDERR_TAIL_BYTES: usize = 64 * 1024;
/// How long [`Peer::shutdown`] waits for the child to exit after closing its stdin.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// The longest line read from the other side (an `fs/write_text_file` of a large file is one
/// line); longer ones are dropped.
pub const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;
/// How many received messages wait for the consumer before the reader stops reading.
pub const EVENTS_CAPACITY: usize = 1024;
/// Maximum bytes of outgoing JSON-RPC lines waiting in the writer queue. When a slow or
/// wedged peer stops reading and the budget fills, the peer closes its outgoing side and
/// drops the queue rather than blocking callers or growing memory without bound.
pub const MAX_OUTBOUND_QUEUE_BYTES: usize = 128 * 1024 * 1024;

/// Code of the error a request sent with [`Peer::send_request`] completes with when the
/// connection closes before its response. Never sent on the wire.
pub const CONNECTION_CLOSED: i64 = -32099;

/// Something the other side sent, in wire order.
#[derive(Debug)]
pub enum Incoming {
    Request {
        method: String,
        params: Value,
        responder: Responder,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// The response to a request sent with [`Peer::send_request`]. Responses to
    /// [`Peer::request`] complete its future instead.
    Response {
        id: RequestId,
        result: Result<Value, RpcError>,
    },
    /// The last event: the other side's output ended.
    Closed(CloseInfo),
}

/// How a connection ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloseInfo {
    /// The child's exit, when it exited within [`SHUTDOWN_GRACE`] of closing its stdout.
    pub exit: Option<ExitInfo>,
    /// The end of the child's stderr (empty for stream peers).
    pub stderr_tail: String,
    /// Lines that were not JSON-RPC messages (banners, logs on stdout).
    pub malformed_lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

impl ExitInfo {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Why a [`Peer::request`] failed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CallError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("the connection closed")]
    Closed,
}

/// Answers one incoming request. Dropping it unanswered answers with an internal error, so
/// the other side never waits forever.
#[derive(Debug)]
pub struct Responder {
    id: RequestId,
    inner: Weak<Inner>,
    answered: bool,
}

impl Responder {
    pub fn id(&self) -> &RequestId {
        &self.id
    }

    pub fn respond(mut self, result: Result<Value, RpcError>) {
        self.answered = true;
        let line = Message::Response {
            id: self.id.clone(),
            result,
        }
        .to_line();
        if let Some(inner) = self.inner.upgrade() {
            enqueue_line(&inner, line);
        }
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        if !self.answered {
            let line = Message::Response {
                id: self.id.clone(),
                result: Err(RpcError::internal("request dropped by client")),
            }
            .to_line();
            if let Some(inner) = self.inner.upgrade() {
                enqueue_line(&inner, line);
            }
        }
    }
}

/// The response to a [`Peer::request`].
pub struct PendingResponse(oneshot::Receiver<Result<Value, CallError>>);

impl Future for PendingResponse {
    type Output = Result<Value, CallError>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match Pin::new(&mut self.0).poll(cx) {
            Poll::Ready(Ok(r)) => Poll::Ready(r),
            Poll::Ready(Err(oneshot::Canceled)) => Poll::Ready(Err(CallError::Closed)),
            Poll::Pending => Poll::Pending,
        }
    }
}

#[derive(Debug)]
enum Outgoing {
    Line(String),
    /// Answered once every line before it is written.
    Flush(mpsc::Sender<()>),
    CloseInput,
}

enum Pending {
    Future(oneshot::Sender<Result<Value, CallError>>),
    InBand,
}

/// The last [`STDERR_TAIL_BYTES`] of a stream.
#[derive(Default)]
struct Tail {
    bytes: VecDeque<u8>,
    truncated: bool,
}

impl Tail {
    fn push(&mut self, data: &[u8]) {
        self.bytes.extend(data);
        while self.bytes.len() > STDERR_TAIL_BYTES {
            self.bytes.pop_front();
            self.truncated = true;
        }
    }
    fn text(&self) -> String {
        let (a, b) = self.bytes.as_slices();
        let text = String::from_utf8_lossy(&[a, b].concat()).into_owned();
        match (self.truncated, text.find('\n')) {
            // Start at a line boundary once the front has been cut.
            (true, Some(nl)) => text[nl + 1..].to_string(),
            _ => text,
        }
    }
}

/// The processes behind a peer over streams (an in-process bridge's CLIs), which the peer
/// stops with itself: a blocking shutdown has no other thread left to do it.
pub trait Stop: Send + Sync {
    /// Close their stdin: each exits on EOF.
    fn close(&self);
    /// Wait until `deadline` for them to exit, then kill each with its process group.
    /// Returns once they are gone.
    fn stop_by(&self, deadline: Instant);
}

struct Inner {
    out: mpsc::Sender<Outgoing>,
    /// Bytes of `Outgoing::Line` currently queued in `out` (reserved atomically before send).
    out_bytes: AtomicUsize,
    out_overflowed: AtomicBool,
    pending: Mutex<HashMap<RequestId, Pending>>,
    next_id: AtomicI64,
    child: Mutex<Option<nv_process::GroupChild>>,
    stop: Option<Arc<dyn Stop>>,
    pid: Option<u32>,
    stderr: Arc<Mutex<Tail>>,
    stderr_done: Arc<AtomicBool>,
    /// Set by the reader, under the `pending` lock, when the other side's output ends.
    closed: AtomicBool,
    /// What the reader delivers once the output ended, `Closed` last.
    closing: Mutex<Closing>,
    malformed: AtomicUsize,
    events: async_channel::Sender<Incoming>,
}

/// The answers owed once the connection closed, and [`Incoming::Closed`] after them. The
/// reader delivers them without blocking, so a request made while it waits on a full channel
/// still gets its answer in ahead of `Closed`.
#[derive(Default)]
struct Closing {
    queue: VecDeque<Incoming>,
    /// `Closed` went out: a later answer can only follow it.
    delivered: bool,
}

/// One JSON-RPC connection. Cheap to clone; every clone talks to the same peer. When the
/// last clone is dropped the connection shuts down ([`Peer::shutdown`]).
#[derive(Clone)]
pub struct Peer {
    inner: Arc<Inner>,
    _owner: Arc<Owner>,
}

/// Held by every [`Peer`] clone and by nothing else (the reader thread holds only `Inner`), so
/// its drop means no one can talk to the other side any more.
struct Owner(Arc<Inner>);

impl Drop for Owner {
    fn drop(&mut self) {
        shutdown(&self.0);
    }
}

impl Peer {
    /// Run the peer over a pair of streams (tests, in-process agents).
    pub fn from_streams(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
    ) -> (Peer, async_channel::Receiver<Incoming>) {
        Self::start(reader, writer, None, None, None)
    }

    /// [`Peer::from_streams`] for streams that stand for processes (a bridge to a CLI):
    /// shutting the peer down stops them through `stop`.
    pub fn from_streams_stopping(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        stop: Arc<dyn Stop>,
    ) -> (Peer, async_channel::Receiver<Incoming>) {
        Self::start(reader, writer, None, None, Some(stop))
    }

    /// Spawn `command` with piped stdio, leading its own process group, and speak JSON-RPC
    /// over it.
    pub fn spawn(mut command: Command) -> io::Result<(Peer, async_channel::Receiver<Incoming>)> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = nv_process::spawn(&mut command)?;
        let stdin = child
            .take_stdin()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let stdout = child
            .take_stdout()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        let stderr = child.take_stderr();
        Ok(Self::start(stdout, stdin, Some(child), stderr, None))
    }

    fn start(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        child: Option<nv_process::GroupChild>,
        stderr: Option<std::process::ChildStderr>,
        stop: Option<Arc<dyn Stop>>,
    ) -> (Peer, async_channel::Receiver<Incoming>) {
        let (out_tx, out_rx) = mpsc::channel::<Outgoing>();
        let (events_tx, events_rx) = async_channel::bounded(EVENTS_CAPACITY);
        let tail = Arc::new(Mutex::new(Tail::default()));
        let stderr_done = Arc::new(AtomicBool::new(stderr.is_none()));
        let inner = Arc::new(Inner {
            out: out_tx,
            out_bytes: AtomicUsize::new(0),
            out_overflowed: AtomicBool::new(false),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicI64::new(0),
            pid: child.as_ref().map(|c| c.id()),
            child: Mutex::new(child),
            stop,
            stderr: tail.clone(),
            stderr_done: stderr_done.clone(),
            closed: AtomicBool::new(false),
            closing: Mutex::new(Closing::default()),
            malformed: AtomicUsize::new(0),
            events: events_tx.clone(),
        });
        let writer_inner = Arc::downgrade(&inner);
        thread::Builder::new()
            .name("jsonrpc-writer".into())
            .spawn(move || write_loop(writer, out_rx, writer_inner))
            .expect("spawn jsonrpc writer thread");
        if let Some(mut stderr) = stderr {
            thread::Builder::new()
                .name("jsonrpc-stderr".into())
                .spawn(move || {
                    let mut buf = [0u8; 4096];
                    loop {
                        match stderr.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                tracing::debug!(
                                    stderr = %String::from_utf8_lossy(&buf[..n]).trim_end(),
                                    "agent stderr"
                                );
                                tail.lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .push(&buf[..n]);
                            }
                        }
                    }
                    stderr_done.store(true, Ordering::SeqCst);
                })
                .expect("spawn jsonrpc stderr thread");
        }
        let reader_inner = inner.clone();
        thread::Builder::new()
            .name("jsonrpc-reader".into())
            .spawn(move || read_loop(reader, reader_inner, events_tx))
            .expect("spawn jsonrpc reader thread");
        register(&inner);
        let owner = Arc::new(Owner(inner.clone()));
        (
            Peer {
                inner,
                _owner: owner,
            },
            events_rx,
        )
    }

    fn next_id(&self) -> RequestId {
        RequestId::Number(self.inner.next_id.fetch_add(1, Ordering::SeqCst))
    }

    fn send(&self, message: Message) {
        enqueue_line(&self.inner, message.to_line());
    }

    /// Send a request; the returned future completes with its response, or
    /// `CallError::Closed` if the connection closes first.
    pub fn request(&self, method: &str, params: Value) -> PendingResponse {
        let (tx, rx) = oneshot::channel();
        let id = self.next_id();
        {
            let mut pending = self.lock_pending();
            if self.is_closed() {
                let _ = tx.send(Err(CallError::Closed));
                return PendingResponse(rx);
            }
            pending.insert(id.clone(), Pending::Future(tx));
        }
        self.send(Message::Request {
            id,
            method: method.to_string(),
            params,
        });
        PendingResponse(rx)
    }

    /// Send a request whose response arrives as [`Incoming::Response`] in wire order, after
    /// every message the other side sent before it. A state machine driven by the incoming
    /// channel alone uses this. If the connection closes first, the response is an error with
    /// code [`CONNECTION_CLOSED`], delivered before [`Incoming::Closed`] (after it only for a
    /// request made once `Closed` went out). Such an answer goes out with `Closed`, so it can
    /// wait as long as the close does: for a peer over a spawned child, up to
    /// [`SHUTDOWN_GRACE`] for it to exit and a little more for its stderr; for one over
    /// streams (a bridge), only the stderr's settling.
    pub fn send_request(&self, method: &str, params: Value) -> RequestId {
        let id = self.next_id();
        {
            let mut pending = self.lock_pending();
            if self.is_closed() {
                let closed = Incoming::Response {
                    id: id.clone(),
                    result: Err(RpcError::new(CONNECTION_CLOSED, "the connection closed")),
                };
                let mut closing = self.inner.closing.lock().unwrap_or_else(|p| p.into_inner());
                if !closing.delivered {
                    // Ahead of `Closed`, which the reader may be holding for a full channel.
                    let at = match closing.queue.back() {
                        Some(Incoming::Closed(_)) => closing.queue.len() - 1,
                        _ => closing.queue.len(),
                    };
                    closing.queue.insert(at, closed);
                    return id;
                }
                drop(closing);
                // The caller may be the one draining the channel: never block it, but never
                // drop the answer either.
                if let Err(async_channel::TrySendError::Full(closed)) =
                    self.inner.events.try_send(closed)
                {
                    let events = self.inner.events.clone();
                    let _ = thread::Builder::new()
                        .name("jsonrpc-closed".into())
                        .spawn(move || {
                            let _ = events.send_blocking(closed);
                        });
                }
                return id;
            }
            pending.insert(id.clone(), Pending::InBand);
        }
        self.send(Message::Request {
            id: id.clone(),
            method: method.to_string(),
            params,
        });
        id
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(Message::Notification {
            method: method.to_string(),
            params,
        });
    }

    /// Wait until everything sent so far is written to the other side, for up to `timeout`.
    /// False if the time ran out or the writer stopped (an agent about to exit calls this so
    /// its last messages are not lost).
    pub fn flush(&self, timeout: Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.inner.out.send(Outgoing::Flush(tx)).is_ok() && rx.recv_timeout(timeout).is_ok()
    }

    /// True once the other side's output has ended.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// The child's process id (`None` for stream peers).
    pub fn pid(&self) -> Option<u32> {
        self.inner.pid
    }

    /// Lines received so far that were not JSON-RPC messages or were too long.
    pub fn malformed_lines(&self) -> usize {
        self.inner.malformed.load(Ordering::SeqCst)
    }

    /// The end of the child's stderr so far.
    pub fn stderr_tail(&self) -> String {
        self.inner
            .stderr
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .text()
    }

    /// Close the child's stdin (most agents exit on EOF), then kill its process group if it
    /// is still running after [`SHUTDOWN_GRACE`]. Returns immediately. A bridge's processes
    /// ([`Stop`]) are told the same way.
    pub fn shutdown(&self) {
        shutdown(&self.inner);
    }

    /// The second half of a blocking shutdown, after [`Peer::shutdown`]: wait until
    /// `deadline` for the child (or a bridge's processes) to exit, then kill what is left
    /// with its process group. For when the app quits and no thread is left to finish a
    /// delayed kill; several peers share one deadline.
    pub fn stop_by(&self, deadline: Instant) {
        stop_by(&self.inner, deadline);
        if let Some(stop) = &self.inner.stop {
            stop.stop_by(deadline);
        }
    }

    /// [`Peer::shutdown`], finished before returning: the child gets `grace` to exit on EOF,
    /// then its process group is killed.
    pub fn shutdown_blocking(&self, grace: Duration) {
        let deadline = Instant::now() + grace;
        self.shutdown();
        self.stop_by(deadline);
    }

    /// Kill the child and its process group now (no-op for stream peers).
    pub fn kill(&self) {
        let _ = self.inner.out.send(Outgoing::CloseInput);
        if let Some(child) = self
            .inner
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            child.kill();
        }
    }

    fn lock_pending(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, Pending>> {
        self.inner.pending.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The peers with a process behind them, so quitting can stop them all ([`stop_all`]) whether
/// or not whoever held them is still there.
static LIVE: Mutex<Vec<Weak<Inner>>> = Mutex::new(Vec::new());

fn register(inner: &Arc<Inner>) {
    if inner.pid.is_none() && inner.stop.is_none() {
        return;
    }
    let mut live = LIVE.lock().unwrap_or_else(|p| p.into_inner());
    live.retain(|w| w.strong_count() > 0);
    live.push(Arc::downgrade(inner));
}

/// Stop every peer's process, for when the app quits: each is told to exit (stdin closed),
/// then all share one `grace` to do so before what is left is killed with its process group.
/// Returns when they are gone. A peer whose owner was dropped already (its own stop is
/// scheduled seconds ahead, on a thread the exiting process would not wait for) is stopped
/// here too.
pub fn stop_all(grace: Duration) {
    let peers: Vec<Arc<Inner>> = LIVE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    let deadline = Instant::now() + grace;
    for inner in &peers {
        close_input(inner);
    }
    for inner in &peers {
        stop_by(inner, deadline);
        if let Some(stop) = &inner.stop {
            stop.stop_by(deadline);
        }
    }
}

fn close_input(inner: &Inner) {
    let _ = inner.out.send(Outgoing::CloseInput);
    if let Some(stop) = &inner.stop {
        stop.close();
    }
}

fn shutdown(inner: &Arc<Inner>) {
    close_input(inner);
    if inner.pid.is_none() && inner.stop.is_none() {
        return;
    }
    let inner = inner.clone();
    let _ = thread::Builder::new()
        .name("jsonrpc-shutdown".into())
        .spawn(move || {
            let deadline = Instant::now() + SHUTDOWN_GRACE;
            stop_by(&inner, deadline);
            if let Some(stop) = &inner.stop {
                stop.stop_by(deadline);
            }
        });
}

/// Wait until `deadline` for the child to exit, then kill its process group.
fn stop_by(inner: &Inner, deadline: Instant) {
    loop {
        let mut guard = inner.child.lock().unwrap_or_else(|p| p.into_inner());
        let Some(child) = guard.as_mut() else { return };
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if Instant::now() >= deadline => {
                child.kill();
                return;
            }
            Ok(None) => {}
        }
        drop(guard);
        thread::sleep(Duration::from_millis(20));
    }
}

/// What [`read_line`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum LineRead {
    Eof,
    Line,
    /// A line longer than [`MAX_LINE_BYTES`], skipped to its end.
    TooLong,
}

/// Read one line into `buf`. A line longer than [`MAX_LINE_BYTES`] calls `too_long` as soon as
/// it passes the cap, then is read to its end without being kept. Bytes are kept as they came:
/// a line that is not UTF-8 is the caller's to decode, never the end of the stream.
pub fn read_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    too_long: impl FnOnce(),
) -> io::Result<LineRead> {
    buf.clear();
    let n = reader
        .by_ref()
        .take(MAX_LINE_BYTES as u64 + 1)
        .read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(LineRead::Eof);
    }
    if buf.len() <= MAX_LINE_BYTES || buf.last() == Some(&b'\n') {
        return Ok(LineRead::Line);
    }
    buf.clear();
    too_long();
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => {
                reader.consume(i + 1);
                break;
            }
            None => {
                let len = chunk.len();
                reader.consume(len);
            }
        }
    }
    Ok(LineRead::TooLong)
}

/// Queue `line` for the writer without ever blocking the caller. Every queued line's bytes
/// are reserved against `out_bytes`; past [`MAX_OUTBOUND_QUEUE_BYTES`] the peer closes.
fn enqueue_line(inner: &Arc<Inner>, line: String) -> bool {
    if inner.out_overflowed.load(Ordering::SeqCst) {
        return false;
    }
    let bytes = line.len() + 1;
    let reserved = inner
        .out_bytes
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
            cur.checked_add(bytes)
                .filter(|next| *next <= MAX_OUTBOUND_QUEUE_BYTES)
        });
    if reserved.is_err() {
        inner.out_overflowed.store(true, Ordering::SeqCst);
        close_on_overflow(inner);
        return false;
    }
    if inner.out.send(Outgoing::Line(line)).is_err() {
        inner.out_bytes.fetch_sub(bytes, Ordering::SeqCst);
        return false;
    }
    true
}

/// Close the peer after an outbound queue overflow, off the calling thread (a slow child or
/// bridge close can block). The writer sees `out_overflowed` and drops the queued lines as
/// soon as it wakes.
fn close_on_overflow(inner: &Arc<Inner>) {
    let _ = inner.out.send(Outgoing::CloseInput);
    let inner = inner.clone();
    let _ = thread::Builder::new()
        .name("jsonrpc-overflow-close".into())
        .spawn(move || {
            if let Some(stop) = &inner.stop {
                stop.close();
            }
            if let Some(child) = inner
                .child
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_mut()
            {
                child.kill();
            }
        });
}

fn write_loop(mut writer: impl Write, rx: mpsc::Receiver<Outgoing>, inner: Weak<Inner>) {
    while let Ok(msg) = rx.recv() {
        let inner = inner.upgrade();
        if let Some(inner) = &inner
            && inner.out_overflowed.load(Ordering::SeqCst)
        {
            return;
        }
        match msg {
            Outgoing::Line(line) => {
                if let Some(inner) = &inner {
                    inner.out_bytes.fetch_sub(line.len() + 1, Ordering::SeqCst);
                }
                let ok = writer
                    .write_all(line.as_bytes())
                    .and_then(|_| writer.write_all(b"\n"))
                    .and_then(|_| writer.flush());
                if let Err(err) = ok {
                    tracing::debug!(%err, "jsonrpc write failed; stopping writer");
                    return;
                }
            }
            Outgoing::Flush(done) => {
                let _ = done.send(());
            }
            Outgoing::CloseInput => return,
        }
    }
}

fn read_loop(reader: impl Read, inner: Arc<Inner>, events: async_channel::Sender<Incoming>) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        let too_long = || {
            inner.malformed.fetch_add(1, Ordering::SeqCst);
            tracing::warn!("skipping a line longer than {MAX_LINE_BYTES} bytes");
        };
        match read_line(&mut reader, &mut buf, too_long) {
            Ok(LineRead::Eof) => break,
            Ok(LineRead::Line) => {}
            Ok(LineRead::TooLong) => continue,
            Err(err) => {
                tracing::debug!(%err, "jsonrpc read failed");
                break;
            }
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match Message::parse(line) {
            Ok(Message::Request { id, method, params }) => {
                let responder = Responder {
                    id,
                    inner: Arc::downgrade(&inner),
                    answered: false,
                };
                let _ = events.send_blocking(Incoming::Request {
                    method,
                    params,
                    responder,
                });
            }
            Ok(Message::Notification { method, params }) => {
                let _ = events.send_blocking(Incoming::Notification { method, params });
            }
            Ok(Message::Response { id, result }) => {
                let pending = inner
                    .pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&id);
                match pending {
                    Some(Pending::Future(tx)) => {
                        let _ = tx.send(result.map_err(CallError::Rpc));
                    }
                    Some(Pending::InBand) => {
                        let _ = events.send_blocking(Incoming::Response { id, result });
                    }
                    None => tracing::warn!(%id, "response to an unknown request"),
                }
            }
            Err(err) => {
                inner.malformed.fetch_add(1, Ordering::SeqCst);
                let shown: String = line.chars().take(200).collect();
                tracing::warn!(%err, line = %shown, "skipping a line that is not JSON-RPC");
            }
        }
    }
    let pending: Vec<_> = {
        let mut pending = inner.pending.lock().unwrap_or_else(|p| p.into_inner());
        inner.closed.store(true, Ordering::SeqCst);
        pending.drain().collect()
    };
    for (id, p) in pending {
        match p {
            Pending::Future(tx) => {
                let _ = tx.send(Err(CallError::Closed));
            }
            Pending::InBand => {
                let answer = Incoming::Response {
                    id,
                    result: Err(RpcError::new(CONNECTION_CLOSED, "the connection closed")),
                };
                lock(&inner.closing).queue.push_back(answer);
            }
        }
    }
    let exit = wait_for_exit(&inner);
    // The stderr thread finishes when the child's stderr closes, normally right after exit.
    let deadline = Instant::now() + Duration::from_millis(500);
    while !inner.stderr_done.load(Ordering::SeqCst) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    let stderr_tail = inner
        .stderr
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .text();
    lock(&inner.closing)
        .queue
        .push_back(Incoming::Closed(CloseInfo {
            exit,
            stderr_tail,
            malformed_lines: inner.malformed.load(Ordering::SeqCst),
        }));
    deliver_closing(&inner, &events);
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// How long to wait before trying a full event channel again: 1 ms, doubling up to 64 ms, so
/// a receiver that is held but never drained costs a few wakeups a second, not a thousand.
struct Backoff(Duration);

impl Backoff {
    const MAX: Duration = Duration::from_millis(64);

    fn new() -> Self {
        Self(Duration::from_millis(1))
    }

    fn wait(&mut self) -> Duration {
        let wait = self.0;
        self.0 = (wait * 2).min(Self::MAX);
        wait
    }
}

/// Send what is owed after the close, `Closed` last, without blocking while a request may
/// still slip an answer in ahead of it.
fn deliver_closing(inner: &Inner, events: &async_channel::Sender<Incoming>) {
    let mut backoff = Backoff::new();
    loop {
        let mut closing = lock(&inner.closing);
        let Some(next) = closing.queue.pop_front() else {
            closing.delivered = true;
            return;
        };
        let last = matches!(next, Incoming::Closed(_));
        match events.try_send(next) {
            Ok(()) if last => {
                closing.delivered = true;
                return;
            }
            Ok(()) => backoff = Backoff::new(),
            Err(async_channel::TrySendError::Full(next)) => {
                closing.queue.push_front(next);
                drop(closing);
                thread::sleep(backoff.wait());
            }
            Err(async_channel::TrySendError::Closed(_)) => {
                closing.delivered = true;
                return;
            }
        }
    }
}

fn wait_for_exit(inner: &Inner) -> Option<ExitInfo> {
    let deadline = Instant::now() + SHUTDOWN_GRACE;
    loop {
        {
            let mut guard = inner.child.lock().unwrap_or_else(|p| p.into_inner());
            let child = guard.as_mut()?;
            match child.try_wait() {
                Ok(Some(status)) => return Some(exit_info(status)),
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn exit_info(status: std::process::ExitStatus) -> ExitInfo {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    ExitInfo {
        code: status.code(),
        signal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_channel_is_retried_less_and_less_often() {
        let mut backoff = Backoff::new();
        let waits: Vec<u128> = (0..9).map(|_| backoff.wait().as_millis()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 64, 64, 64]);
        assert_eq!(Backoff::new().wait(), Duration::from_millis(1));
    }
}
