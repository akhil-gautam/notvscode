//! The running extension host: a Node program in a process group of its own, which connects back
//! over a socket only this user can reach.
use crate::{
    actors::{host_actor, main_actor},
    frame::{ACK, Decoder, Frame, REGULAR},
    message::{Arg, Message, Reply},
};
use futures::channel::oneshot;
use nv_process::GroupChild;
use serde_json::Value;
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// How long the host may take from its start to its first word.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long it may take to let its extensions clean up before it is killed.
const STOP_LIMIT: Duration = Duration::from_secs(3);
/// Requests waiting for the editor; when they are this many the host waits too.
const WAITING_REQUESTS: usize = 4096;

/// The one-byte messages of the handshake.
const INITIALIZED: [u8; 1] = [1];
const READY: [u8; 1] = [2];
const TERMINATE: [u8; 1] = [3];

/// What to start.
pub struct Launch {
    /// The Node program.
    pub node: PathBuf,
    /// The folder with VS Code's `out` folder.
    pub root: PathBuf,
    pub cwd: PathBuf,
    /// The whole environment: nothing of the editor's own is passed on besides.
    pub env: Vec<(OsString, OsString)>,
    /// `IExtensionHostInitData`.
    pub init: Value,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("the extension host could not be started: {0}")]
    Io(#[from] io::Error),
    #[error("the extension host ended while it was starting: {0}")]
    Ended(String),
    #[error("the extension host did not answer in time")]
    Slow,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CallError {
    #[error("the extension host is not running")]
    Closed,
    #[error("the extension host has no `{0}`")]
    NoSuchActor(String),
    #[error("{}", .0.as_ref().and_then(|e| e["message"].as_str()).unwrap_or("the call failed"))]
    Failed(Option<Value>),
}

/// What comes from the host, in order.
pub enum Event {
    Request(Request),
    /// The connection is over; nothing follows.
    Closed,
}

/// An extension's call into the editor.
pub struct Request {
    /// The editor's function group, such as `MainThreadCommands`.
    pub actor: &'static str,
    pub method: String,
    pub args: Vec<Arg>,
    pub responder: Responder,
}

/// Answers one request. Dropped without an answer it says "done, nothing to return", so a
/// function the editor does not have never leaves an extension waiting.
pub struct Responder {
    shared: Arc<Shared>,
    req: u32,
    cancelled: Arc<AtomicBool>,
    done: bool,
}

impl Responder {
    pub fn reply(mut self, reply: Reply) {
        self.finish(reply);
    }

    /// Whether the extension no longer wants the answer.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn finish(&mut self, reply: Reply) {
        if !std::mem::replace(&mut self.done, true) {
            lock(&self.shared.serving).remove(&self.req);
            self.shared.send(&Message::Reply(self.req, reply));
        }
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.finish(Reply::Empty);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

type Waiting = HashMap<u32, oneshot::Sender<Result<Reply, CallError>>>;

struct Shared {
    /// Frames on their way out. `None` once the connection is over.
    out: Mutex<Option<Outbox>>,
    /// The last frame that came in.
    received: AtomicU32,
    next_call: AtomicU32,
    /// Our calls without an answer. `None` once none can come.
    waiting: Mutex<Option<Waiting>>,
    /// The host's calls we have not answered.
    serving: Mutex<HashMap<u32, Arc<AtomicBool>>>,
}

struct Outbox {
    last_id: u32,
    tx: std::sync::mpsc::Sender<Vec<u8>>,
}

impl Shared {
    fn send_bytes(&self, data: Vec<u8>) -> bool {
        // Numbered and queued under one lock, so frames leave in the order of their numbers.
        let mut out = lock(&self.out);
        let Some(out) = out.as_mut() else {
            return false;
        };
        out.last_id = out.last_id.wrapping_add(1);
        let frame = Frame {
            kind: REGULAR,
            id: out.last_id,
            ack: self.received.load(Ordering::Relaxed),
            data,
        };
        out.tx.send(frame.encode()).is_ok()
    }

    fn send(&self, message: &Message) -> bool {
        self.send_bytes(message.encode())
    }

    fn acknowledge(&self, id: u32) {
        self.received.store(id, Ordering::Relaxed);
        if let Some(out) = lock(&self.out).as_ref() {
            let frame = Frame {
                kind: ACK,
                id: 0,
                ack: id,
                data: Vec::new(),
            };
            let _ = out.tx.send(frame.encode());
        }
    }

    fn close(&self) {
        *lock(&self.out) = None;
        // Dropping the senders ends every wait.
        *lock(&self.waiting) = None;
        for cancelled in lock(&self.serving).values() {
            cancelled.store(true, Ordering::Relaxed);
        }
    }
}

/// A started extension host. Dropping it asks it to stop, and kills what is left soon after.
pub struct Host {
    shared: Arc<Shared>,
    child: Option<GroupChild>,
}

impl Host {
    /// Starts the host and waits until it has taken `launch.init` (off the window thread).
    pub fn start(launch: Launch) -> Result<(Host, async_channel::Receiver<Event>), StartError> {
        // A folder of this user alone: no one else can connect in the host's place.
        let dir = tempfile::Builder::new().prefix("nv-eh").tempdir()?;
        let socket = dir.path().join("s");
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let messages = launch.root.join("out/nls.messages.json");
        let nls = serde_json::json!({
            "userLocale": "en", "osLocale": "en", "resolvedLanguage": "en",
            "defaultMessagesFile": messages,
        });
        let mut cmd = Command::new(&launch.node);
        cmd.arg(launch.root.join("out/bootstrap-fork.js"))
            .arg("--type=extensionHost")
            .current_dir(&launch.cwd)
            .env_clear()
            .envs(launch.env)
            .env(
                "VSCODE_ESM_ENTRYPOINT",
                "vs/workbench/api/node/extensionHostProcess",
            )
            .env("VSCODE_HANDLES_UNCAUGHT_ERRORS", "true")
            .env("VSCODE_NLS_CONFIG", nls.to_string())
            .env("VSCODE_EXTHOST_IPC_HOOK", &socket)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = nv_process::spawn(&mut cmd)?;
        let last_words = Arc::new(Mutex::new(String::new()));
        if let Some(out) = child.take_stdout() {
            log_lines("nv-eh-stdout", out, None)?;
        }
        if let Some(err) = child.take_stderr() {
            log_lines("nv-eh-stderr", err, Some(last_words.clone()))?;
        }

        let deadline = Instant::now() + START_LIMIT;
        let ended = || StartError::Ended(lock(&last_words).trim().to_string());
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
            if child.try_wait()?.is_some() {
                // Its last words may still be on their way through the pipe.
                thread::sleep(Duration::from_millis(50));
                return Err(ended());
            }
            if Instant::now() > deadline {
                return Err(StartError::Slow);
            }
            thread::sleep(Duration::from_millis(5));
        };
        stream.set_nonblocking(false)?;

        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Shared {
            out: Mutex::new(Some(Outbox { last_id: 0, tx })),
            received: AtomicU32::new(0),
            next_call: AtomicU32::new(0),
            waiting: Mutex::new(Some(HashMap::new())),
            serving: Mutex::new(HashMap::new()),
        });
        let mut writer = stream.try_clone()?;
        thread::Builder::new()
            .name("nv-eh-write".into())
            .spawn(move || {
                while let Ok(bytes) = rx.recv() {
                    if writer.write_all(&bytes).is_err() {
                        break;
                    }
                }
                let _ = writer.shutdown(std::net::Shutdown::Both);
            })?;

        let mut input = Input {
            stream,
            decoder: Decoder::default(),
        };
        let mut expect = |want: [u8; 1]| -> Result<(), StartError> {
            let left = deadline.saturating_duration_since(Instant::now());
            input
                .stream
                .set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
            match input.next(&shared) {
                Ok(Some(data)) if data == want => Ok(()),
                Ok(Some(_)) => Err(StartError::Ended("an unexpected first message".into())),
                Ok(None) => Err(ended()),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    Err(StartError::Slow)
                }
                Err(e) => Err(e.into()),
            }
        };
        expect(READY)?;
        shared.send_bytes(launch.init.to_string().into_bytes());
        expect(INITIALIZED)?;
        input.stream.set_read_timeout(None)?;

        let (events, incoming) = async_channel::bounded(WAITING_REQUESTS);
        let reading = shared.clone();
        thread::Builder::new()
            .name("nv-eh-read".into())
            .spawn(move || {
                // The socket's folder goes when the connection does.
                let _dir = dir;
                if let Err(e) = read_all(&mut input, &reading, &events) {
                    tracing::warn!(%e, "the extension host's connection failed");
                }
                reading.close();
                let _ = events.send_blocking(Event::Closed);
            })?;
        let child = Some(child);
        Ok((Host { shared, child }, incoming))
    }

    /// Calls `method` of the host's function group `actor`. The answer comes through the
    /// returned future; dropping it does not stop the call.
    pub fn call(
        &self,
        actor: &str,
        method: &str,
        args: Vec<Arg>,
    ) -> impl Future<Output = Result<Reply, CallError>> + Send + 'static {
        self.send_call(actor, method, args, false).1
    }

    /// [`call`](Self::call) for a function that takes a cancellation token last (it is not one
    /// of `args`). The number is for [`cancel`](Self::cancel).
    pub fn call_cancellable(
        &self,
        actor: &str,
        method: &str,
        args: Vec<Arg>,
    ) -> (
        u32,
        impl Future<Output = Result<Reply, CallError>> + Send + 'static,
    ) {
        self.send_call(actor, method, args, true)
    }

    pub fn cancel(&self, call: u32) {
        self.shared.send(&Message::Cancel(call));
    }

    fn send_call(
        &self,
        actor: &str,
        method: &str,
        args: Vec<Arg>,
        cancellable: bool,
    ) -> (
        u32,
        impl Future<Output = Result<Reply, CallError>> + Send + 'static,
    ) {
        let req = self.shared.next_call.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        match host_actor(actor) {
            None => {
                let _ = tx.send(Err(CallError::NoSuchActor(actor.to_string())));
            }
            Some(actor) => {
                // Registered first: the answer can be back before `send` returns. A closed
                // connection drops `tx`, which the wait below reads as `Closed`.
                if let Some(waiting) = lock(&self.shared.waiting).as_mut() {
                    waiting.insert(req, tx);
                }
                self.shared.send(&Message::Request {
                    req,
                    actor,
                    method: method.to_string(),
                    args,
                    cancellable,
                });
            }
        }
        (
            req,
            async move { rx.await.unwrap_or(Err(CallError::Closed)) },
        )
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(GroupChild::id)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shared.send_bytes(TERMINATE.to_vec());
        let Some(mut child) = self.child.take() else {
            return;
        };
        let shared = self.shared.clone();
        // Its extensions get a moment to clean up, but the window does not wait for them. When
        // the app itself ends first, the closed socket ends the host.
        let wait = move || {
            let deadline = Instant::now() + STOP_LIMIT;
            while Instant::now() < deadline && matches!(child.try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(20));
            }
            shared.close();
            drop(child);
        };
        let _ = thread::Builder::new().name("nv-eh-stop".into()).spawn(wait);
    }
}

struct Input {
    stream: UnixStream,
    decoder: Decoder,
}

impl Input {
    /// The next message's bytes; `None` at the end.
    fn next(&mut self, shared: &Shared) -> io::Result<Option<Vec<u8>>> {
        let mut buf = [0u8; 64 * 1024];
        loop {
            while let Some(frame) = self.decoder.next_frame().map_err(io::Error::other)? {
                if frame.kind == REGULAR {
                    shared.acknowledge(frame.id);
                    return Ok(Some(frame.data));
                }
            }
            match self.stream.read(&mut buf) {
                Ok(0) => return Ok(None),
                Ok(n) => self.decoder.push(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}

fn read_all(
    input: &mut Input,
    shared: &Arc<Shared>,
    events: &async_channel::Sender<Event>,
) -> io::Result<()> {
    while let Some(data) = input.next(shared)? {
        // One message that makes no sense is left out; the frames around it still hold.
        let message = match Message::decode(&data) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(%e, "a message of the extension host was not understood");
                continue;
            }
        };
        match message {
            Message::Request {
                req,
                actor,
                method,
                args,
                ..
            } => {
                shared.send(&Message::Acknowledged(req));
                let cancelled = Arc::new(AtomicBool::new(false));
                lock(&shared.serving).insert(req, cancelled.clone());
                let responder = Responder {
                    shared: shared.clone(),
                    req,
                    cancelled,
                    done: false,
                };
                let Some(actor) = main_actor(actor) else {
                    responder.reply(Reply::Error(None));
                    continue;
                };
                let request = Request {
                    actor,
                    method,
                    args,
                    responder,
                };
                if events.send_blocking(Event::Request(request)).is_err() {
                    return Ok(());
                }
            }
            Message::Acknowledged(_) => {}
            Message::Cancel(req) => {
                if let Some(cancelled) = lock(&shared.serving).get(&req) {
                    cancelled.store(true, Ordering::Relaxed);
                }
            }
            Message::Reply(req, reply) => {
                let tx = lock(&shared.waiting).as_mut().and_then(|w| w.remove(&req));
                if let Some(tx) = tx {
                    let _ = tx.send(match reply {
                        Reply::Error(e) => Err(CallError::Failed(e)),
                        reply => Ok(reply),
                    });
                }
            }
        }
    }
    Ok(())
}

/// Logs what the host prints, and keeps the end of it in `tail`.
fn log_lines(
    name: &str,
    from: impl Read + Send + 'static,
    tail: Option<Arc<Mutex<String>>>,
) -> io::Result<()> {
    const TAIL: usize = 4096;
    let run = move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        loop {
            line.clear();
            // A line without an end is taken in parts.
            match (&mut from).take(64 * 1024).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&line);
            tracing::debug!(target: "exthost", "{}", text.trim_end());
            if let Some(tail) = &tail {
                let mut tail = lock(tail);
                tail.push_str(&text);
                let cut = tail.len().saturating_sub(TAIL);
                let cut = (cut..=tail.len()).find(|i| tail.is_char_boundary(*i));
                tail.drain(..cut.unwrap_or(0));
            }
        }
    };
    thread::Builder::new().name(name.into()).spawn(run)?;
    Ok(())
}
