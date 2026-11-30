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

use crate::{EXIT_GRACE, GroupChild, spawn};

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

    /// Whether `other` is a clone of this token (the same operation's).
    pub fn same(&self, other: &CancelToken) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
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
    /// Output was dropped to stay within the capture bound (see [`output_streaming_capped`]).
    pub truncated: bool,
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
/// What [`output_streaming`] keeps of each of stdout and stderr: the runner is for remote git
/// operations, whose output is tens of KB.
pub const DEFAULT_MAX_CAPTURE: usize = 4 * 1024 * 1024;
/// How long a cancelled or timed-out command gets to stop after SIGTERM, before its group is
/// killed. VS Code's `ChildProcess.kill()` sends SIGTERM and waits for ever; git removes its
/// lock files on it, and a SIGKILL would leave `index.lock` behind.
pub const TERM_GRACE: Duration = Duration::from_secs(1);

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
    cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    cancel: &CancelToken,
    on_stderr: &mut dyn FnMut(&str),
) -> io::Result<Streamed> {
    output_streaming_capped(cmd, input, timeout, cancel, DEFAULT_MAX_CAPTURE, on_stderr)
}

/// [`output_streaming`] keeping at most `max_capture` bytes of stdout (its head) and of stderr
/// (its head and its tail, half each: classification needs the final `fatal:` lines);
/// `Streamed::truncated` says something was dropped. `on_stderr` still sees every piece.
pub fn output_streaming_capped(
    mut cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    cancel: &CancelToken,
    max_capture: usize,
    on_stderr: &mut dyn FnMut(&str),
) -> io::Result<Streamed> {
    if cancel.is_cancelled() {
        return Ok(Streamed {
            truncated: false,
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
    let now = Instant::now();
    // `Duration::MAX` means "no deadline": a far one.
    let deadline = now
        .checked_add(timeout)
        .unwrap_or_else(|| now + Duration::from_secs(100 * 365 * 24 * 3600));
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

    let mut stdout = Capture::head(max_capture);
    let mut stderr = Capture::head_and_tail(max_capture);
    let mut splitter = PieceSplitter::default();
    let mut status: Option<ExitStatus> = None;
    let mut drain_until = deadline;
    let end = loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(msg) => {
                match msg {
                    Msg::Out(b) => stdout.push(&b),
                    Msg::Err(b) => {
                        stderr.push(&b);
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
        // C1 N-2: through the TERM grace the pipes are still read (into the captures), so a
        // command that writes on its way out finishes its cleanup instead of blocking.
        let mut drain = |d: Duration| match rx.recv_timeout(d) {
            Ok(Msg::Out(b)) => stdout.push(&b),
            Ok(Msg::Err(b)) => {
                stderr.push(&b);
                splitter.feed(&b, on_stderr);
            }
            Ok(Msg::Closed) | Err(RecvTimeoutError::Timeout) => {}
            // Both pipes are closed: nothing to read, wait the slice out.
            Err(RecvTimeoutError::Disconnected) => thread::sleep(d),
        };
        if cancel.is_cancelled() {
            stop(&mut child, &mut drain);
            break StreamEnd::Cancelled;
        }
        match status {
            Some(s) if open == 0 => break StreamEnd::Exited(s),
            Some(s) if Instant::now() >= drain_until => break StreamEnd::Exited(s),
            None if Instant::now() >= deadline => {
                stop(&mut child, &mut drain);
                break StreamEnd::TimedOut;
            }
            _ => {}
        }
    };
    splitter.finish(on_stderr);
    let truncated = stdout.truncated || stderr.truncated;
    Ok(Streamed {
        truncated,
        end,
        stdout: stdout.finish(),
        stderr: stderr.finish(),
    })
}

/// Ask the command's group to stop (SIGTERM), give it [`TERM_GRACE`], then kill what is left.
/// While it winds down, `idle(d)` waits up to `d` between looks (sleeping, or reading the
/// command's pipes so a command that writes on its way out is not blocked on them).
pub(crate) fn stop(child: &mut GroupChild, mut idle: impl FnMut(Duration)) {
    child.terminate_group();
    let deadline = Instant::now() + TERM_GRACE;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => idle(Duration::from_millis(5)),
        }
    }
    child.kill_and_wait();
}

/// What a capture keeps of one stream: its first `head_cap` bytes and, when it has a tail,
/// its last `tail_cap`.
struct Capture {
    head: Vec<u8>,
    head_cap: usize,
    tail: Vec<u8>,
    tail_cap: usize,
    truncated: bool,
}

impl Capture {
    fn head(cap: usize) -> Capture {
        Capture {
            head: Vec::new(),
            head_cap: cap,
            tail: Vec::new(),
            tail_cap: 0,
            truncated: false,
        }
    }

    fn head_and_tail(cap: usize) -> Capture {
        Capture {
            head_cap: cap / 2,
            tail_cap: cap - cap / 2,
            ..Capture::head(0)
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        let room = self
            .head_cap
            .saturating_sub(self.head.len())
            .min(bytes.len());
        self.head.extend_from_slice(&bytes[..room]);
        let rest = &bytes[room..];
        if rest.is_empty() {
            return;
        }
        self.truncated = true;
        if self.tail_cap == 0 {
            return;
        }
        self.tail.extend_from_slice(rest);
        // Trim in batches, so the tail is not shifted on every read.
        if self.tail.len() > self.tail_cap * 2 {
            self.tail.drain(..self.tail.len() - self.tail_cap);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.tail.len() > self.tail_cap {
            self.tail.drain(..self.tail.len() - self.tail_cap);
        }
        self.head.extend_from_slice(&self.tail);
        self.head
    }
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
            // Not inside a character: an incomplete one at the end waits for its rest.
            let keep = match std::str::from_utf8(&self.tail) {
                Err(e) if e.error_len().is_none() => self.tail.len() - e.valid_up_to(),
                _ => 0,
            };
            let rest = self.tail.split_off(self.tail.len() - keep);
            self.flush(on_piece);
            self.tail = rest;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_piece_is_flushed_early_but_never_inside_a_character() {
        let mut first = vec![b'a'];
        first.extend("é".repeat(MAX_PIECE / 2).as_bytes());
        first.push("é".as_bytes()[0]); // the first byte of one more
        let second = &"é".as_bytes()[1..];
        let mut pieces = Vec::new();
        let mut splitter = PieceSplitter::default();
        splitter.feed(&first, &mut |p| pieces.push(p.to_string()));
        assert_eq!(pieces.len(), 1, "flushed early");
        splitter.feed(second, &mut |p| pieces.push(p.to_string()));
        splitter.finish(&mut |p| pieces.push(p.to_string()));
        let all = pieces.concat();
        assert!(!all.contains('\u{fffd}'), "a character was cut");
        assert_eq!(all.chars().count(), 1 + MAX_PIECE / 2 + 1);
    }
}
