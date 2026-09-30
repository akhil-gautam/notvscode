//! The ACP side of a bridge: an agent-side JSON-RPC peer over in-process pipes.
use agent_client_protocol_schema::v1::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SessionNotification, SessionUpdate, ToolCallUpdate,
};
use nv_jsonrpc::{Incoming, Peer};
use serde_json::Value;
use std::{
    io::{PipeReader, PipeWriter, Read},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) fn to_value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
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

/// How the process ended, once it has closed its stdout; one that lingers is killed.
pub(crate) fn exit_status(child: &mut nv_process::GroupChild) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
    child.kill_and_wait()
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
