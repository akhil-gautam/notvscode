//! The login shell's environment (VS Code `getResolvedShellEnv`). An app started from the
//! Dock inherits launchd's minimal environment (`PATH=/usr/bin:/bin:/usr/sbin:/sbin`), which
//! misses Homebrew's shells and everything the user's rc files set up. It is read once, off
//! the UI thread, by running the login shell interactively with a timeout, and both the
//! terminals (`nv_terminal`) and the language servers (`nv_lsp`) start from it.
//!
//! The read never blocks startup and is bounded by its deadline whatever the profile does:
//! the shell's output is read on a thread of its own and waited for through a channel with a
//! timeout, and past the deadline (or when its output stays open after it exits) the shell's
//! whole process group is killed, so nothing the profile backgrounded outlives a failed read.
pub mod agent_fuse;
pub mod search;

use std::{
    collections::BTreeMap,
    io::Read,
    os::unix::process::{CommandExt, ExitStatusExt},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, mpsc::RecvTimeoutError},
    time::{Duration, Instant},
};

/// VS Code's `application.shellEnvironmentResolutionTimeout` default.
pub const SHELL_ENV_TIMEOUT: Duration = Duration::from_secs(10);

/// Printed around the environment so a profile's own output is told apart from it.
pub const MARK: &str = "__NOTVSCODE_SHELL_ENV__";

/// How often the probe looks at the shell while it waits.
const POLL: Duration = Duration::from_millis(10);

/// How long the probe reads on after the shell exits.
const EXIT_GRACE: Duration = Duration::from_millis(500);

/// The most environment the probe reads; past it the read fails.
const ENV_CAP: usize = 4 << 20;

/// Variables that describe the probe itself, not the user's environment.
const DROPPED: [&str; 8] = [
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
    "__CF_USER_TEXT_ENCODING",
    "VSCODE_RESOLVING_ENVIRONMENT",
    "NV_RESOLVING_ENVIRONMENT",
    "XDG_RUNTIME_DIR",
];

/// Why the login shell's environment could not be read, in VS Code's words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShellEnvError {
    /// It ran past the timeout (and was killed).
    #[error(
        "Unable to resolve your shell environment in a reasonable time. Please review your \
         shell configuration and restart."
    )]
    Timeout,
    /// It exited, with this code or signal, before printing the environment.
    #[error(
        "Unable to resolve your shell environment: Unexpected exit code from spawned shell \
         (code {}, signal {})",
        code_name(.code),
        signal_name(.signal)
    )]
    Exit {
        code: Option<i32>,
        signal: Option<i32>,
    },
    /// It could not be started, or printed more than the probe reads.
    #[error("Unable to resolve your shell environment: {0}")]
    Failed(String),
}

/// Node's `code` in an exit message: the number, or `null`.
fn code_name(code: &Option<i32>) -> String {
    code.map_or("null".to_string(), |c| c.to_string())
}

/// Node's `signal` in an exit message: its name, or `null`.
fn signal_name(signal: &Option<i32>) -> String {
    let Some(signal) = *signal else {
        return "null".to_string();
    };
    let name = match signal {
        libc::SIGHUP => "SIGHUP",
        libc::SIGINT => "SIGINT",
        libc::SIGQUIT => "SIGQUIT",
        libc::SIGILL => "SIGILL",
        libc::SIGTRAP => "SIGTRAP",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGFPE => "SIGFPE",
        libc::SIGKILL => "SIGKILL",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGALRM => "SIGALRM",
        libc::SIGTERM => "SIGTERM",
        _ => return signal.to_string(),
    };
    name.to_string()
}

/// A read of the login shell's environment: pending until it finishes.
#[derive(Debug, Default)]
pub struct Probe {
    result: OnceLock<Result<BTreeMap<String, String>, ShellEnvError>>,
    done: Mutex<bool>,
    finished: Condvar,
}

impl Probe {
    /// The read finished (only the first result counts).
    pub fn finish(&self, result: Result<BTreeMap<String, String>, ShellEnvError>) {
        if self.result.set(result).is_ok() {
            *self.done.lock().unwrap_or_else(PoisonError::into_inner) = true;
            self.finished.notify_all();
        }
    }

    pub fn pending(&self) -> bool {
        self.result.get().is_none()
    }

    pub fn result(&self) -> Option<&Result<BTreeMap<String, String>, ShellEnvError>> {
        self.result.get()
    }

    /// The result, waiting for the read if it is still running. The read ends by itself, at
    /// its deadline at the latest. Not for the main thread.
    pub fn wait(&self) -> &Result<BTreeMap<String, String>, ShellEnvError> {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(result) = self.result.get() {
                return result;
            }
            done = self
                .finished
                .wait(done)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// [`Probe::wait`], for at most `timeout`: `None` if the read is still running then.
    pub fn wait_timeout(
        &self,
        timeout: Duration,
    ) -> Option<&Result<BTreeMap<String, String>, ShellEnvError>> {
        let deadline = Instant::now() + timeout;
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(result) = self.result.get() {
                return Some(result);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            done = self
                .finished
                .wait_timeout(done, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The environment it read, unless it failed or read none.
    pub fn env(&self) -> Option<&BTreeMap<String, String>> {
        self.result
            .get()
            .and_then(|r| r.as_ref().ok())
            .filter(|env| !env.is_empty())
    }
}

/// Finishes its probe with an error if it goes (the reading thread ended or panicked)
/// before the probe was finished, so nothing waits on it for ever.
struct FinishOnDrop(Arc<Probe>);

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        self.0.finish(Err(ShellEnvError::Failed(
            "the read stopped without a result".to_string(),
        )));
    }
}

/// Run `read` on a thread of its own and finish `probe` with what it returns (with an error
/// if it panics).
pub fn read_into(
    probe: &Arc<Probe>,
    read: impl FnOnce() -> Result<BTreeMap<String, String>, ShellEnvError> + Send + 'static,
) {
    let guard = FinishOnDrop(probe.clone());
    std::thread::spawn(move || {
        let env = read();
        if let Err(err) = &env {
            tracing::warn!(%err, "the login shell's environment could not be read");
        }
        guard.0.finish(env);
    });
}

/// The user's login shell from the password database.
pub fn login_shell() -> Option<String> {
    // SAFETY: `passwd` is plain old data; zeroed is a valid value.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the sizes given; `getpwuid_r` fills `pwd` from `buf`.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_shell.is_null() {
        return None;
    }
    // SAFETY: on success `pw_shell` points at a NUL-terminated string inside `buf`.
    let shell = unsafe { std::ffi::CStr::from_ptr(pwd.pw_shell) };
    let shell = shell.to_str().ok()?.to_string();
    (!shell.is_empty()).then_some(shell)
}

/// `$SHELL`, else the user's login shell.
pub fn system_shell() -> Option<String> {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string_lossy().into_owned())
        .or_else(login_shell)
}

static PROBE: OnceLock<Arc<Probe>> = OnceLock::new();

/// Whether [`start`] began a read, set by its first call.
static STARTED: OnceLock<bool> = OnceLock::new();

/// The app's one read, pending until [`start`] has run it. Anything may wait on it.
pub fn global() -> &'static Arc<Probe> {
    PROBE.get_or_init(|| Arc::new(Probe::default()))
}

/// Start reading the login shell's environment on a background thread (once: later calls
/// return the same read, whoever asks first names the shell), unless this process was
/// started from a terminal and so already has it (VS Code skips it when launched from its
/// CLI) or there is no shell to run. `None` then, and the global read is finished with no
/// environment, so whoever waits for it falls back to the process's.
pub fn start(shell: impl FnOnce() -> Option<String>) -> Option<Arc<Probe>> {
    let probe = global();
    let reading = *STARTED.get_or_init(|| {
        // SAFETY: `isatty` only inspects the descriptor.
        let from_terminal = unsafe { libc::isatty(0) } == 1;
        match shell().filter(|_| !from_terminal) {
            Some(shell) => {
                read_into(probe, move || resolve(Path::new(&shell), SHELL_ENV_TIMEOUT));
                true
            }
            None => {
                probe.finish(Ok(BTreeMap::new()));
                false
            }
        }
    });
    reading.then(|| probe.clone())
}

/// The login shell's environment, once [`start`] has read one.
pub fn resolved() -> Option<&'static BTreeMap<String, String>> {
    PROBE.get()?.env()
}

/// [`resolved`], waiting for a read that is still running, for at most `timeout`. Nothing is
/// waited for when no read was ever started. Not for the main thread.
pub fn resolved_within(timeout: Duration) -> Option<&'static BTreeMap<String, String>> {
    STARTED.get()?;
    global().wait_timeout(timeout)?.as_ref().ok()
}

/// Start `cmd` from the login shell's environment, once [`start`] has read one: every
/// variable it has is set on top of the process's own. Whatever the caller sets after this
/// (`PATH`, a spec's variables) wins. The probe's own markers are not in it. False when
/// there is no login environment (the read is pending, failed or was skipped) and `cmd`
/// keeps the process's. The app only passes the user's own environment on; it reads no
/// secret of its own.
pub fn apply(cmd: &mut Command) -> bool {
    match resolved() {
        Some(env) => {
            cmd.envs(env);
            true
        }
        None => false,
    }
}

/// Where the programs this crate and its users probe with run: the user's home directory,
/// else `/`. Never the process's own directory, which may be an untrusted repository the
/// app was started in (`notvscode .`): the user's rc files, and tools that read version files
/// at shell start, would read it before any trust decision.
pub fn neutral_dir() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|home| home.is_absolute() && home.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from("/"))
}

/// Run `shell` as an interactive login shell with `VSCODE_RESOLVING_ENVIRONMENT=1`, and read
/// the environment its rc files leave, between markers so their output is ignored. Once
/// the environment is read the shell is killed (what its rc files started lives on, as in
/// VS Code); past `timeout`, or with its output still open after it exits, it is killed
/// with everything it started. A shell that exits cleanly, closing its output without
/// printing an environment, leaves an empty one, as in VS Code.
pub fn resolve(shell: &Path, timeout: Duration) -> Result<BTreeMap<String, String>, ShellEnvError> {
    let deadline = Instant::now() + timeout;
    let mut child = Command::new(shell)
        .args(probe_args(shell))
        .env("VSCODE_RESOLVING_ENVIRONMENT", "1")
        .env("NV_RESOLVING_ENVIRONMENT", "1")
        .current_dir(neutral_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|err| ShellEnvError::Failed(err.to_string()))?;
    let Some(mut stdout) = child.stdout.take() else {
        kill(&mut child);
        return Err(ShellEnvError::Failed(
            "its output cannot be read".to_string(),
        ));
    };
    // Read up to the closing marker rather than to end of file: something the rc files
    // start in the background can keep the pipe open after the shell exits.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut scanner = Scanner::default();
        let mut chunk = [0u8; 8192];
        let scan = loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break Scan::Ended,
                Ok(n) => match scanner.feed(&chunk[..n]) {
                    Scan::More => {}
                    done => break done,
                },
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break Scan::Ended,
            }
        };
        let _ = tx.send(scan);
    });
    let mut exited_at = None;
    let scan = loop {
        match rx.recv_timeout(POLL) {
            Ok(scan) => break scan,
            Err(RecvTimeoutError::Disconnected) => break Scan::Ended,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        if now >= deadline {
            kill(&mut child);
            return Err(ShellEnvError::Timeout);
        }
        // Once the shell exits its output ends, unless something holds the pipe open: a
        // job it started, or a process another thread forked while the pipe was new.
        match exited_at {
            None if has_exited(&child) => exited_at = Some(now),
            Some(at) if now - at > EXIT_GRACE => break Scan::Held,
            _ => {}
        }
    };
    match scan {
        Scan::Env(bytes) => {
            // Only the shell: what its rc files started lives on, as in VS Code.
            let exited = has_exited(&child);
            let _ = child.kill();
            match child.wait() {
                Ok(status) if exited && !status.success() => Err(exit_error(status)),
                _ => Ok(parse(&bytes)),
            }
        }
        Scan::Held => match kill(&mut child) {
            Some(status) if !status.success() => Err(exit_error(status)),
            // It may have printed the environment, still unread: a failed read, not an
            // empty environment.
            _ => Err(ShellEnvError::Failed(format!(
                "its output was still open {} ms after it exited",
                EXIT_GRACE.as_millis()
            ))),
        },
        Scan::TooLarge => {
            kill(&mut child);
            Err(ShellEnvError::Failed(format!(
                "the environment is over {} MiB",
                ENV_CAP >> 20
            )))
        }
        Scan::Ended | Scan::More => {
            // The output ended before the environment: how the shell exits says why.
            while !has_exited(&child) {
                if Instant::now() >= deadline {
                    kill(&mut child);
                    return Err(ShellEnvError::Timeout);
                }
                std::thread::sleep(POLL);
            }
            match kill(&mut child) {
                Some(status) if !status.success() => Err(exit_error(status)),
                _ => Ok(BTreeMap::new()),
            }
        }
    }
}

fn exit_error(status: ExitStatus) -> ShellEnvError {
    ShellEnvError::Exit {
        code: status.code(),
        signal: status.signal(),
    }
}

/// The shell has exited. It is left unreaped, so its id still names its group.
fn has_exited(child: &Child) -> bool {
    // SAFETY: an all-zero `siginfo_t` is valid, and `waitid` only fills it in; `WNOWAIT`
    // leaves the shell to be reaped by `kill`.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(
            libc::P_PID,
            child.id() as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        );
        #[cfg(target_os = "macos")]
        let pid = info.si_pid;
        #[cfg(not(target_os = "macos"))]
        let pid = info.si_pid();
        found == 0 && pid != 0
    }
}

/// End the probe's process group, then reap the shell: how it exited.
fn kill(child: &mut Child) -> Option<ExitStatus> {
    // SAFETY: `killpg` only sends a signal to the group `process_group(0)` made; the shell
    // is not reaped yet, so its id still names that group.
    unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
    child.wait().ok()
}

/// The probe's flags and command for `shell` (VS Code `getUnixShellEnvironment`): csh and
/// tcsh take `-ic`, PowerShell `-Login -Command`, every other shell `-i -l -c`. PowerShell
/// and nu hand the printing to `/bin/sh`, which inherits their environment.
fn probe_args(shell: &Path) -> Vec<String> {
    let print = format!("printf {MARK}; /usr/bin/env -0; printf {MARK}");
    let name = shell
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let (flags, command): (&[&str], String) = match &*name {
        "pwsh" | "pwsh-preview" | "powershell" | "powershell-preview" => {
            (&["-Login", "-Command"], format!("& /bin/sh -c '{print}'"))
        }
        "nu" => (&["-i", "-l", "-c"], format!("^/bin/sh -c '{print}'")),
        "tcsh" | "csh" => (&["-ic"], print),
        _ => (&["-i", "-l", "-c"], print),
    };
    flags
        .iter()
        .map(|f| f.to_string())
        .chain([command])
        .collect()
}

/// `env -0` output as variables, without the probe's own.
fn parse(bytes: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(bytes)
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(name, _)| !name.is_empty() && !DROPPED.contains(name))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Scan {
    More,
    /// What was between the markers.
    Env(Vec<u8>),
    TooLarge,
    /// The output closed first.
    Ended,
    /// The shell exited, and its output stayed open past [`EXIT_GRACE`].
    Held,
}

/// Finds the environment between the two markers as the probe's output arrives, holding
/// only the end of the output before the first marker (where a marker may be cut off) and
/// at most [`ENV_CAP`] bytes after it.
#[derive(Default)]
struct Scanner {
    opened: bool,
    buf: Vec<u8>,
    /// Where in `buf` a marker can still start.
    from: usize,
}

impl Scanner {
    fn feed(&mut self, chunk: &[u8]) -> Scan {
        self.buf.extend_from_slice(chunk);
        while let Some(at) = self.buf[self.from..]
            .windows(MARK.len())
            .position(|w| w == MARK.as_bytes())
            .map(|i| self.from + i)
        {
            if self.opened {
                self.buf.truncate(at);
                return Scan::Env(std::mem::take(&mut self.buf));
            }
            self.opened = true;
            self.buf.drain(..at + MARK.len());
            self.from = 0;
        }
        let keep = MARK.len() - 1;
        if !self.opened && self.buf.len() > keep {
            self.buf.drain(..self.buf.len() - keep);
        }
        if self.buf.len() > ENV_CAP {
            return Scan::TooLarge;
        }
        self.from = self.buf.len().saturating_sub(keep);
        Scan::More
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_found_however_the_output_is_cut() {
        let out = format!("noise {MARK}A=1\0B=x=y\0{MARK} more noise");
        for size in 1..=out.len() {
            let mut scanner = Scanner::default();
            let scan = out
                .as_bytes()
                .chunks(size)
                .map(|c| scanner.feed(c))
                .find(|s| *s != Scan::More);
            assert_eq!(scan, Some(Scan::Env(b"A=1\0B=x=y\0".to_vec())), "{size}");
            assert!(scanner.buf.is_empty());
        }
    }

    #[test]
    fn output_before_the_environment_is_not_kept_and_the_environment_is_capped() {
        let mut scanner = Scanner::default();
        for _ in 0..1000 {
            assert_eq!(scanner.feed(&[b'x'; 8192]), Scan::More);
            assert!(scanner.buf.len() < MARK.len());
        }
        assert_eq!(scanner.feed(MARK.as_bytes()), Scan::More);
        let mut scan = Scan::More;
        for _ in 0..=ENV_CAP / 8192 {
            scan = scanner.feed(&[b'x'; 8192]);
        }
        assert_eq!(scan, Scan::TooLarge);
    }

    #[test]
    fn a_wait_with_a_timeout_gives_up_on_a_pending_read_and_sees_a_finished_one() {
        let probe = Arc::new(Probe::default());
        let started = Instant::now();
        assert!(probe.wait_timeout(Duration::from_millis(50)).is_none());
        assert!(started.elapsed() >= Duration::from_millis(50));
        let waiter = {
            let probe = probe.clone();
            std::thread::spawn(move || probe.wait_timeout(Duration::from_secs(30)).cloned())
        };
        std::thread::sleep(Duration::from_millis(20));
        probe.finish(Ok(BTreeMap::new()));
        assert_eq!(waiter.join().unwrap(), Some(Ok(BTreeMap::new())));
        assert!(probe.wait_timeout(Duration::ZERO).is_some());
    }

    #[test]
    fn a_read_that_stops_without_a_result_fails() {
        // The probe thread ends (or panics) before `finish`: waiters still get an answer.
        let probe = Arc::new(Probe::default());
        drop(FinishOnDrop(probe.clone()));
        assert!(matches!(
            probe.result(),
            Some(Err(ShellEnvError::Failed(_)))
        ));
        let probe = Arc::new(Probe::default());
        let guard = FinishOnDrop(probe.clone());
        guard.0.finish(Ok(BTreeMap::new()));
        drop(guard);
        assert_eq!(probe.result(), Some(&Ok(BTreeMap::new())));
    }

    #[test]
    fn each_shell_gets_vs_codes_flags() {
        let flags = |shell: &str| {
            let mut args = probe_args(Path::new(shell));
            args.pop();
            args
        };
        assert_eq!(flags("/bin/zsh"), ["-i", "-l", "-c"]);
        assert_eq!(flags("/opt/homebrew/bin/fish"), ["-i", "-l", "-c"]);
        assert_eq!(flags("/bin/tcsh"), ["-ic"]);
        assert_eq!(flags("/bin/csh"), ["-ic"]);
        assert_eq!(flags("/usr/local/bin/pwsh"), ["-Login", "-Command"]);
        assert_eq!(flags("/usr/local/bin/pwsh-preview"), ["-Login", "-Command"]);
        assert_eq!(flags("/opt/homebrew/bin/nu"), ["-i", "-l", "-c"]);
        let pwsh = probe_args(Path::new("pwsh"));
        assert!(pwsh[2].starts_with("& /bin/sh -c '"), "{}", pwsh[2]);
        let nu = probe_args(Path::new("nu"));
        assert!(nu[3].starts_with("^/bin/sh -c '"), "{}", nu[3]);
    }

    #[test]
    fn errors_read_as_vs_codes() {
        let exit = |code, signal| ShellEnvError::Exit { code, signal }.to_string();
        assert_eq!(
            exit(Some(3), None),
            "Unable to resolve your shell environment: Unexpected exit code from spawned \
             shell (code 3, signal null)"
        );
        assert!(exit(None, Some(libc::SIGTERM)).ends_with("(code null, signal SIGTERM)"));
    }
}
