//! One notvscode per user data folder (VS Code's `claimInstance`, MAIN 1297103, and its
//! `mainLockfile`).
//!
//! The first launch takes an exclusive lock on `<user data>/code.lock` and listens on the main
//! IPC handle, `<user data>/<version>-main.sock` (the bundle's `createStaticIPCHandle`, MAIN
//! 278463). A later launch finds the lock held, sends its working folder and arguments over
//! the socket (`launchMainService.start(args, env)`) and exits once the running instance has
//! opened them. Nothing of a second process touches the backups, the session or the windows.
//!
//! The lock is the OS's (`flock`): a crash releases it, so a stale lock never blocks a launch,
//! and the socket file a crash leaves behind is replaced by the next process that holds the
//! lock. The listener is one thread blocked in `accept`; it costs nothing while idle.
use std::{
    ffi::OsString,
    fs::{self, File, TryLockError},
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// The lock file in the user data folder.
pub const LOCK_FILE: &str = "code.lock";

/// What a launch asks the running instance to open: its arguments, relative to its working
/// folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
}

/// How long a second launch waits.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// For the running instance's socket to accept (it listens right after it takes the
    /// lock).
    pub connect: Duration,
    /// For the running instance to have opened the request (the bundle warns after 10 s).
    pub reply: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            connect: Duration::from_secs(1),
            reply: Duration::from_secs(10),
        }
    }
}

/// The outcome of a launch's claim.
pub enum Claim {
    /// This process is the instance.
    Primary(Instance),
    /// The running instance took the request: this process exits.
    Forwarded,
}

#[derive(Debug, thiserror::Error)]
pub enum ClaimError {
    /// The lock is held but the instance does not answer (nls 168, 169).
    #[error(
        "Another instance of notvscode is running but not responding\nPlease close all other instances and try again."
    )]
    NotResponding,
    /// The user data folder cannot hold the lock or the socket (nls 170).
    #[error("Unable to write program user data.\n{0}")]
    UserData(#[from] io::Error),
}

/// The longest socket path macOS takes (the bundle's `KF[Mac]`, which warns from 103).
const MAX_SOCKET_PATH: usize = 103;

/// The main IPC handle of the instance for `user_data`: `<version[..4]>-main.sock` in it, as
/// the bundle names it. A path too long for a socket goes in the temp folder under a hash of
/// the user data folder, as the bundle's handle in the runtime folder does
/// (`vscode-<hash>-<version>-main.sock`).
pub fn socket_path(user_data: &Path, version: &str) -> PathBuf {
    let short: String = version.chars().take(4).collect();
    let path = user_data.join(format!("{short}-main.sock"));
    if path.as_os_str().len() < MAX_SOCKET_PATH {
        return path;
    }
    let hash = crate::backup::fnv1a(user_data.as_os_str().as_bytes()) as u32;
    std::env::temp_dir().join(format!("notvscode-{hash:08x}-{short}-main.sock"))
}

/// The running instance: it holds the lock until it is dropped.
pub struct Instance {
    socket: PathBuf,
    listener: Option<UnixListener>,
    stop: Arc<AtomicBool>,
    _lock: File,
}

/// The running instance answers this when it has opened a request (dropping it unanswered
/// closes the connection without an answer).
pub struct Reply(mpsc::Sender<()>);

impl Reply {
    pub fn done(self) {
        let _ = self.0.send(());
    }
}

/// The request's first line; a peer that does not send it is ignored.
const MAGIC: &[u8] = b"NVOPEN1\n";
const ANSWER: &[u8] = b"OK\n";
/// Bounds on what one request may hold.
const MAX_ITEMS: u32 = 10_000;
const MAX_ITEM: u32 = 1 << 20;
/// How long the listener waits for a connected launch to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

impl Instance {
    /// Starts taking requests: `on_request` runs on the listener's thread for each, and the
    /// launch that sent it waits for its [`Reply`]. One thread, blocked in `accept` while
    /// nothing comes; it ends when the instance is dropped.
    pub fn serve(&mut self, mut on_request: impl FnMut(Request, Reply) + Send + 'static) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let stop = self.stop.clone();
        let spawned = std::thread::Builder::new()
            .name("notvscode-instance".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(mut stream) = stream else {
                        // Out of descriptors, say: never a busy loop.
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
                    let request = match read_request(&mut stream) {
                        Ok(request) => request,
                        Err(err) => {
                            tracing::warn!(%err, "ignoring a malformed launch request");
                            continue;
                        }
                    };
                    let (tx, rx) = mpsc::channel();
                    on_request(request, Reply(tx));
                    if rx.recv().is_ok() {
                        let _ = stream.write_all(ANSWER);
                    }
                }
            });
        if let Err(err) = spawned {
            tracing::error!(%err, "cannot take launch requests");
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // Wakes the listener, which sees the stop and ends; the lock goes with the file.
        self.stop.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket);
        let _ = fs::remove_file(&self.socket);
    }
}

/// Claims the instance for `user_data` with the default timeouts.
pub fn claim(user_data: &Path, version: &str, request: &Request) -> Result<Claim, ClaimError> {
    claim_with(user_data, version, request, Timeouts::default())
}

/// Claims the instance for `user_data`: the lock, or the running instance takes `request`.
/// While the lock is held and its socket does not answer, the launch tries again (the instance
/// may be starting or ending) until `timeouts.connect` has passed: then it is
/// [`ClaimError::NotResponding`], and this process must not run.
pub fn claim_with(
    user_data: &Path,
    version: &str,
    request: &Request,
    timeouts: Timeouts,
) -> Result<Claim, ClaimError> {
    fs::create_dir_all(user_data)?;
    let socket = socket_path(user_data, version);
    let deadline = Instant::now() + timeouts.connect;
    loop {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(user_data.join(LOCK_FILE))?;
        match lock.try_lock() {
            Ok(()) => return Ok(Claim::Primary(listen(lock, socket)?)),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }
        // Another process holds it: this descriptor closes, and its lock stays.
        drop(lock);
        match forward(&socket, request, timeouts.reply) {
            Forward::Taken => return Ok(Claim::Forwarded),
            Forward::NoAnswer => return Err(ClaimError::NotResponding),
            Forward::Unreachable if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Forward::Unreachable => return Err(ClaimError::NotResponding),
        }
    }
}

/// The lock is ours: its pid goes in the file (the bundle's `mainLockfile`), and any socket
/// left at the handle is stale (only the lock holder listens there).
fn listen(mut lock: File, socket: PathBuf) -> io::Result<Instance> {
    lock.set_len(0)?;
    write!(lock, "{}", std::process::id())?;
    match fs::remove_file(&socket) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    Ok(Instance {
        socket,
        listener: Some(listener),
        stop: Arc::new(AtomicBool::new(false)),
        _lock: lock,
    })
}

enum Forward {
    /// The instance opened the request.
    Taken,
    /// Nothing listens, or the connection ended without an answer.
    Unreachable,
    /// The instance took the request and did not answer in time.
    NoAnswer,
}

fn forward(socket: &Path, request: &Request, reply: Duration) -> Forward {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return Forward::Unreachable;
    };
    if stream.set_read_timeout(Some(reply)).is_err()
        || stream.set_write_timeout(Some(reply)).is_err()
        || stream.write_all(&encode(request)).is_err()
    {
        return Forward::Unreachable;
    }
    let mut answer = Vec::new();
    match stream.read_to_end(&mut answer) {
        Ok(_) if answer == ANSWER => Forward::Taken,
        Ok(_) => Forward::Unreachable,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            Forward::NoAnswer
        }
        Err(_) => Forward::Unreachable,
    }
}

/// `MAGIC`, the item count, then each item (the working folder, then the arguments) as a
/// length and its bytes.
fn encode(request: &Request) -> Vec<u8> {
    let items: Vec<&[u8]> = std::iter::once(request.cwd.as_os_str().as_bytes())
        .chain(request.args.iter().map(|a| a.as_bytes()))
        .collect();
    let mut out = MAGIC.to_vec();
    out.extend((items.len() as u32).to_le_bytes());
    for item in items {
        out.extend((item.len() as u32).to_le_bytes());
        out.extend(item);
    }
    out
}

fn read_request(stream: &mut UnixStream) -> io::Result<Request> {
    let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut magic = [0u8; MAGIC.len()];
    stream.read_exact(&mut magic)?;
    if magic != MAGIC {
        return Err(invalid("not a launch request"));
    }
    let read_u32 = |stream: &mut UnixStream| -> io::Result<u32> {
        let mut n = [0u8; 4];
        stream.read_exact(&mut n)?;
        Ok(u32::from_le_bytes(n))
    };
    let count = read_u32(stream)?;
    if count == 0 || count > MAX_ITEMS {
        return Err(invalid("bad item count"));
    }
    let mut items = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let len = read_u32(stream)?;
        if len > MAX_ITEM {
            return Err(invalid("item too long"));
        }
        let mut item = vec![0u8; len as usize];
        stream.read_exact(&mut item)?;
        items.push(OsString::from_vec(item));
    }
    let mut items = items.into_iter();
    let cwd = PathBuf::from(items.next().unwrap_or_default());
    Ok(Request {
        cwd,
        args: items.collect(),
    })
}
