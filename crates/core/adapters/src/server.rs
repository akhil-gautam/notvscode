//! The ACP side of a bridge: an agent-side JSON-RPC peer over in-process pipes.
use agent_client_protocol_schema::v1::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SessionNotification, SessionUpdate, ToolCallUpdate,
};
use nv_jsonrpc::{Incoming, Peer, Stop};
use serde_json::Value;
use std::{
    io::{PipeReader, PipeWriter, Read},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) fn to_value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// A bridge as the client sees it: the ACP pipes (for [`Peer::from_streams_stopping`]) and
/// the CLI processes behind them, which the client stops itself on quit, when no bridge
/// thread is left to.
pub struct Bridged {
    pub reader: PipeReader,
    pub writer: PipeWriter,
    pub stop: Arc<dyn Stop>,
}

/// One CLI process a bridge runs.
pub(crate) trait Process: Send + Sync {
    /// Close its stdin: it exits on EOF. Never waits. Returns whether it is closed: `false`
    /// when a write in progress holds the stdin, so the caller tries again.
    fn close_input(&self) -> bool;
    fn child(&self) -> &Mutex<Option<nv_process::GroupChild>>;
}

/// The CLI processes a bridge started, as its client's [`Stop`].
#[derive(Clone, Default)]
pub(crate) struct Processes(Arc<Mutex<Vec<Weak<dyn Process>>>>);

impl Processes {
    pub(crate) fn add(&self, process: Weak<dyn Process>) {
        let mut list = self.0.lock().unwrap_or_else(|p| p.into_inner());
        list.retain(|p| p.strong_count() > 0);
        list.push(process);
    }

    fn live(&self) -> Vec<Arc<dyn Process>> {
        let list = self.0.lock().unwrap_or_else(|p| p.into_inner());
        list.iter().filter_map(Weak::upgrade).collect()
    }
}

/// Whether `child` is still running. One whose lock is held (its reader is reaping it) counts
/// as running.
fn running(child: &Mutex<Option<nv_process::GroupChild>>) -> bool {
    match child.try_lock() {
        Ok(mut c) => c.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))),
        Err(std::sync::TryLockError::Poisoned(p)) => p
            .into_inner()
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None))),
        Err(std::sync::TryLockError::WouldBlock) => true,
    }
}

impl Stop for Processes {
    fn close(&self) {
        for p in self.live() {
            p.close_input();
        }
    }

    fn stop_by(&self, deadline: Instant) {
        let live = self.live();
        let mut open = vec![true; live.len()];
        loop {
            // Each pass asks again of those a write in progress kept from closing, so a
            // short, healthy write only delays their EOF.
            for (p, open) in live.iter().zip(&mut open) {
                *open = *open && !p.close_input();
            }
            // A process that exits has what is left of its group killed (`try_wait`).
            if !live.iter().any(|p| running(p.child())) || Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        for p in &live {
            // Brief: a reader reaping the process holds this only for one look or one
            // bounded kill ([`exit_status`]).
            let mut child = p.child().lock().unwrap_or_else(|p| p.into_inner());
            if let Some(c) = child.as_mut() {
                c.kill();
            }
        }
    }
}

/// Run `serve` on its own thread as the agent end of a pipe pair; returns the client's ends.
pub(crate) fn spawn_server(
    name: &str,
    serve: impl FnOnce(Peer, async_channel::Receiver<Incoming>) + Send + 'static,
) -> std::io::Result<(PipeReader, PipeWriter)> {
    let (agent_in, client_out) = std::io::pipe()?;
    let (client_in, agent_out) = std::io::pipe()?;
    let (peer, rx) = Peer::from_streams(agent_in, agent_out);
    thread::Builder::new()
        .name(name.into())
        .spawn(move || serve(peer, rx))?;
    Ok((client_in, client_out))
}

pub(crate) fn notify(peer: &Peer, session: &str, update: SessionUpdate) {
    peer.notify(
        "session/update",
        to_value(&SessionNotification::new(session.to_string(), update)),
    );
}

/// How the process ended, once it has closed its stdout; one that lingers is killed. The
/// lock is held only for each look (a quit's kill takes it too, on the UI thread), and the
/// kill is [`nv_process::GroupChild::kill`]'s bounded one.
pub(crate) fn exit_status(
    child: &Mutex<Option<nv_process::GroupChild>>,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        {
            let mut guard = child.lock().unwrap_or_else(|p| p.into_inner());
            let child = guard.as_mut()?;
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Err(_) => return None,
                Ok(None) if Instant::now() >= deadline => {
                    child.kill();
                    return child.try_wait().ok().flatten();
                }
                Ok(None) => {}
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// The last `limit` bytes of `text`, starting at a character boundary.
pub(crate) fn tail(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut cut = text.len() - limit;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    &text[cut..]
}

/// What the user decided about a tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Allow,
    AllowAlways,
    Reject,
    Cancelled,
}

/// Ask the client about `tool_call` with Allow / Always Allow / Reject, blocking this thread.
pub(crate) fn ask_permission(peer: &Peer, session: &str, tool_call: ToolCallUpdate) -> Decision {
    let options = vec![
        PermissionOption::new("allow", "Allow", PermissionOptionKind::AllowOnce),
        PermissionOption::new("always", "Always Allow", PermissionOptionKind::AllowAlways),
        PermissionOption::new("reject", "Reject", PermissionOptionKind::RejectOnce),
    ];
    let req = RequestPermissionRequest::new(session.to_string(), tool_call, options);
    let got =
        futures::executor::block_on(peer.request("session/request_permission", to_value(&req)));
    match got.map(serde_json::from_value::<RequestPermissionResponse>) {
        Ok(Ok(r)) => match r.outcome {
            RequestPermissionOutcome::Selected(s) => match s.option_id.0.as_ref() {
                "allow" => Decision::Allow,
                "always" => Decision::AllowAlways,
                _ => Decision::Reject,
            },
            _ => Decision::Cancelled,
        },
        _ => Decision::Cancelled,
    }
}

/// The last `MAX` bytes an agent wrote to stderr, kept for error messages.
#[derive(Clone, Default)]
pub(crate) struct StderrTail {
    text: Arc<Mutex<String>>,
    done: Arc<AtomicBool>,
}

impl StderrTail {
    const MAX: usize = 16 * 1024;

    pub(crate) fn follow(&self, stderr: Option<Box<dyn Read + Send>>) {
        let Some(mut stderr) = stderr else {
            self.done.store(true, Ordering::SeqCst);
            return;
        };
        let (tail, done) = (self.text.clone(), self.done.clone());
        let _ = thread::Builder::new()
            .name("agent-stderr".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n @ 1..) = stderr.read(&mut buf) {
                    let mut t = tail.lock().unwrap_or_else(|p| p.into_inner());
                    t.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if t.len() > Self::MAX {
                        let mut cut = t.len() - Self::MAX;
                        while !t.is_char_boundary(cut) {
                            cut += 1;
                        }
                        t.drain(..cut);
                    }
                }
                done.store(true, Ordering::SeqCst);
            });
    }

    /// Wait (bounded) for the agent's last words once it has exited.
    pub(crate) fn settle(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while !self.done.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The last few non-empty lines.
    pub(crate) fn lines(&self, n: usize) -> String {
        let t = self.text.lock().unwrap_or_else(|p| p.into_inner());
        let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    }
}
