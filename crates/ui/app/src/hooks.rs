//! The launch glue around the window (plan 7E Task 5, as pre-audit R1 rewrites it on 7C's
//! launch path): what `main` does before the instance claim, and the log and crash report of
//! the primary process. The pure half lives here so `tests/` can reach it; `main` reads the
//! environment (`HOME`, `RUST_LOG`, the terminal) and passes it in.
//!
//! The order in `main` (AM-7E-C1-1 R1):
//! 1. parse and [`decide`]: `--help`, `--version` and a goto format error print and exit before
//!    anything else is touched (T5-08);
//! 2. stdin (`-`) and `--wait`, as `cli.js` does them before it starts the app;
//! 3. `claim_instance` forwards the words; the primary parses them with the same parser;
//! 4. the log and the crash hook, in the primary only (T2-03) — [`log_setup`];
//! 5. 7C's `windows_to_open` with the plan's paths ([`startup_words`]), never the raw words.
//!
//! The plan's `Hooks::attach` is not built: 7C's `on_open_urls` and `on_reopen` handlers
//! stay, and `notvscode://` URLs go through `nv_shell::open_paths::open_urls` (T5-01).
use nv_launch::{
    cli::{Args, CliError, usage, version_text},
    crash::CrashContext,
    urls::LaunchPlan,
};
use std::{
    ffi::OsString,
    fs, io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// What `--version` and `--help` say about the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionInfo {
    pub name_long: &'static str,
    pub exe: &'static str,
    pub version: &'static str,
    pub commit: String,
    pub arch: &'static str,
}

impl VersionInfo {
    /// `CARGO_PKG_VERSION`; the commit is `NOTVSCODE_COMMIT` at build time (bundle.sh sets it).
    pub fn current() -> VersionInfo {
        VersionInfo {
            name_long: "notvscode",
            exe: "notvscode",
            version: env!("CARGO_PKG_VERSION"),
            commit: option_env!("NOTVSCODE_COMMIT").unwrap_or("").to_string(),
            arch: node_arch(std::env::consts::ARCH),
        }
    }
}

/// Node's `process.arch` for Rust's architecture name (what `cs` prints).
pub fn node_arch(rust_arch: &'static str) -> &'static str {
    match rust_arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    }
}

/// What the launch does with its command line.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Print and exit (help, version, a goto format error).
    Exit {
        stdout: String,
        stderr: String,
        code: i32,
    },
    /// Start (or hand the words to the running instance).
    Run(Args),
}

/// `cli.js` `Us`: a parse error is printed on stderr and the process returns (exit 0, nothing
/// opens); help wins over version, and both over everything else (T3-09). `console.log`
/// adds the last newline.
pub fn decide(args: Result<Args, CliError>, v: &VersionInfo, columns: usize) -> Decision {
    let args = match args {
        Ok(args) => args,
        Err(err) => {
            return Decision::Exit {
                stdout: String::new(),
                stderr: format!("{err}\n"),
                code: 0,
            };
        }
    };
    if args.help {
        return Decision::Exit {
            stdout: format!("{}\n", usage(v.name_long, v.exe, v.version, columns)),
            stderr: String::new(),
            code: 0,
        };
    }
    if args.version {
        return Decision::Exit {
            stdout: format!("{}\n", version_text(v.version, &v.commit, v.arch)),
            stderr: String::new(),
            code: 0,
        };
    }
    Decision::Run(args)
}

/// `randomPath`'s alphabet.
const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// `len` characters of [`ALPHABET`], different on every call.
pub fn random_name(len: usize) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut x = nanos
        ^ (u64::from(std::process::id()) << 32)
        ^ COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (0..len)
        .map(|_| {
            // xorshift64*
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
            ALPHABET[(r >> 33) as usize % ALPHABET.len()] as char
        })
        .collect()
}

/// A new file `<dir>/<prefix><random>` (mode 0600), never one that exists.
fn create_unique(dir: &Path, prefix: &str, len: usize) -> io::Result<(PathBuf, fs::File)> {
    for _ in 0..100 {
        let path = dir.join(format!("{prefix}{}", random_name(len)));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary name",
    ))
}

/// `cli.js` for a lone `-` when stdin is not a terminal (T3-11): stdin goes into
/// `<tmp>/code-stdin-XXX` (`randomPath(tmpdir(), "code-stdin", 3)`, mode 0600), which then
/// opens like any file. VS Code streams while the app opens it; this reads it first.
pub fn stdin_file(dir: &Path, input: &mut dyn io::Read) -> io::Result<PathBuf> {
    let (path, mut file) = create_unique(dir, "code-stdin-", 3)?;
    io::copy(input, &mut file)?;
    Ok(path)
}

/// `--wait`'s marker (`cli.js` `Es`: an empty file at `randomPath(tmpdir())`).
pub fn wait_marker(dir: &Path) -> io::Result<PathBuf> {
    create_unique(dir, "", 8).map(|(path, _)| path)
}

/// `cli.js` `oe`: `extra` goes before a `--`, else at the end.
pub fn with_extra_words(words: &[OsString], extra: &[OsString]) -> Vec<OsString> {
    let mut out = words.to_vec();
    let at = out.iter().position(|w| w == "--").unwrap_or(out.len());
    out.splice(at..at, extra.iter().cloned());
    out
}

/// The words without `-` (`t.filter(c => c !== "-")`).
pub fn without_stdin_dash(words: &[OsString]) -> Vec<OsString> {
    words.iter().filter(|w| *w != "-").cloned().collect()
}

/// `--wait`: polls until `marker` is gone (0), or the app process it started exits with a
/// failure (its code; a signal is 1). A process that exits 0 handed the files to the running
/// instance, which deletes the marker when they close (`cli.js`: `Promise.race([whenDeleted
/// (marker), child "exit" with code != 0 or a signal])`).
pub fn wait_for_marker(
    marker: &Path,
    mut child_exit: impl FnMut() -> Option<i32>,
    interval: Duration,
) -> i32 {
    let mut child_done = false;
    loop {
        if !marker.exists() {
            return 0;
        }
        if !child_done && let Some(code) = child_exit() {
            if code != 0 {
                return code;
            }
            child_done = true;
        }
        std::thread::sleep(interval);
    }
}

/// The plan's paths as words for 7C's `windows_to_open`: folders, then files (a diff's two
/// open as one compare editor afterwards). Never an option, never a goto suffix.
pub fn startup_words(plan: &LaunchPlan) -> Vec<OsString> {
    plan.folders
        .iter()
        .chain(plan.files.iter().map(|t| &t.path))
        .map(|p| p.clone().into_os_string())
        .collect()
}

/// The primary process's log: the subscriber over the log file under `home`, or stderr alone
/// when there is no home or the directory cannot be written. Building it installs nothing
/// (T5-07); [`LogSetup::install`] does.
pub struct LogSetup {
    pub log_dir: Option<PathBuf>,
    subscriber: Box<dyn tracing::Subscriber + Send + Sync>,
}

/// The home directory used for the file log and crash hook: `None` for a pinned window
/// (`NOTVSCODE_WINDOW_BOUNDS`, parity capture), which is not the primary instance and must
/// not write under `~/Library/Logs/notvscode` (AM-7E-C1-1).
pub fn log_home(bounds_set: bool, home: Option<&Path>) -> Option<&Path> {
    if bounds_set { None } else { home }
}

/// `<home>/Library/Logs/notvscode` and its subscriber.
pub fn log_setup(home: Option<&Path>, filter: &str) -> LogSetup {
    if let Some(home) = home {
        let dir = nv_launch::crash::log_dir(home);
        match nv_launch::logfile::subscriber(&dir, filter) {
            Ok(subscriber) => {
                return LogSetup {
                    log_dir: Some(dir),
                    subscriber: Box::new(subscriber),
                };
            }
            Err(e) => eprintln!("notvscode: cannot write the log in {}: {e}", dir.display()),
        }
    }
    LogSetup {
        log_dir: None,
        subscriber: Box::new(nv_launch::logfile::stderr_subscriber(filter)),
    }
}

impl LogSetup {
    /// Process-wide: the subscriber, and the crash hook when there is a log directory.
    pub fn install(self, ctx: CrashContext) {
        let _ = tracing::subscriber::set_global_default(self.subscriber);
        if let Some(dir) = self.log_dir {
            nv_launch::crash::install_hook(dir, ctx);
        }
    }
}

/// The crash report's header for this build.
pub fn crash_context(v: &VersionInfo, os_version: &str) -> CrashContext {
    CrashContext {
        product: v.name_long.to_string(),
        version: v.version.to_string(),
        commit: if v.commit.is_empty() {
            "unknown".to_string()
        } else {
            v.commit.clone()
        },
        os: if os_version.is_empty() {
            "macOS".to_string()
        } else {
            format!("macOS {os_version}")
        },
        arch: std::env::consts::ARCH.to_string(),
    }
}

/// The shell command's production environment (plan 7E Task 8): the link in `/usr/local/bin`,
/// the bundle this binary runs from, `osascript` for privileges. Only `main` installs it.
pub fn shell_command_env(exe: &Path) -> nv_shell::shell_command::ShellCommandEnv {
    nv_shell::shell_command::ShellCommandEnv {
        link_dir: PathBuf::from("/usr/local/bin"),
        app_root: nv_launch::install::app_root(exe),
        elevate: std::sync::Arc::new(nv_launch::install::Osascript),
    }
}
