//! The crash report: a panic hook that writes `~/Library/Logs/notvscode/crash-<ts>.txt`
//! (spec section 5). VS Code has no equivalent file (Electron's crashpad is not in the JS
//! bundle), so the format and the retention (20 reports) are ours.
//!
//! The hook must never be the thing that crashes. A panic inside a panic hook aborts the
//! process (std's `MustAbort::PanicInHook`), so the report is written on a short-lived helper
//! thread, where a failing writer unwinds into `catch_unwind` and is only a line on stderr.
//! A panic that repeats (p7 catches panics and goes on in the file watcher, the language
//! client, the background parser and the navigation history) writes one report per site, and
//! at most [`MAX_PER_MINUTE`] reports a minute (pre-audit T1-04): each report symbolicates a
//! backtrace, which costs tens of MB and 100+ ms.
use chrono::{DateTime, SecondsFormat, Utc};
use std::{
    backtrace::Backtrace,
    cell::Cell,
    collections::{HashSet, VecDeque},
    fs, io,
    io::Write,
    panic::{self, AssertUnwindSafe, PanicHookInfo},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// How many crash reports the directory keeps.
pub const KEEP_REPORTS: usize = 20;
/// How many reports the hook writes in any minute.
pub const MAX_PER_MINUTE: usize = 5;

/// What every report says about the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrashContext {
    pub product: String,
    pub version: String,
    pub commit: String,
    pub os: String,
    pub arch: String,
}

/// One panic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanicReport {
    pub message: String,
    pub location: Option<String>,
    pub thread: String,
    pub backtrace: String,
    /// Panics the rate limit left out since the last report.
    pub suppressed: usize,
}

/// Writes one report into a directory and says where.
pub type ReportWriter =
    Arc<dyn Fn(&Path, &CrashContext, &PanicReport) -> io::Result<PathBuf> + Send + Sync>;

type Hook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync + 'static>;

/// `<home>/Library/Logs/notvscode`. Pure: never reads the environment.
pub fn log_dir(home: &Path) -> PathBuf {
    home.join("Library/Logs/notvscode")
}

/// `crash-20261002T141500Z.txt` (UTC, `%Y%m%dT%H%M%SZ`): names sort in time order.
pub fn report_file_name(at: DateTime<Utc>) -> String {
    format!("crash-{}.txt", at.format("%Y%m%dT%H%M%SZ"))
}

/// The report's text.
pub fn render(ctx: &CrashContext, report: &PanicReport, at: DateTime<Utc>) -> String {
    let mut out = format!(
        "{} {} ({}) crash report\nTime: {}\nOS: {} {}\nThread: {}\nLocation: {}\nMessage: {}\n",
        ctx.product,
        ctx.version,
        ctx.commit,
        at.to_rfc3339_opts(SecondsFormat::Secs, true),
        ctx.os,
        ctx.arch,
        report.thread,
        report.location.as_deref().unwrap_or("unknown"),
        report.message,
    );
    if report.suppressed > 0 {
        out.push_str(&format!(
            "Suppressed: {} earlier panics were not reported\n",
            report.suppressed
        ));
    }
    out.push_str("\nBacktrace:\n");
    out.push_str(&report.backtrace);
    out
}

fn is_report_name(name: &str) -> bool {
    name.starts_with("crash-") && name.ends_with(".txt")
}

/// Writes the report into `dir` (created if needed) and never overwrites: on a name clash the
/// name gets `-1` .. `-99` before `.txt`. Then keeps the newest [`KEEP_REPORTS`].
pub fn write_report(
    dir: &Path,
    ctx: &CrashContext,
    report: &PanicReport,
    at: DateTime<Utc>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let text = render(ctx, report, at);
    let base = report_file_name(at);
    let stem = base.trim_end_matches(".txt");
    for n in 0..100 {
        let name = if n == 0 {
            base.clone()
        } else {
            format!("{stem}-{n}.txt")
        };
        let path = dir.join(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                let _ = prune(dir, KEEP_REPORTS);
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "100 crash reports in one second",
    ))
}

fn report_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_report_name(n))
        .collect();
    names.sort();
    Ok(names)
}

/// Keeps the newest `keep` files named `crash-*.txt` (by name, which sorts by time) and
/// returns how many it removed. Never called at startup (pre-audit T5-09).
pub fn prune(dir: &Path, keep: usize) -> io::Result<usize> {
    let names = report_names(dir)?;
    let excess = names.len().saturating_sub(keep);
    let mut removed = 0;
    for name in &names[..excess] {
        if fs::remove_file(dir.join(name)).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// The newest report, if any.
pub fn latest_report(dir: &Path) -> Option<PathBuf> {
    report_names(dir).ok()?.pop().map(|n| dir.join(n))
}

/// Whether the hook writes a report for a panic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Write it; `suppressed` panics were left out since the last report.
    Report {
        suppressed: usize,
    },
    Suppress,
}

/// One report per panic site per process, and at most [`MAX_PER_MINUTE`] a minute.
#[derive(Default, Debug)]
pub struct RateLimit {
    sites: HashSet<String>,
    recent: VecDeque<Instant>,
    suppressed: usize,
}

impl RateLimit {
    pub fn admit(&mut self, site: &str, now: Instant) -> Admit {
        while self
            .recent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= Duration::from_secs(60))
        {
            self.recent.pop_front();
        }
        if self.sites.contains(site) || self.recent.len() >= MAX_PER_MINUTE {
            self.suppressed += 1;
            return Admit::Suppress;
        }
        self.sites.insert(site.to_string());
        self.recent.push_back(now);
        Admit::Report {
            suppressed: std::mem::take(&mut self.suppressed),
        }
    }
}

thread_local! {
    /// Set on the hook's helper thread: a panic there (a failing writer) is not reported.
    static REPORTING: Cell<bool> = const { Cell::new(false) };
}

fn payload_message(info: &PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "Box<dyn Any>".to_string()
    }
}

/// Reads the current thread's name without touching Rust's thread-local `std::thread::current()`,
/// which panics during late TLS teardown and would abort inside a panic hook (M-1). On Linux the
/// name is cut to 15 bytes, and a thread without one has the name of the thread that started it.
pub fn current_thread_name() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: `pthread_self()` is always valid; `buf` is a writable NUL-terminated buffer.
        let rc = unsafe {
            libc::pthread_getname_np(
                libc::pthread_self(),
                buf.as_mut_ptr().cast::<libc::c_char>(),
                buf.len(),
            )
        };
        if rc == 0 {
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            if len > 0 {
                return String::from_utf8_lossy(&buf[..len]).into_owned();
            }
        }
        "<unnamed>".to_string()
    }
    #[cfg(not(unix))]
    {
        "<unnamed>".to_string()
    }
}

/// The hook: report the panic (unless the rate limit says no), then run `previous`.
///
/// Note: if `write` panics on the helper thread while the panicking thread holds the stderr
/// lock (e.g. a panic inside an `eprintln!` `Display` impl), the helper's `previous(info)`
/// could block on stderr while the hook waits on `join`.
pub fn make_hook(dir: PathBuf, ctx: CrashContext, write: ReportWriter, previous: Hook) -> Hook {
    let limit = Mutex::new(RateLimit::default());
    Box::new(move |info| {
        if REPORTING.try_with(Cell::get).unwrap_or(false) {
            previous(info);
            return;
        }
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let site = location.clone().unwrap_or_default();
        let admit = limit
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .admit(&site, Instant::now());
        if let Admit::Report { suppressed } = admit {
            let message = payload_message(info);
            let thread = current_thread_name();
            // Captured here (it is this thread's stack); symbolicated on the helper.
            let backtrace = Backtrace::force_capture();
            let (dir, ctx, write) = (dir.clone(), ctx.clone(), write.clone());
            let helper = std::thread::Builder::new()
                .name("notvscode-crash-report".into())
                .spawn(move || {
                    REPORTING.with(|r| r.set(true));
                    let report = PanicReport {
                        message,
                        location,
                        thread,
                        backtrace: backtrace.to_string(),
                        suppressed,
                    };
                    panic::catch_unwind(AssertUnwindSafe(|| write(&dir, &ctx, &report)))
                });
            let outcome = match helper {
                Ok(h) => h.join().map_err(|_| ()).and_then(|r| r.map_err(|_| ())),
                Err(_) => Err(()),
            };
            match outcome {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => eprintln!("notvscode: could not write the crash report: {e}"),
                Err(()) => eprintln!("notvscode: could not write the crash report"),
            }
        }
        previous(info);
    })
}

/// Installs the hook process-wide, with std's hook (the stderr message) as `previous`.
pub fn install_hook(dir: PathBuf, ctx: CrashContext) {
    let previous = panic::take_hook();
    let write: ReportWriter = Arc::new(|dir: &Path, ctx: &CrashContext, r: &PanicReport| {
        write_report(dir, ctx, r, Utc::now())
    });
    panic::set_hook(make_hook(dir, ctx, write, previous));
}
