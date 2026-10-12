//! One running language server: an `async-lsp` main loop on its own thread over the
//! server's stdio, the `initialize` handshake, typed requests and notifications (lsp-types
//! 0.97 bridged into async-lsp's untyped loop), and every message the server sends turned
//! into a [`ServerEvent`] on the owner's channel.
//!
//! Nothing a server sends can stop the connection except closing it: notifications and
//! requests are routed by method name and parsed here, so a malformed or unknown message is
//! logged and skipped. When the connection ends (the server exited or crashed) the owner gets
//! [`ServerEvent::Exited`] with the exit status and the end of stderr.
use crate::dynamic::Registrations;
use crate::launch::{Launcher, ServerCommand, Transport};
use async_lsp::{AnyNotification, AnyRequest, ErrorCode, MainLoop, ResponseError, ServerSocket};
use futures::{FutureExt, channel::oneshot};
use lsp_types::{
    ApplyWorkspaceEditParams, ApplyWorkspaceEditResponse, ClientCapabilities, ClientInfo,
    ConfigurationParams, InitializeParams, InitializeResult, LogMessageParams, MessageActionItem,
    ProgressParams, PublishDiagnosticsParams, ShowMessageParams, ShowMessageRequestParams,
    WorkspaceFolder,
    notification::{Exit, Initialized, Notification},
    request::{Request, Shutdown},
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    future::Future,
    io::{BufRead, BufReader, Read},
    marker::PhantomData,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// How long `shutdown` may take, and how long an exited server's process may take to go,
/// before it is killed (vscode-languageclient's stop timeout).
pub const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// How long quitting waits for the servers to stop: the extension host's deactivation
/// race (`Promise.race([timeout(5e3), deactivateAll])` in `ExtensionHostMain.terminate`).
pub const QUIT_WAIT: Duration = Duration::from_secs(5);

/// How many [`LanguageServer::stop`] threads are still running.
static STOPPING: (Mutex<usize>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());

struct StopGuard;

impl StopGuard {
    fn new() -> Self {
        *STOPPING.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        StopGuard
    }
}

impl Drop for StopGuard {
    fn drop(&mut self) {
        *STOPPING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        STOPPING.1.notify_all();
    }
}

/// Wait until every server being stopped has exited, or `timeout` has passed (the app
/// is quitting and would otherwise leave them running). Whether all of them did.
pub fn wait_for_stops(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut count = STOPPING.0.lock().unwrap_or_else(|e| e.into_inner());
    while *count > 0 {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        count = STOPPING
            .1
            .wait_timeout(count, left)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    true
}
/// How much of stderr [`ExitInfo::stderr_tail`] keeps.
pub const STDERR_TAIL_BYTES: usize = 8 * 1024;
/// Lines of log (`window/logMessage` and stderr) a server keeps for [`LanguageServer::log`].
pub const LOG_LINES: usize = 1000;
/// How long a line of that log may be; the rest of a longer one is dropped.
pub const LOG_LINE_BYTES: usize = 8 * 1024;
/// How much of a stderr line is read; a little more than is kept.
const STDERR_LINE_READ: usize = LOG_LINE_BYTES + 16;
/// How long a request may go unanswered before it is given up on and the server is told to
/// cancel it. VS Code's language client has no limit; this only keeps a server that never
/// answers from leaving a feature waiting for good.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Identifies a server instance to its owner; a restarted server gets a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerId(pub u64);

/// A reply the owner gives to a server's request. Dropping it answers with the request's
/// default (`null`s for configuration, `applied: false` for an edit).
#[derive(Debug)]
pub struct Reply<T>(oneshot::Sender<T>);

impl<T> Reply<T> {
    pub fn send(self, value: T) {
        let _ = self.0.send(value);
    }
}

/// A request from the server the owner must answer.
#[derive(Debug)]
pub enum ServerRequest {
    Configuration(ConfigurationParams, Reply<Vec<Value>>),
    ApplyEdit(ApplyWorkspaceEditParams, Reply<ApplyWorkspaceEditResponse>),
    ShowMessage(ShowMessageRequestParams, Reply<Option<MessageActionItem>>),
}

/// Why the connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    /// The process's exit code; `None` when it was killed by a signal, or for an in-process
    /// server.
    pub code: Option<i32>,
    /// The owner asked the server to stop (`shutdown` then `exit`).
    pub requested: bool,
    /// A protocol or I/O error that ended the connection (not a plain end of output).
    pub error: Option<String>,
    /// The last [`STDERR_TAIL_BYTES`] of stderr.
    pub stderr_tail: String,
}

#[derive(Debug)]
pub enum ServerEvent {
    Initialized(Box<InitializeResult>),
    InitializeFailed(String),
    Diagnostics(PublishDiagnosticsParams),
    Log(LogMessageParams),
    ShowMessage(ShowMessageParams),
    Progress(ProgressParams),
    /// `workspace/semanticTokens/refresh` and its siblings: the method name.
    Refresh(String),
    /// `client/registerCapability` or `client/unregisterCapability` changed what the server
    /// offers (see [`LanguageServer::registrations`]).
    RegistrationsChanged,
    Request(ServerRequest),
    Exited(ExitInfo),
    /// Not from a server: the login shell's environment has been read (see
    /// [`crate::shell_env`]), so the servers that waited for it can start.
    EnvironmentReady,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum RequestError {
    #[error("the language server is not running")]
    Stopped,
    /// No reply within the limit; the server was told to cancel.
    #[error("the language server did not answer in time")]
    TimedOut,
    #[error("{message}")]
    Response { code: i32, message: String },
    #[error("bad reply from the language server: {0}")]
    Protocol(String),
}

impl RequestError {
    /// `ContentModified` or `ServerCancelled`: the result is stale, ask again later (VS Code
    /// shows nothing for these).
    pub fn is_cancelled(&self) -> bool {
        matches!(self, RequestError::Response { code, .. } if *code == -32801 || *code == -32802 || *code == -32800)
    }

    /// The server's own message for a refused request (VS Code shows it as the reason).
    pub fn server_message(&self) -> Option<&str> {
        match self {
            RequestError::Response { message, .. } if !message.trim().is_empty() => Some(message),
            _ => None,
        }
    }
}

impl From<async_lsp::Error> for RequestError {
    fn from(e: async_lsp::Error) -> Self {
        match e {
            async_lsp::Error::ServiceStopped | async_lsp::Error::Eof => RequestError::Stopped,
            async_lsp::Error::Response(r) => RequestError::Response {
                code: r.code.0,
                message: r.message,
            },
            other => RequestError::Protocol(other.to_string()),
        }
    }
}

/// A request type of lsp-types 0.97 as async-lsp's (lsp-types 0.95) request trait.
pub(crate) struct Req<R>(PhantomData<R>);
impl<R: Request> async_lsp::lsp_types::request::Request for Req<R> {
    type Params = R::Params;
    type Result = R::Result;
    const METHOD: &'static str = R::METHOD;
}

pub(crate) struct Note<N>(PhantomData<N>);
impl<N: Notification> async_lsp::lsp_types::notification::Notification for Note<N> {
    type Params = N::Params;
    const METHOD: &'static str = N::METHOD;
}

/// Ends the main loop (after `exit`, when the server keeps its output open).
struct Stop;

type Events = async_channel::Sender<(ServerId, ServerEvent)>;

struct RouterState {
    id: ServerId,
    events: Events,
    log: Log,
    folders: Vec<WorkspaceFolder>,
    registrations: Arc<Mutex<Registrations>>,
    /// Keeps the loop's event channel open for as long as the loop runs.
    _socket: ServerSocket,
}

impl RouterState {
    fn send(&self, event: ServerEvent) {
        let _ = self.events.try_send((self.id, event));
    }
}

/// One line of a server's log: stderr (no level) or a `window/logMessage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub level: Option<lsp_types::MessageType>,
    pub text: String,
}

#[derive(Default)]
struct LogRing {
    lines: VecDeque<LogLine>,
    /// Lines ever pushed, so a reader can ask for what came after the last it saw.
    total: u64,
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<LogRing>>);

impl Log {
    fn push(&self, line: String) {
        self.push_at(None, line);
    }

    fn push_at(&self, level: Option<lsp_types::MessageType>, mut text: String) {
        if text.len() > LOG_LINE_BYTES {
            let mut cut = LOG_LINE_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str("...");
        }
        let mut ring = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if ring.lines.len() == LOG_LINES {
            ring.lines.pop_front();
        }
        ring.lines.push_back(LogLine { level, text });
        ring.total += 1;
    }
}

pub struct LanguageServer {
    id: ServerId,
    name: String,
    socket: ServerSocket,
    /// The id the loop gives the next request (see [`crate::pending`]).
    next_id: Arc<Mutex<i32>>,
    /// Milliseconds a request may go unanswered.
    request_timeout_ms: Arc<std::sync::atomic::AtomicU64>,
    timers: crate::pending::Timers,
    log: Log,
    registrations: Arc<Mutex<Registrations>>,
    child: Option<Arc<Mutex<nv_process::GroupChild>>>,
    stopping: Arc<Mutex<bool>>,
}

impl std::fmt::Debug for LanguageServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanguageServer")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish()
    }
}

/// What `start` needs besides the command.
#[derive(Clone, Debug)]
pub struct StartOptions {
    /// Shown in logs and notices (`rust-analyzer`).
    pub name: String,
    /// The workspace folder: the server's working directory and only workspace folder.
    pub root: PathBuf,
    pub initialization_options: Option<Value>,
}

impl LanguageServer {
    /// Launch the server and start the `initialize` handshake. Returns once the process
    /// runs; [`ServerEvent::Initialized`] (or `InitializeFailed`) follows on `events`.
    pub fn start(
        id: ServerId,
        command: &ServerCommand,
        options: StartOptions,
        launcher: &dyn Launcher,
        events: Events,
    ) -> std::io::Result<LanguageServer> {
        let transport = launcher.launch(command, &options.root)?;
        let (reader, writer, stderr, child) = match transport {
            Transport::Process(mut child) => {
                let stdout = child.take_stdout().ok_or_else(missing_pipe)?;
                let stdin = child.take_stdin().ok_or_else(missing_pipe)?;
                let stderr = child
                    .take_stderr()
                    .map(|s| Box::new(s) as Box<dyn Read + Send>);
                (
                    Box::new(stdout) as Box<dyn Read + Send>,
                    Box::new(stdin) as Box<dyn std::io::Write + Send>,
                    stderr,
                    Some(Arc::new(Mutex::new(child))),
                )
            }
            Transport::Streams {
                reader,
                writer,
                stderr,
            } => (reader, writer, stderr, None),
        };
        let log = Log::default();
        let tail = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = stderr {
            spawn_stderr_reader(&options.name, stderr, log.clone(), tail.clone())?;
        }
        let folder = WorkspaceFolder {
            uri: crate::uri::path_to_uri(&options.root),
            name: folder_name(&options.root),
        };
        let router_events = events.clone();
        let router_log = log.clone();
        let folders = vec![folder.clone()];
        let registrations = Arc::new(Mutex::new(Registrations::default()));
        let router_registrations = registrations.clone();
        let (main_loop, socket) = MainLoop::new_client(move |socket| {
            router(RouterState {
                id,
                events: router_events,
                log: router_log,
                folders,
                registrations: router_registrations,
                _socket: socket,
            })
        });
        let stopping = Arc::new(Mutex::new(false));
        let next_id = Arc::new(Mutex::new(0));
        let timers = crate::pending::Timers::start(&options.name)?;
        let mut init = serde_json::to_value(initialize_params(&options, folder))
            .expect("initialize params serialize");
        init["capabilities"] = client_capabilities_json();
        // First on the channel, so it has id 0; the server may take as long as it needs.
        let initializing =
            crate::pending::send::<InitializeRaw>(&socket, &next_id, &timers, init, None);
        let handshake_socket = socket.clone();
        let handshake_events = events.clone();
        let thread_child = child.clone();
        let thread_stopping = stopping.clone();
        let thread_registrations = registrations.clone();
        let name = options.name.clone();
        std::thread::Builder::new()
            .name(format!("lsp {name}"))
            .spawn(move || {
                let handshake = async move {
                    let result = initializing.await;
                    let event = match result {
                        Ok(result) => {
                            let _ = handshake_socket
                                .notify::<Note<Initialized>>(lsp_types::InitializedParams {});
                            ServerEvent::Initialized(Box::new(result))
                        }
                        // The process went away: `Exited` follows with its stderr, which
                        // is the reason worth showing.
                        Err(RequestError::Stopped) => return,
                        Err(err) => ServerEvent::InitializeFailed(err.to_string()),
                    };
                    let _ = handshake_events.try_send((id, event));
                };
                let reader = blocking::Unblock::new(crate::framing::Resync::new(reader, &name));
                let writer = blocking::Unblock::new(writer);
                // A panic in the loop must still end in `Exited` and a reaped child.
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    futures::executor::block_on(futures::future::join(
                        main_loop.run_buffered(reader, writer),
                        handshake,
                    ))
                }));
                let error = match ran.map(|(ended, ())| ended) {
                    Err(_) => Some("the language server connection panicked".to_string()),
                    Ok(Ok(())) | Ok(Err(async_lsp::Error::Eof)) => None,
                    // The server closed its input as it exited (after `exit`, or a crash
                    // the exit code reports): the end of the connection, not a failure.
                    Ok(Err(async_lsp::Error::Io(e)))
                        if e.kind() == std::io::ErrorKind::BrokenPipe =>
                    {
                        None
                    }
                    Ok(Err(err)) => Some(err.to_string()),
                };
                if let Some(err) = &error {
                    tracing::warn!(server = %name, %err, "language server connection failed");
                }
                // The connection is over: what the server registered goes with it.
                lock_registrations(&thread_registrations).clear();
                let code = thread_child.and_then(|c| reap(&c));
                let requested = *thread_stopping.lock().unwrap_or_else(|e| e.into_inner());
                // Give the stderr reader a moment to take the last lines.
                std::thread::sleep(Duration::from_millis(20));
                let stderr_tail = tail.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let info = ExitInfo {
                    code,
                    requested,
                    error,
                    stderr_tail,
                };
                let _ = events.try_send((id, ServerEvent::Exited(info)));
            })?;
        Ok(LanguageServer {
            id,
            name: options.name,
            socket,
            next_id,
            request_timeout_ms: Arc::new(std::sync::atomic::AtomicU64::new(
                REQUEST_TIMEOUT.as_millis() as u64,
            )),
            timers,
            log,
            registrations,
            child,
            stopping,
        })
    }

    pub fn id(&self) -> ServerId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Send a request; the future resolves with the server's reply (it may be awaited on any
    /// executor), with [`RequestError::TimedOut`] after [`REQUEST_TIMEOUT`], or never if it
    /// is dropped first. Either way the server gets `$/cancelRequest`.
    pub fn request<R: Request>(
        &self,
        params: R::Params,
    ) -> impl Future<Output = Result<R::Result, RequestError>> + Send + 'static + use<R> {
        let ms = self
            .request_timeout_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        self.request_within::<R>(params, Duration::from_millis(ms))
    }

    /// A request that is sent only when it is called, from a future that outlives this
    /// borrow of the server (for a second request that depends on the first reply).
    #[allow(clippy::type_complexity)]
    pub fn request_later<R: Request>(
        &self,
    ) -> Box<
        dyn FnOnce(
                R::Params,
            )
                -> futures::future::BoxFuture<'static, Result<R::Result, RequestError>>
            + Send,
    >
    where
        R::Result: Send + 'static,
        R::Params: Send + 'static,
    {
        let socket = self.socket.clone();
        let next = self.next_id.clone();
        let timers = self.timers.clone();
        let limit = Duration::from_millis(
            self.request_timeout_ms
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        Box::new(move |params| {
            Box::pin(crate::pending::send::<R>(
                &socket,
                &next,
                &timers,
                params,
                Some(limit),
            ))
        })
    }

    /// Change how long [`LanguageServer::request`] waits.
    pub fn set_request_timeout(&self, limit: Duration) {
        self.request_timeout_ms.store(
            limit.as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// [`LanguageServer::request`] with its own limit.
    pub fn request_within<R: Request>(
        &self,
        params: R::Params,
        limit: Duration,
    ) -> impl Future<Output = Result<R::Result, RequestError>> + Send + 'static + use<R> {
        crate::pending::send::<R>(
            &self.socket,
            &self.next_id,
            &self.timers,
            params,
            Some(limit),
        )
    }

    /// Send a notification (dropped, with a debug log, if the server is gone).
    pub fn notify<N: Notification>(&self, params: N::Params) {
        if self.socket.notify::<Note<N>>(params).is_err() {
            tracing::debug!(server = %self.name, method = N::METHOD, "notification to a stopped server");
        }
    }

    /// The recent log: `window/logMessage` and stderr lines, oldest first.
    pub fn log(&self) -> Vec<String> {
        self.log
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .lines
            .iter()
            .map(|l| l.text.clone())
            .collect()
    }

    /// The log lines after `cursor` (0 at first) that are still kept, and the cursor to
    /// pass next time. Lines pushed out of the ring before they were read are gone.
    pub fn log_since(&self, cursor: u64) -> (u64, Vec<LogLine>) {
        let ring = self.log.0.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = ring.total.saturating_sub(cursor) as usize;
        let skip = ring.lines.len().saturating_sub(fresh);
        (ring.total, ring.lines.iter().skip(skip).cloned().collect())
    }

    /// What the server registered with `client/registerCapability`, as of now.
    pub fn registrations(&self) -> Registrations {
        lock_registrations(&self.registrations).clone()
    }

    /// Read the registrations without copying them.
    pub fn with_registrations<R>(&self, f: impl FnOnce(&Registrations) -> R) -> R {
        f(&lock_registrations(&self.registrations))
    }

    /// Whether a registration of `method` selects this document.
    pub fn has_registration(&self, method: &str, uri: &lsp_types::Uri, language_id: &str) -> bool {
        lock_registrations(&self.registrations).has(method, uri, language_id)
    }

    /// Stop the server in the background: `shutdown`, then `exit`, then kill it if it is
    /// still running after [`STOP_TIMEOUT`]. [`ServerEvent::Exited`] follows with
    /// `requested` set.
    pub fn stop(&self) {
        lock_registrations(&self.registrations).clear();
        *self.stopping.lock().unwrap_or_else(|e| e.into_inner()) = true;
        let socket = self.socket.clone();
        let (next_id, timers) = (self.next_id.clone(), self.timers.clone());
        let child = self.child.clone();
        let name = self.name.clone();
        let guard = StopGuard::new();
        let spawned = std::thread::Builder::new()
            .name(format!("lsp stop {name}"))
            .spawn(move || {
                let _guard = guard;
                let shutdown =
                    crate::pending::send::<Shutdown>(&socket, &next_id, &timers, (), None);
                let answered = futures::executor::block_on(timeout(STOP_TIMEOUT, shutdown));
                if answered.is_none() {
                    tracing::warn!(server = %name, "language server did not answer shutdown");
                }
                let _ = socket.notify::<Note<Exit>>(());
                let deadline = Instant::now() + STOP_TIMEOUT;
                if let Some(child) = &child {
                    while Instant::now() < deadline {
                        if matches!(lock(child).try_wait(), Ok(Some(_)) | Err(_)) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    lock(child).kill();
                } else {
                    std::thread::sleep(Duration::from_millis(50));
                }
                // An in-process server, or a process that closed nothing: end the loop.
                let _ = socket.emit(Stop);
            });
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot stop the language server");
            self.kill();
        }
    }

    /// Kill the process now (no `shutdown`).
    pub fn kill(&self) {
        lock_registrations(&self.registrations).clear();
        *self.stopping.lock().unwrap_or_else(|e| e.into_inner()) = true;
        if let Some(child) = &self.child {
            lock(child).kill();
        }
        let _ = self.socket.emit(Stop);
    }
}

fn lock_registrations(r: &Mutex<Registrations>) -> std::sync::MutexGuard<'_, Registrations> {
    r.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock(
    child: &Mutex<nv_process::GroupChild>,
) -> std::sync::MutexGuard<'_, nv_process::GroupChild> {
    child.lock().unwrap_or_else(|e| e.into_inner())
}

fn missing_pipe() -> std::io::Error {
    std::io::Error::other("the language server's stdio is not piped")
}

/// The exit code of a process whose output closed, killing it if it does not exit within
/// [`STOP_TIMEOUT`].
fn reap(child: &Mutex<nv_process::GroupChild>) -> Option<i32> {
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        // Its own statement: a guard held by the `match` scrutinee would still be alive in
        // the arm that locks the child again, and the arm would wait for itself.
        let status = lock(child).try_wait();
        match status {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => {}
            Ok(None) => {
                lock(child).kill();
                return lock(child).wait().ok().and_then(|s| s.code());
            }
            Err(_) => return None,
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `fut`'s output, or `None` after `limit`.
async fn timeout<F: Future>(limit: Duration, fut: F) -> Option<F::Output> {
    let (tx, rx) = oneshot::channel::<()>();
    let _ = std::thread::Builder::new().spawn(move || {
        std::thread::sleep(limit);
        let _ = tx.send(());
    });
    futures::select_biased! {
        out = fut.fuse() => Some(out),
        _ = rx.fuse() => None,
    }
}

fn spawn_stderr_reader(
    name: &str,
    stderr: Box<dyn Read + Send>,
    log: Log,
    tail: Arc<Mutex<String>>,
) -> std::io::Result<()> {
    let name = name.to_string();
    std::thread::Builder::new()
        .name(format!("lsp stderr {name}"))
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            loop {
                line.clear();
                // A line longer than the cap is read in part and the rest skipped, so a
                // server that never ends a line cannot grow this without bound.
                let read = (&mut reader)
                    .take(STDERR_LINE_READ as u64)
                    .read_until(b'\n', &mut line);
                match read {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if line.last() != Some(&b'\n') && line.len() >= STDERR_LINE_READ {
                    let mut skipped = Vec::new();
                    loop {
                        skipped.clear();
                        match (&mut reader).take(8192).read_until(b'\n', &mut skipped) {
                            Ok(0) | Err(_) => break,
                            Ok(_) if skipped.last() == Some(&b'\n') => break,
                            Ok(_) => {}
                        }
                    }
                }
                let text = String::from_utf8_lossy(&line).into_owned();
                tracing::debug!(server = %name, line = %text.trim_end(), "language server stderr");
                log.push(text.trim_end().to_string());
                let mut tail = tail.lock().unwrap_or_else(|e| e.into_inner());
                tail.push_str(&text);
                if tail.len() > STDERR_TAIL_BYTES {
                    let mut cut = tail.len() - STDERR_TAIL_BYTES;
                    while !tail.is_char_boundary(cut) {
                        cut += 1;
                    }
                    tail.drain(..cut);
                }
            }
        })?;
    Ok(())
}

fn folder_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}

fn router(state: RouterState) -> async_lsp::router::Router<RouterState> {
    let mut router = async_lsp::router::Router::new(state);
    router
        .unhandled_notification(|state, n| {
            on_notification(state, n);
            ControlFlow::Continue(())
        })
        .unhandled_request(|state, r| on_request(state, r))
        .unhandled_event(|_, _| ControlFlow::Continue(()))
        .event(|_, _: Stop| ControlFlow::Break(Ok(())));
    router
}

fn parse<T: serde::de::DeserializeOwned>(method: &str, params: Value) -> Option<T> {
    match serde_json::from_value(params) {
        Ok(p) => Some(p),
        Err(err) => {
            tracing::warn!(method, %err, "malformed message from the language server");
            None
        }
    }
}

fn on_notification(state: &mut RouterState, n: AnyNotification) {
    let method = n.method.as_str();
    let event = match method {
        "textDocument/publishDiagnostics" => parse(method, n.params).map(ServerEvent::Diagnostics),
        "window/logMessage" => parse::<LogMessageParams>(method, n.params).map(|p| {
            state.log.push_at(Some(p.typ), p.message.clone());
            ServerEvent::Log(p)
        }),
        "window/showMessage" => parse(method, n.params).map(ServerEvent::ShowMessage),
        "$/progress" => parse(method, n.params).map(ServerEvent::Progress),
        _ => {
            tracing::trace!(method, "notification ignored");
            None
        }
    };
    if let Some(event) = event {
        state.send(event);
    }
}

type ReplyFuture = futures::future::BoxFuture<'static, Result<Value, ResponseError>>;

fn on_request(state: &mut RouterState, r: AnyRequest) -> ReplyFuture {
    let method = r.method.clone();
    let invalid = |method: &str| {
        let e = ResponseError::new(
            ErrorCode::INVALID_PARAMS,
            format!("invalid params for {method}"),
        );
        futures::future::ready(Err(e)).boxed()
    };
    match method.as_str() {
        "workspace/configuration" => {
            let Some(params) = parse::<ConfigurationParams>(&method, r.params) else {
                return invalid(&method);
            };
            let items = params.items.len();
            forward(
                state,
                move |reply| ServerRequest::Configuration(params, reply),
                move || vec![Value::Null; items],
            )
        }
        "workspace/applyEdit" => {
            let Some(params) = parse::<ApplyWorkspaceEditParams>(&method, r.params) else {
                return invalid(&method);
            };
            forward(
                state,
                |reply| ServerRequest::ApplyEdit(params, reply),
                || ApplyWorkspaceEditResponse {
                    applied: false,
                    failure_reason: None,
                    failed_change: None,
                },
            )
        }
        "window/showMessageRequest" => {
            let Some(params) = parse::<ShowMessageRequestParams>(&method, r.params) else {
                return invalid(&method);
            };
            forward(
                state,
                |reply| ServerRequest::ShowMessage(params, reply),
                || None,
            )
        }
        "workspace/workspaceFolders" => {
            let folders = serde_json::to_value(&state.folders).unwrap_or(Value::Null);
            futures::future::ready(Ok(folders)).boxed()
        }
        "client/registerCapability" => {
            let Some(params) = parse::<lsp_types::RegistrationParams>(&method, r.params) else {
                return invalid(&method);
            };
            lock_registrations(&state.registrations).register(params.registrations);
            state.send(ServerEvent::RegistrationsChanged);
            futures::future::ready(Ok(Value::Null)).boxed()
        }
        "client/unregisterCapability" => {
            // The specification spells the field `unregisterations`; some servers do not.
            let ids: Vec<String> = ["unregisterations", "unregistrations"]
                .iter()
                .filter_map(|k| r.params.get(*k)?.as_array())
                .flatten()
                .filter_map(|u| Some(u.get("id")?.as_str()?.to_string()))
                .collect();
            lock_registrations(&state.registrations).unregister(&ids);
            state.send(ServerEvent::RegistrationsChanged);
            futures::future::ready(Ok(Value::Null)).boxed()
        }
        "window/workDoneProgress/create" => futures::future::ready(Ok(Value::Null)).boxed(),
        m if m.starts_with("workspace/") && m.ends_with("/refresh") => {
            state.send(ServerEvent::Refresh(method.clone()));
            futures::future::ready(Ok(Value::Null)).boxed()
        }
        _ => {
            let e = ResponseError::new(
                ErrorCode::METHOD_NOT_FOUND,
                format!("Unhandled method {method}"),
            );
            futures::future::ready(Err(e)).boxed()
        }
    }
}

/// Send a request event with a reply channel; an unanswered reply gets `default()`.
fn forward<T: serde::Serialize + Send + 'static>(
    state: &RouterState,
    request: impl FnOnce(Reply<T>) -> ServerRequest,
    default: impl FnOnce() -> T + Send + 'static,
) -> ReplyFuture {
    let (tx, rx) = oneshot::channel();
    state.send(ServerEvent::Request(request(Reply(tx))));
    async move {
        let value = rx.await.unwrap_or_else(|_| default());
        Ok(serde_json::to_value(value).unwrap_or(Value::Null))
    }
    .boxed()
}

/// `initialize` with its parameters as JSON, so the capabilities can say more than the typed
/// ones.
enum InitializeRaw {}

impl Request for InitializeRaw {
    type Params = serde_json::Value;
    type Result = InitializeResult;
    const METHOD: &'static str = "initialize";
}

#[allow(deprecated)]
fn initialize_params(options: &StartOptions, folder: WorkspaceFolder) -> InitializeParams {
    InitializeParams {
        process_id: Some(std::process::id()),
        root_path: Some(options.root.display().to_string()),
        root_uri: Some(folder.uri.clone()),
        initialization_options: options.initialization_options.clone(),
        capabilities: client_capabilities(),
        trace: Some(lsp_types::TraceValue::Off),
        workspace_folders: Some(vec![folder]),
        client_info: Some(ClientInfo {
            name: "notvscode".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
        locale: Some("en".into()),
        work_done_progress_params: Default::default(),
    }
}

/// What notvscode supports, in VS Code's shape (vscode-languageclient's
/// `fillClientCapabilities` for the features that exist here).
pub fn client_capabilities() -> ClientCapabilities {
    serde_json::from_value(client_capabilities_json()).expect("client capabilities are valid")
}

/// [`client_capabilities`] as sent: the typed form leaves out what `lsp-types` has no field
/// for (`codeLens.resolveSupport`).
pub fn client_capabilities_json() -> serde_json::Value {
    serde_json::json!({
        "general": {
            "positionEncodings": ["utf-16"],
            "markdown": {"parser": "marked", "version": "1.1.0"}
        },
        "window": {
            "workDoneProgress": true,
            "showMessage": {"messageActionItem": {"additionalPropertiesSupport": true}},
            "showDocument": {"support": false}
        },
        "workspace": {
            "applyEdit": true,
            "workspaceEdit": {
                "documentChanges": true,
                "failureHandling": "abort"
            },
            "configuration": true,
            "workspaceFolders": true,
            "didChangeConfiguration": {"dynamicRegistration": true},
            "didChangeWatchedFiles": {"dynamicRegistration": true, "relativePatternSupport": true},
            "symbol": {
                "dynamicRegistration": false,
                "symbolKind": {"valueSet": (1..=26).collect::<Vec<u32>>()},
                "tagSupport": {"valueSet": [1]},
                "resolveSupport": {"properties": ["location.range"]}
            },
            "executeCommand": {"dynamicRegistration": false},
            "semanticTokens": {"refreshSupport": true},
            "inlayHint": {"refreshSupport": true},
            "codeLens": {"refreshSupport": true},
            "foldingRange": {"refreshSupport": true}
        },
        "textDocument": {
            "synchronization": {"dynamicRegistration": false, "willSave": false,
                "willSaveWaitUntil": false, "didSave": true},
            "completion": {
                "dynamicRegistration": false,
                "contextSupport": true,
                "insertTextMode": 2,
                "completionItem": {
                    "snippetSupport": true,
                    "commitCharactersSupport": true,
                    "documentationFormat": ["markdown", "plaintext"],
                    "deprecatedSupport": true,
                    "preselectSupport": true,
                    "tagSupport": {"valueSet": [1]},
                    "insertReplaceSupport": true,
                    "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]},
                    "insertTextModeSupport": {"valueSet": [1, 2]},
                    "labelDetailsSupport": true
                },
                "completionItemKind": {"valueSet": (1..=25).collect::<Vec<u32>>()},
                "completionList": {"itemDefaults": ["commitCharacters", "editRange", "insertTextFormat", "insertTextMode", "data"]}
            },
            "hover": {"dynamicRegistration": false, "contentFormat": ["markdown", "plaintext"]},
            "signatureHelp": {
                "dynamicRegistration": false,
                "contextSupport": true,
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                    "parameterInformation": {"labelOffsetSupport": true},
                    "activeParameterSupport": true
                }
            },
            "definition": {"dynamicRegistration": false, "linkSupport": true},
            "declaration": {"dynamicRegistration": true, "linkSupport": true},
            "typeDefinition": {"dynamicRegistration": true, "linkSupport": true},
            "implementation": {"dynamicRegistration": false, "linkSupport": true},
            "documentSymbol": {
                "dynamicRegistration": true,
                "hierarchicalDocumentSymbolSupport": true,
                "symbolKind": {"valueSet": (1..=26).collect::<Vec<u32>>()},
                "tagSupport": {"valueSet": [1]}
            },
            "references": {"dynamicRegistration": false},
            "documentHighlight": {"dynamicRegistration": false},
            "formatting": {"dynamicRegistration": false},
            "rangeFormatting": {"dynamicRegistration": false},
            "rename": {"dynamicRegistration": false, "prepareSupport": true,
                "prepareSupportDefaultBehavior": 1},
            "codeAction": {
                "dynamicRegistration": false,
                "isPreferredSupport": true,
                "disabledSupport": true,
                "dataSupport": true,
                "resolveSupport": {"properties": ["edit"]},
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": [
                    "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                    "refactor.rewrite", "source", "source.organizeImports"
                ]}}
            },
            "publishDiagnostics": {
                "relatedInformation": true,
                "versionSupport": true,
                "tagSupport": {"valueSet": [1, 2]},
                "codeDescriptionSupport": true,
                "dataSupport": true
            },
            "codeLens": {
                "dynamicRegistration": true,
                "resolveSupport": {"properties": ["command"]}
            },
            "documentLink": {"dynamicRegistration": true, "tooltipSupport": true},
            "foldingRange": {
                "dynamicRegistration": true,
                "rangeLimit": 5000,
                "lineFoldingOnly": true,
                "foldingRangeKind": {"valueSet": ["comment", "imports", "region"]},
                "foldingRange": {"collapsedText": false}
            },
            "selectionRange": {"dynamicRegistration": true},
            "onTypeFormatting": {"dynamicRegistration": true},
            "inlayHint": {
                "dynamicRegistration": true,
                "resolveSupport": {"properties": [
                    "tooltip", "textEdits", "label.tooltip", "label.location", "label.command"
                ]}
            },
            "semanticTokens": {
                "dynamicRegistration": false,
                "requests": {"range": true, "full": {"delta": true}},
                "tokenTypes": [
                    "namespace", "type", "class", "enum", "interface", "struct",
                    "typeParameter", "parameter", "variable", "property", "enumMember",
                    "event", "function", "method", "macro", "keyword", "modifier", "comment",
                    "string", "number", "regexp", "operator", "decorator"
                ],
                "tokenModifiers": [
                    "declaration", "definition", "readonly", "static", "deprecated",
                    "abstract", "async", "modification", "documentation", "defaultLibrary"
                ],
                "formats": ["relative"],
                "overlappingTokenSupport": false,
                "multilineTokenSupport": false,
                "serverCancelSupport": true,
                "augmentsSyntaxTokens": true
            }
        }
    })
}
