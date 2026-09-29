//! A JSON-RPC 2.0 peer over newline-delimited streams: a child process's stdio, or any
//! `Read`/`Write` pair.
//!
//! Three threads per peer: the reader parses stdout line by line and routes each message, the
//! writer owns stdin behind an unbounded channel (callers never block on a full pipe), and for
//! a child process a third keeps the tail of stderr.
use crate::message::{Message, RequestId, RpcError};
use futures::channel::oneshot;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    io::{self, BufRead, BufReader, Read, Write},
    pin::Pin,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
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
    out: mpsc::Sender<Outgoing>,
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
        let _ = self.out.send(Outgoing::Line(line));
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
            let _ = self.out.send(Outgoing::Line(line));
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

struct Inner {
    out: mpsc::Sender<Outgoing>,
    pending: Mutex<HashMap<RequestId, Pending>>,
    next_id: AtomicI64,
    child: Mutex<Option<Child>>,
    pid: Option<u32>,
    stderr: Arc<Mutex<Tail>>,
    stderr_done: Arc<AtomicBool>,
    /// Set by the reader, under the `pending` lock, when the other side's output ends.
    closed: AtomicBool,
    malformed: AtomicUsize,
    events: async_channel::Sender<Incoming>,
}

/// One JSON-RPC connection. Cheap to clone; every clone talks to the same peer.
#[derive(Clone)]
pub struct Peer {
    inner: Arc<Inner>,
}

impl Peer {
    /// Run the peer over a pair of streams (tests, in-process agents).
    pub fn from_streams(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
    ) -> (Peer, async_channel::Receiver<Incoming>) {
        Self::start(reader, writer, None, None)
    }

    /// Spawn `command` with piped stdio and speak JSON-RPC over it.
    pub fn spawn(mut command: Command) -> io::Result<(Peer, async_channel::Receiver<Incoming>)> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        let stderr = child.stderr.take();
        Ok(Self::start(stdout, stdin, Some(child), stderr))
    }

    fn start(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        child: Option<Child>,
        stderr: Option<std::process::ChildStderr>,
    ) -> (Peer, async_channel::Receiver<Incoming>) {
        let (out_tx, out_rx) = mpsc::channel::<Outgoing>();
        let (events_tx, events_rx) = async_channel::unbounded();
        let tail = Arc::new(Mutex::new(Tail::default()));
        let stderr_done = Arc::new(AtomicBool::new(stderr.is_none()));
        let inner = Arc::new(Inner {
            out: out_tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicI64::new(0),
            pid: child.as_ref().map(|c| c.id()),
            child: Mutex::new(child),
            stderr: tail.clone(),
            stderr_done: stderr_done.clone(),
            closed: AtomicBool::new(false),
            malformed: AtomicUsize::new(0),
            events: events_tx.clone(),
        });
        thread::Builder::new()
            .name("jsonrpc-writer".into())
            .spawn(move || write_loop(writer, out_rx))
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
        (Peer { inner }, events_rx)
    }

    fn next_id(&self) -> RequestId {
        RequestId::Number(self.inner.next_id.fetch_add(1, Ordering::SeqCst))
    }

    fn send(&self, message: Message) {
        let _ = self.inner.out.send(Outgoing::Line(message.to_line()));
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
    /// code [`CONNECTION_CLOSED`] (delivered before [`Incoming::Closed`]).
    pub fn send_request(&self, method: &str, params: Value) -> RequestId {
        let id = self.next_id();
        {
            let mut pending = self.lock_pending();
            if self.is_closed() {
                let _ = self.inner.events.try_send(Incoming::Response {
                    id: id.clone(),
                    result: Err(RpcError::new(CONNECTION_CLOSED, "the connection closed")),
                });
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

    /// The end of the child's stderr so far.
    pub fn stderr_tail(&self) -> String {
        self.inner
            .stderr
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .text()
    }

    /// Close the child's stdin (most agents exit on EOF), then kill it if it is still running
    /// after [`SHUTDOWN_GRACE`]. Returns immediately.
    pub fn shutdown(&self) {
        let _ = self.inner.out.send(Outgoing::CloseInput);
        let inner = self.inner.clone();
        let _ = thread::Builder::new()
            .name("jsonrpc-shutdown".into())
            .spawn(move || {
                let deadline = Instant::now() + SHUTDOWN_GRACE;
                loop {
                    let mut guard = inner.child.lock().unwrap_or_else(|p| p.into_inner());
                    let Some(child) = guard.as_mut() else { return };
                    match child.try_wait() {
                        Ok(Some(_)) | Err(_) => return,
                        Ok(None) if Instant::now() >= deadline => {
                            let _ = child.kill();
                            return;
                        }
                        Ok(None) => {}
                    }
                    drop(guard);
                    thread::sleep(Duration::from_millis(20));
                }
            });
    }

    /// Kill the child now (no-op for stream peers).
    pub fn kill(&self) {
        let _ = self.inner.out.send(Outgoing::CloseInput);
        if let Some(child) = self
            .inner
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            let _ = child.kill();
        }
    }

    fn lock_pending(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, Pending>> {
        self.inner.pending.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn write_loop(mut writer: impl Write, rx: mpsc::Receiver<Outgoing>) {
    while let Ok(msg) = rx.recv() {
        match msg {
            Outgoing::Line(line) => {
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
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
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
                    out: inner.out.clone(),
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
                let _ = events.send_blocking(Incoming::Response {
                    id,
                    result: Err(RpcError::new(CONNECTION_CLOSED, "the connection closed")),
                });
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
    let _ = events.send_blocking(Incoming::Closed(CloseInfo {
        exit,
        stderr_tail,
        malformed_lines: inner.malformed.load(Ordering::SeqCst),
    }));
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
