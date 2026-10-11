//! Child processes that take their descendants with them. Each child leads its own session
//! and process group (`setsid`, as VS Code's `detached` spawn), and killing it signals the
//! whole group, so what a shell, launcher or npm shim
//! started (the `sleep` in `sh -c "sleep 30; true"`, the native binary behind a node
//! wrapper) never outlives it holding its pipes. Agent processes, their terminals, CLI probes
//! and git all run this way. The new session also has no controlling terminal, so an
//! interactive login shell started from a terminal-launched app cannot stop itself fighting
//! for that terminal.
mod stream;
pub use stream::{CancelToken, StreamEnd, Streamed, output_streaming, output_streaming_capped};

use std::{
    io::{self, Read},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Output, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// A running child that leads its own process group. Once the child has exited or been
/// killed, what is left of its group is killed too; dropping a child that is still running
/// kills its group and reaps it.
#[derive(Debug)]
pub struct GroupChild {
    child: Child,
    /// The group was killed (or the child's exit seen and the rest of the group killed):
    /// never signal that id again, it may belong to someone else by now.
    finished: bool,
}

/// Spawn `cmd` as the leader of a new session and process group.
pub fn spawn(cmd: &mut Command) -> io::Result<GroupChild> {
    #[cfg(unix)]
    // SAFETY: the closure runs in the forked child before exec and only calls setsid, which
    // is async-signal-safe; it allocates nothing and touches no lock.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(cmd, || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(GroupChild {
        child: cmd.spawn()?,
        finished: false,
    })
}

impl GroupChild {
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// [`Child::try_wait`]; when the child has exited, the rest of its group is killed.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.kill_group();
        }
        Ok(status)
    }

    /// [`Child::wait`]; then the rest of the group is killed.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.kill_group();
        Ok(status)
    }

    /// SIGKILL the whole group now and reap the child (a killed child exits at once). A
    /// process the group was forking at that moment can miss the signal (macOS does not
    /// retry the fork), so the group is swept again once the child is gone. Bounded: a child
    /// that has not exited within [`REAP_WAIT`] (stuck in the kernel) is left to a later
    /// `wait`, which sweeps then.
    pub fn kill(&mut self) {
        if !self.finished {
            signal_group(self.child.id(), libc::SIGKILL);
        }
        let _ = self.child.kill();
        let deadline = Instant::now() + REAP_WAIT;
        while !self.finished && Instant::now() < deadline {
            match self.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    /// SIGTERM the whole group: a request to stop that lets git remove its lock files. The
    /// caller waits and falls back to [`kill_and_wait`](Self::kill_and_wait).
    pub fn terminate_group(&self) {
        if !self.finished {
            signal_group(self.child.id(), libc::SIGTERM);
        }
    }

    /// Kill the group and reap the child, however long that takes.
    pub fn kill_and_wait(&mut self) -> Option<ExitStatus> {
        self.kill();
        self.wait().ok()
    }

    /// The child has exited: kill what is left of its group, until nothing is.
    fn kill_group(&mut self) {
        if std::mem::replace(&mut self.finished, true) {
            return;
        }
        // Each pass signals the members there are; one forked meanwhile gets the next.
        for _ in 0..SWEEPS {
            if !signal_group(self.child.id(), libc::SIGKILL) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
}

/// How many times [`GroupChild::kill_group`] signals a group that still has members (1 ms
/// apart). Stragglers of a fork race need one or two; a group kept alive by a zombie whose
/// parent left it would take them all.
const SWEEPS: usize = 20;

/// How long [`GroupChild::kill`] waits for the killed child to exit.
pub const REAP_WAIT: Duration = Duration::from_millis(100);

/// Send `signal` to process group `pgid`. False when it has no members left (or cannot be signalled).
fn signal_group(pgid: u32, signal: libc::c_int) -> bool {
    #[cfg(unix)]
    if let Ok(pgid) = libc::pid_t::try_from(pgid) {
        // SAFETY: killpg only sends a signal. The group id is a child's pid, never 0, -1 or
        // the app's group. While any member of the group lives, or the unreaped leader, the id
        // stays reserved; once the leader is reaped and the group empty, the id could in
        // principle be reused by a new group leader in the moment before this call, which is
        // the only (negligible) risk.
        return unsafe { libc::killpg(pgid, signal) } == 0;
    }
    false
}

impl Drop for GroupChild {
    fn drop(&mut self) {
        if !self.finished {
            self.kill_and_wait();
        }
    }
}

/// Output read so far from one pipe, and whether it reached end of file.
#[derive(Default)]
struct Captured {
    bytes: Vec<u8>,
    done: bool,
}

/// Run `cmd` with stdin closed, collecting its output; kill its group and fail with
/// [`io::ErrorKind::TimedOut`] if it has not exited within `timeout` (a CLI waiting on a
/// prompt, a login shell stuck in an rc file, git waiting on a lock). Output is collected
/// until `timeout` at most, even after the command exits: a process spawned at the same
/// moment elsewhere can inherit the pipes (macOS sets close-on-exec after creating them) and
/// hold them open long after this command is gone. Output still open [`EXIT_GRACE`] after
/// the command exits is left unread (a daemon the command started in a session of its own
/// holds the pipes, and must not hold the caller with them).
pub fn output(cmd: Command, timeout: Duration) -> io::Result<Output> {
    output_with_input(cmd, None, timeout)
}

/// How long [`output`] reads on after the command exits. Everything the command wrote is in
/// the pipes by then, so only a holder of the pipes other than the command is waited for.
pub const EXIT_GRACE: Duration = Duration::from_secs(2);

/// [`output`], with `input` written to the command's stdin (which is then closed) from a
/// thread of its own, so a command that never reads it cannot hold the call past `timeout`.
pub fn output_with_input(
    mut cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
) -> io::Result<Output> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = spawn(&mut cmd)?;
    if let (Some(input), Some(mut stdin)) = (input, child.take_stdin()) {
        let input = input.to_vec();
        thread::spawn(move || {
            // The command exiting before it reads its input shows in its exit status.
            let _ = io::Write::write_all(&mut stdin, &input);
        });
    }
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let captured = Arc::new(Mutex::new(Captured::default()));
        let sink = captured.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            if let Some(mut p) = pipe {
                while let Ok(n @ 1..) = p.read(&mut buf) {
                    let mut c = sink.lock().unwrap_or_else(|e| e.into_inner());
                    c.bytes.extend_from_slice(&buf[..n]);
                }
            }
            sink.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        });
        captured
    };
    let stdout = read(
        child
            .take_stdout()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .take_stderr()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let now = Instant::now();
    let deadline = now
        .checked_add(timeout)
        .unwrap_or_else(|| now + Duration::from_secs(100 * 365 * 24 * 3600));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                // Asked to stop first, so git can remove its lock files.
                stream::stop(&mut child);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("still running after {timeout:?}; killed"),
                ));
            }
            Err(e) => {
                child.kill_and_wait();
                return Err(e);
            }
        }
    };
    let done = |c: &Arc<Mutex<Captured>>| c.lock().unwrap_or_else(|e| e.into_inner()).done;
    let drain_until = deadline.min(Instant::now() + EXIT_GRACE);
    while !(done(&stdout) && done(&stderr)) && Instant::now() < drain_until {
        thread::sleep(Duration::from_millis(5));
    }
    let take = |c: &Arc<Mutex<Captured>>| {
        std::mem::take(&mut c.lock().unwrap_or_else(|e| e.into_inner()).bytes)
    };
    Ok(Output {
        status,
        stdout: take(&stdout),
        stderr: take(&stderr),
    })
}
