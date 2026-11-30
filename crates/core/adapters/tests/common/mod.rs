//! The ACP client side of the bridge tests.
#![allow(dead_code)]
use nv_acp::{
    AcpClient, AgentRequest, ClientEvent, classify, decode,
    schema::v1::{
        ContentBlock, InitializeResponse, NewSessionResponse, PermissionOptionId, PromptResponse,
        RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
        SelectedPermissionOutcome, SessionId, SessionUpdate, StopReason,
    },
    text_block,
};
use nv_jsonrpc::{Incoming, Peer, RequestId, RpcError};
use serde_json::Value;
use std::{
    io::{PipeReader, PipeWriter},
    path::Path,
    thread,
    time::{Duration, Instant},
};

pub struct Client {
    pub acp: AcpClient,
    pub rx: async_channel::Receiver<Incoming>,
    pub updates: Vec<SessionUpdate>,
    pub notices: Vec<String>,
    pub asked: Vec<RequestPermissionRequest>,
    /// The option picked for permission requests.
    pub answer: &'static str,
}

impl Client {
    pub fn new((reader, writer): (PipeReader, PipeWriter)) -> Client {
        Client::over(Peer::from_streams(reader, writer))
    }

    /// A client that stops the bridge's processes with its peer, as the agent host does.
    pub fn stopping(bridged: nv_adapters::Bridged) -> Client {
        Client::over(Peer::from_streams_stopping(
            bridged.reader,
            bridged.writer,
            bridged.stop,
        ))
    }

    fn over((peer, rx): (Peer, async_channel::Receiver<Incoming>)) -> Client {
        Client {
            acp: AcpClient::new(peer),
            rx,
            updates: Vec::new(),
            notices: Vec::new(),
            asked: Vec::new(),
            answer: "allow",
        }
    }

    /// Handle everything until the response to `id`.
    pub fn wait(&mut self, id: RequestId) -> Result<Value, RpcError> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "no response to {id:?}");
            let Ok(incoming) = self.rx.try_recv() else {
                thread::sleep(Duration::from_millis(2));
                continue;
            };
            match classify(incoming) {
                Some(ClientEvent::Update(n)) => self.updates.push(n.update),
                Some(ClientEvent::Notice { message }) => self.notices.push(message),
                Some(ClientEvent::Request(AgentRequest::RequestPermission(req, reply))) => {
                    self.asked.push(*req);
                    reply.ok(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                            PermissionOptionId::new(self.answer),
                        )),
                    ));
                }
                Some(ClientEvent::Response { id: got, result }) if got == id => return result,
                Some(ClientEvent::Closed(_)) => panic!("bridge closed"),
                _ => {}
            }
        }
    }

    /// Updates arriving within `ms` (notifications sent after a response).
    pub fn drain(&mut self, ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < deadline {
            match self.rx.try_recv() {
                Ok(incoming) => match classify(incoming) {
                    Some(ClientEvent::Update(n)) => self.updates.push(n.update),
                    Some(ClientEvent::Notice { message }) => self.notices.push(message),
                    _ => {}
                },
                Err(_) => thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    pub fn start(&mut self) -> SessionId {
        let init: InitializeResponse = decode(self.wait(self.acp.initialize()).unwrap()).unwrap();
        assert!(init.agent_capabilities.load_session);
        let new: NewSessionResponse = decode(
            self.wait(self.acp.new_session(Path::new("/work/demo")))
                .unwrap(),
        )
        .unwrap();
        new.session_id
    }

    pub fn prompt(&mut self, session: &SessionId, text: &str) -> Result<StopReason, RpcError> {
        let id = self.acp.prompt(session, vec![text_block(text)]);
        self.wait(id)
            .map(|v| decode::<PromptResponse>(v).unwrap().stop_reason)
    }

    pub fn text(&self) -> String {
        self.updates
            .iter()
            .filter_map(|u| match u {
                SessionUpdate::AgentMessageChunk(c) => match &c.content {
                    ContentBlock::Text(t) => Some(t.text.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }
}

/// A stand-in for a CLI that started something of its own (an MCP server, a background job)
/// and ignores EOF: `sh` writes the background process's pid to `file`.
pub fn lingering_cli(file: &Path) -> std::io::Result<nv_process::GroupChild> {
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c").arg(format!(
        "sleep 30 & echo $! > '{}'; exec sleep 30",
        file.display()
    ));
    nv_process::spawn(&mut cmd)
}

/// A stand-in for a CLI that exits on EOF: `sh` waits for `eof` to appear (the test's fake
/// creates it when its stdin closes), then writes `done`. A kill leaves no `done`.
pub fn eof_cli(eof: &Path, done: &Path) -> std::io::Result<nv_process::GroupChild> {
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c").arg(format!(
        "while [ ! -e '{}' ]; do sleep 0.02; done; echo ok > '{}'",
        eof.display(),
        done.display()
    ));
    nv_process::spawn(&mut cmd)
}

/// The pid written to `file`, once it is there.
pub fn pid_in(file: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no pid in {}", file.display());
        thread::sleep(Duration::from_millis(10));
    }
}

/// Whether process `pid` exists (a zombie counts).
pub fn exists(pid: u32) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// Whether `pid` is gone within `within`.
pub fn gone(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while exists(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}
