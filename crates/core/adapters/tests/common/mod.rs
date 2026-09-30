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
    pub asked: Vec<RequestPermissionRequest>,
    /// The option picked for permission requests.
    pub answer: &'static str,
}

impl Client {
    pub fn new((reader, writer): (PipeReader, PipeWriter)) -> Client {
        let (peer, rx) = Peer::from_streams(reader, writer);
        Client {
            acp: AcpClient::new(peer),
            rx,
            updates: Vec::new(),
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
                Ok(incoming) => {
                    if let Some(ClientEvent::Update(n)) = classify(incoming) {
                        self.updates.push(n.update);
                    }
                }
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
