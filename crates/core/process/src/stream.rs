//! A process runner that streams stderr while the command runs and can be cancelled.
//! [`crate::output_with_input`] collects and only knows a timeout; remote git operations need
//! git's live progress lines, a cancel button and a long deadline.
use std::{
    io::{self, Read},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{EXIT_GRACE, spawn};

/// A flag shared between the caller and the runner. Cloning shares it.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug)]
pub enum StreamEnd {
    Exited(ExitStatus),
    Cancelled,
    TimedOut,
}

#[derive(Debug)]
pub struct Streamed {
    pub end: StreamEnd,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Bytes a reader hands over at a time, and how many such pieces may wait in the channel: a
/// child writing faster than the caller consumes blocks on its pipe instead of filling memory.
const READ_CHUNK: usize = 8192;
const QUEUED_CHUNKS: usize = 64;
/// An unterminated piece longer than this is delivered as it is (no terminator is coming).
const MAX_PIECE: usize = 64 * 1024;

enum Msg {
    Out(Vec<u8>),
    Err(Vec<u8>),
    Closed,
}

/// Run `cmd` (stdin closed, or `input`), collecting stdout and stderr, and call `on_stderr` on
/// the calling thread with each piece of stderr as it arrives: a piece ends at `\n` or `\r`
/// (git redraws its progress line with `\r`), and carries no terminator. An unterminated tail
/// is delivered when the pipe closes. When `cancel` is set, or `timeout` has passed, the whole
/// process group is killed (`GroupChild::kill_and_wait`) and the call returns `Cancelled` or
/// `TimedOut` with what was read so far. Output is read until `EXIT_GRACE` after the child
/// exits at most, exactly as `output_with_input`.
pub fn output_streaming(
    mut cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    cancel: &CancelToken,
    on_stderr: &mut dyn FnMut(&str),
) -> io::Result<Streamed> {
    if cancel.is_cancelled() {
        return Ok(Streamed {
            end: StreamEnd::Cancelled,
            stdout: Vec::new(),
            stderr: Vec::new(),
        });
    }
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let deadline = Instant::now() + timeout;
    let mut child = spawn(&mut cmd)?;
    if let (Some(input), Some(mut stdin)) = (input, child.take_stdin()) {
        let input = input.to_vec();
        thread::spawn(move || {
            // The command exiting before it reads its input shows in its exit status.
            let _ = io::Write::write_all(&mut stdin, &input);
        });
    }
    let (tx, rx) = mpsc::sync_channel::<Msg>(QUEUED_CHUNKS);
    let mut open = 0;
    if let Some(pipe) = child.take_stdout() {
        open += 1;
        spawn_reader(pipe, tx.clone(), Msg::Out);
    }
    if let Some(pipe) = child.take_stderr() {
        open += 1;
        spawn_reader(pipe, tx.clone(), Msg::Err);
    }
    drop(tx);

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut splitter = PieceSplitter::default();
    let mut status: Option<ExitStatus> = None;
    let mut drain_until = deadline;
    let end = loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(msg) => {
                match msg {
                    Msg::Out(b) => stdout.extend_from_slice(&b),
                    Msg::Err(b) => {
                        stderr.extend_from_slice(&b);
                        splitter.feed(&b, on_stderr);
                    }
                    Msg::Closed => open -= 1,
                }
                // Keep draining a busy pipe before looking at the clock, but never starve
                // cancellation: fall through to the checks below every message.
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open = 0,
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(s)) => {
                    status = Some(s);
                    drain_until = deadline.min(Instant::now() + EXIT_GRACE);
                }
                Ok(None) => {}
                Err(e) => {
                    child.kill_and_wait();
                    return Err(e);
                }
            }
        }
        if cancel.is_cancelled() {
            child.kill_and_wait();
            break StreamEnd::Cancelled;
        }
        match status {
            Some(s) if open == 0 => break StreamEnd::Exited(s),
            Some(s) if Instant::now() >= drain_until => break StreamEnd::Exited(s),
            None if Instant::now() >= deadline => {
                child.kill_and_wait();
                break StreamEnd::TimedOut;
            }
            _ => {}
        }
    };
    splitter.finish(on_stderr);
    Ok(Streamed {
        end,
        stdout,
        stderr,
    })
}

fn spawn_reader<R: Read + Send + 'static>(
    mut pipe: R,
    tx: mpsc::SyncSender<Msg>,
    wrap: fn(Vec<u8>) -> Msg,
) {
    thread::spawn(move || {
        let mut buf = [0u8; READ_CHUNK];
        while let Ok(n @ 1..) = pipe.read(&mut buf) {
            if tx.send(wrap(buf[..n].to_vec())).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::Closed);
    });
}

/// Cuts a byte stream into pieces ending at `\n` or `\r`, keeping the unterminated tail
/// between reads. Empty pieces (the gap of a `\r\n`, a blank line) are skipped.
#[derive(Default)]
struct PieceSplitter {
    tail: Vec<u8>,
}

impl PieceSplitter {
    fn feed(&mut self, bytes: &[u8], on_piece: &mut dyn FnMut(&str)) {
        let mut rest = bytes;
        while let Some(at) = rest.iter().position(|&b| b == b'\n' || b == b'\r') {
            self.tail.extend_from_slice(&rest[..at]);
            self.flush(on_piece);
            rest = &rest[at + 1..];
        }
        self.tail.extend_from_slice(rest);
        if self.tail.len() > MAX_PIECE {
            self.flush(on_piece);
        }
    }

    fn finish(&mut self, on_piece: &mut dyn FnMut(&str)) {
        self.flush(on_piece);
    }

    fn flush(&mut self, on_piece: &mut dyn FnMut(&str)) {
        if !self.tail.is_empty() {
            on_piece(&String::from_utf8_lossy(&self.tail));
            self.tail.clear();
        }
    }
}
