//! The log file: `~/Library/Logs/notvscode/notvscode.log`, 10 MiB, three rotated files.
//!
//! A declared deviation from VS Code, which writes one folder per session under
//! `<userData>/logs/<YYYYMMDDTHHMMSS>` with `main.log`, `window1/renderer.log`, … (MAIN 425272;
//! spdlog rotating 5 MB × 6, MAIN 802913) and deletes all but the newest 9 sessions 10 s after
//! start (SP 300426). The lines follow VS Code's spdlog pattern, `%Y-%m-%d %H:%M:%S.%e [%l] %v`
//! (local time, milliseconds, `[info]`), so the logs read the same (pre-audit T2-01).
//!
//! The file is unbuffered (one `write(2)` per event), so the last lines before a crash are on
//! disk (T2-04). Only the primary process opens it (T2-03, the app's `main`); a writer that
//! finds its file rotated away by another process opens the new one instead of rotating again.
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::{
    EnvFilter,
    fmt::{FmtContext, FormatEvent, FormatFields, MakeWriter, format},
    layer::SubscriberExt,
    registry::LookupSpan,
};

pub const LOG_FILE: &str = "notvscode.log";
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// `notvscode.log.1` .. `notvscode.log.3`.
pub const KEEP_ROTATED: usize = 3;

/// An append-only file that is renamed to `.1` (and `.1` to `.2`, …) before a write that would
/// take it past `max` bytes.
pub struct RollingFile {
    dir: PathBuf,
    file: File,
    written: u64,
    max: u64,
    keep: usize,
}

fn open_log(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

impl RollingFile {
    /// Creates `dir` if needed and appends to the log there. The size counts what the file
    /// already holds (T2-02).
    pub fn open(dir: &Path, max_bytes: u64, keep: usize) -> io::Result<RollingFile> {
        fs::create_dir_all(dir)?;
        let file = open_log(&dir.join(LOG_FILE))?;
        let written = file.metadata()?.len();
        Ok(RollingFile {
            dir: dir.to_path_buf(),
            file,
            written,
            max: max_bytes,
            keep,
        })
    }

    fn path(&self, n: usize) -> PathBuf {
        if n == 0 {
            self.dir.join(LOG_FILE)
        } else {
            self.dir.join(format!("{LOG_FILE}.{n}"))
        }
    }

    /// Whether the file at the log's path is still the one this writer has open.
    fn still_current(&self) -> io::Result<bool> {
        let ours = self.file.metadata()?;
        Ok(
            fs::metadata(self.path(0))
                .is_ok_and(|m| m.ino() == ours.ino() && m.dev() == ours.dev()),
        )
    }

    fn reopen(&mut self) -> io::Result<()> {
        self.file = open_log(&self.path(0))?;
        self.written = self.file.metadata()?.len();
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        let ignore_missing = |r: io::Result<()>| match r {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
        if self.keep == 0 {
            ignore_missing(fs::remove_file(self.path(0)))?;
        } else {
            ignore_missing(fs::remove_file(self.path(self.keep)))?;
            for n in (1..self.keep).rev() {
                ignore_missing(fs::rename(self.path(n), self.path(n + 1)))?;
            }
            fs::rename(self.path(0), self.path(1))?;
        }
        self.reopen()
    }

    fn before_write(&mut self, len: u64) -> io::Result<()> {
        // Another writer appends too (and may have rotated): the size is the file's.
        self.written = self.file.metadata()?.len();
        if self.written > 0 && self.written + len > self.max {
            if !self.still_current()? {
                self.reopen()?;
                if self.written == 0 || self.written + len <= self.max {
                    return Ok(());
                }
            }
            self.rotate()?;
        }
        Ok(())
    }
}

impl Write for RollingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.before_write(buf.len() as u64)?;
        // One write per event: an event is never split across files.
        self.file.write_all(buf)?;
        self.written += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// The file behind a lock, for the subscriber.
#[derive(Clone)]
pub struct SharedLog(Arc<Mutex<RollingFile>>);

impl SharedLog {
    pub fn new(f: RollingFile) -> SharedLog {
        SharedLog(Arc::new(Mutex::new(f)))
    }
}

/// One event's write, under the lock.
pub struct LogWriter<'a>(MutexGuard<'a, RollingFile>);

impl Write for LogWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<'a> MakeWriter<'a> for SharedLog {
    type Writer = LogWriter<'a>;
    fn make_writer(&'a self) -> LogWriter<'a> {
        // A panic while a write held the lock does not stop the log.
        LogWriter(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// spdlog's level names, as VS Code's log lines show them.
fn level_name(level: &Level) -> &'static str {
    match *level {
        Level::TRACE => "trace",
        Level::DEBUG => "debug",
        Level::INFO => "info",
        Level::WARN => "warning",
        Level::ERROR => "error",
    }
}

/// `2026-10-02 14:15:00.123 [info] message key=value`.
struct VsCodeLine;

impl<S, N> FormatEvent<S, N> for VsCodeLine
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: format::Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        write!(
            writer,
            "{} [{}] ",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            level_name(event.metadata().level())
        )?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

/// Whether `line` starts the way VS Code's log lines do: `YYYY-MM-DD HH:MM:SS.mmm [level] `.
pub fn line_prefix_is_vscode_pattern(line: &str) -> bool {
    let b = line.as_bytes();
    let shape = b"dddd-dd-dd dd:dd:dd.ddd [";
    if b.len() < shape.len() + 3 {
        return false;
    }
    let fixed = shape.iter().zip(b).all(|(s, c)| match s {
        b'd' => c.is_ascii_digit(),
        s => s == c,
    });
    let rest = &line[shape.len()..];
    fixed
        && rest.split_once("] ").is_some_and(|(level, _)| {
            !level.is_empty() && level.bytes().all(|c| c.is_ascii_lowercase())
        })
}

/// Events go to stderr (with colours) and to the log in `dir` (VS Code's line pattern, no
/// ANSI). `filter` is the `RUST_LOG` value or `"info"`.
pub fn subscriber(dir: &Path, filter: &str) -> io::Result<impl Subscriber + Send + Sync> {
    let log = SharedLog::new(RollingFile::open(dir, MAX_BYTES, KEEP_ROTATED)?);
    Ok(tracing_subscriber::registry()
        .with(EnvFilter::new(filter))
        .with(tracing_subscriber::fmt::layer().with_writer(io::stderr))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .event_format(VsCodeLine)
                .with_writer(log),
        ))
}

/// Events go to stderr only: a process with no log directory.
pub fn stderr_subscriber(filter: &str) -> impl Subscriber + Send + Sync {
    tracing_subscriber::registry()
        .with(EnvFilter::new(filter))
        .with(tracing_subscriber::fmt::layer().with_writer(io::stderr))
}
