//! The fake agent, driven by the real ACP client: in-process over pipes, and as a binary.
use nv_acp::{
    AcpClient, AgentInfo, AgentRequest, ClientEvent, classify, decode,
    schema::v1::{
        AvailableCommandInput, InitializeResponse, NewSessionResponse, PromptResponse,
        ReadTextFileResponse, RequestPermissionOutcome, RequestPermissionResponse,
        SelectedPermissionOutcome, SessionId, SessionUpdate, StopReason, ToolCallStatus,
        WriteTextFileResponse,
    },
    text_block,
};
use nv_fake_agent::{Script, in_process};
use nv_jsonrpc::{Incoming, Peer, RpcError};
use serde_json::json;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

struct Conn {
    client: AcpClient,
    rx: async_channel::Receiver<Incoming>,
}

fn script(v: serde_json::Value) -> Script {
    serde_json::from_value(v).unwrap()
}

fn connect(s: Script) -> Conn {
    let (r, w) = in_process(s);
    let (peer, rx) = Peer::from_streams(r, w);
    Conn {
        client: AcpClient::new(peer),
        rx,
    }
}

impl Conn {
    fn event(&self) -> ClientEvent {
        loop {
            if let Some(ev) = classify(self.rx.recv_blocking().expect("agent is connected")) {
                return ev;
            }
        }
    }

    fn response(&self, id: &nv_jsonrpc::RequestId) -> Result<serde_json::Value, RpcError> {
        match self.event() {
            ClientEvent::Response { id: rid, result } if &rid == id => result,
            other => panic!("unexpected before the response: {other:?}"),
        }
    }

    fn start(&self) -> (AgentInfo, SessionId) {
        let init = self.client.initialize();
        let info = AgentInfo::from_response(
            &decode::<InitializeResponse>(self.response(&init).unwrap()).unwrap(),
        );
        let new = self.client.new_session(Path::new("/work"));
        let session = decode::<NewSessionResponse>(self.response(&new).unwrap())
            .unwrap()
            .session_id;
        (info, session)
    }
}

/// Everything one turn produced.
#[derive(Default)]
struct TurnLog {
    text: String,
    thoughts: String,
    tools: Vec<(String, Option<ToolCallStatus>)>,
    plans: usize,
    stop: Option<StopReason>,
    error: Option<RpcError>,
}

/// Run one prompt, answering agent requests with `answer`, until the prompt's response.
fn turn(
    conn: &Conn,
    session: &SessionId,
    text: &str,
    mut answer: impl FnMut(AgentRequest),
) -> TurnLog {
    let id = conn.client.prompt(session, vec![text_block(text)]);
    let mut log = TurnLog::default();
    loop {
        match conn.event() {
            ClientEvent::Update(n) => match n.update {
                SessionUpdate::AgentMessageChunk(c) => {
                    if let nv_acp::schema::v1::ContentBlock::Text(t) = c.content {
                        log.text.push_str(&t.text);
                    }
                }
                SessionUpdate::AgentThoughtChunk(c) => {
                    if let nv_acp::schema::v1::ContentBlock::Text(t) = c.content {
                        log.thoughts.push_str(&t.text);
                    }
                }
                SessionUpdate::ToolCall(tc) => log
                    .tools
                    .push((tc.tool_call_id.0.to_string(), Some(tc.status))),
                SessionUpdate::ToolCallUpdate(u) => log
                    .tools
                    .push((u.tool_call_id.0.to_string(), u.fields.status)),
                SessionUpdate::Plan(_) => log.plans += 1,
                _ => {}
            },
            ClientEvent::Request(r) => answer(r),
            ClientEvent::Response { id: rid, result } if rid == id => {
                match result {
                    Ok(v) => log.stop = Some(decode::<PromptResponse>(v).unwrap().stop_reason),
                    Err(e) => log.error = Some(e),
                }
                return log;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

fn no_requests(r: AgentRequest) {
    panic!("unexpected agent request {r:?}")
}

#[test]
fn it_introduces_itself_and_opens_sessions() {
    let conn = connect(script(json!({"name": "Scripted"})));
    let (info, session) = conn.start();
    assert_eq!(info.name.as_deref(), Some("Scripted"));
    assert!(info.load_session);
    assert_eq!(session.0.as_ref(), "fake-1");
}

#[test]
fn turns_stream_text_thoughts_plans_and_tool_calls() {
    let conn = connect(script(json!({"turns": [
        {"when": "hello", "steps": [
            {"do": "thought", "text": "The user greets me."},
            {"do": "plan", "entries": [["Greet", "in_progress"]]},
            {"do": "text", "text": "Hel"},
            {"do": "text", "text": "lo!"},
            {"do": "tool", "id": "t1", "title": "ls", "kind": "execute"},
            {"do": "tool_update", "id": "t1", "status": "completed", "text": "a.rs"}
        ]}
    ]})));
    let (_, session) = conn.start();
    let log = turn(&conn, &session, "hello there", no_requests);
    assert_eq!(log.text, "Hello!");
    assert_eq!(log.thoughts, "The user greets me.");
    assert_eq!(log.plans, 1);
    assert_eq!(
        log.tools,
        [
            ("t1".to_string(), Some(ToolCallStatus::Pending)),
            ("t1".to_string(), Some(ToolCallStatus::Completed))
        ]
    );
    assert_eq!(log.stop, Some(StopReason::EndTurn));
    // Unmatched prompts are echoed.
    assert_eq!(
        turn(&conn, &session, "what?", no_requests).text,
        "You said: what?"
    );
}

#[test]
fn files_are_read_and_written_through_the_client() {
    let conn = connect(script(json!({"turns": [{"steps": [
        {"do": "read", "path": "/work/a.txt", "echo": true},
        {"do": "write", "path": "/work/a.txt", "content": "new text\n"},
        {"do": "read", "path": "/work/missing.txt", "echo": true}
    ]}]})));
    let (_, session) = conn.start();
    let mut files: HashMap<PathBuf, String> =
        [(PathBuf::from("/work/a.txt"), "old text\n".to_string())].into();
    let log = turn(&conn, &session, "go", |r| match r {
        AgentRequest::ReadTextFile(req, reply) => match files.get(&req.path) {
            Some(text) => reply.ok(ReadTextFileResponse::new(text.clone())),
            None => reply.err(RpcError::new(-32002, "Resource not found")),
        },
        AgentRequest::WriteTextFile(req, reply) => {
            files.insert(req.path, req.content);
            reply.ok(WriteTextFileResponse::new());
        }
        other => panic!("{other:?}"),
    });
    assert_eq!(files[Path::new("/work/a.txt")], "new text\n");
    assert!(
        log.text
            .starts_with("old text\nread failed: Resource not found"),
        "{}",
        log.text
    );
}

fn permission_script() -> Script {
    script(json!({"turns": [{"steps": [
        {"do": "tool", "id": "t1", "title": "Edit main.rs", "kind": "edit"},
        {"do": "permission", "tool": "t1", "title": "Edit main.rs"},
        {"do": "text", "text": "Edited."}
    ]}]}))
}

fn choose(option: &'static str) -> impl FnMut(AgentRequest) {
    move |r| match r {
        AgentRequest::RequestPermission(req, reply) => {
            assert_eq!(req.options.len(), 3);
            reply.ok(RequestPermissionResponse::new(if option == "cancel" {
                RequestPermissionOutcome::Cancelled
            } else {
                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(option))
            }))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn permission_allow_reject_and_cancel() {
    let conn = connect(permission_script());
    let (_, session) = conn.start();
    let allowed = turn(&conn, &session, "edit", choose("allow"));
    assert_eq!(allowed.text, "Edited.");
    assert_eq!(allowed.tools[1].1, Some(ToolCallStatus::InProgress));

    let rejected = turn(&conn, &session, "edit", choose("reject"));
    assert_eq!(rejected.text, "Permission denied.");
    assert_eq!(rejected.tools[1].1, Some(ToolCallStatus::Failed));
    assert_eq!(rejected.stop, Some(StopReason::EndTurn));

    let cancelled = turn(&conn, &session, "edit", choose("cancel"));
    assert_eq!(cancelled.stop, Some(StopReason::Cancelled));
    assert_eq!(cancelled.text, "");
}

#[test]
fn cancel_ends_a_turn_promptly() {
    let conn = connect(script(json!({"turns": [{"steps": [
        {"do": "text", "text": "Working"},
        {"do": "sleep", "ms": 10000},
        {"do": "text", "text": " never sent"}
    ]}]})));
    let (_, session) = conn.start();
    let id = conn.client.prompt(&session, vec![text_block("go")]);
    let ClientEvent::Update(_) = conn.event() else {
        panic!()
    };
    let start = Instant::now();
    conn.client.cancel(&session);
    let result = conn.response(&id).unwrap();
    assert_eq!(
        decode::<PromptResponse>(result).unwrap().stop_reason,
        StopReason::Cancelled
    );
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn load_replays_the_conversation() {
    let conn = connect(script(
        json!({"turns": [{"steps": [{"do": "text", "text": "Answer."}]}]}),
    ));
    let (_, session) = conn.start();
    turn(&conn, &session, "Question?", no_requests);
    let id = conn.client.load_session(&session, Path::new("/work"));
    let mut replay = Vec::new();
    loop {
        match conn.event() {
            ClientEvent::Update(n) => match n.update {
                SessionUpdate::UserMessageChunk(c) | SessionUpdate::AgentMessageChunk(c) => {
                    if let nv_acp::schema::v1::ContentBlock::Text(t) = c.content {
                        replay.push(t.text)
                    }
                }
                _ => {}
            },
            ClientEvent::Response { id: rid, result } if rid == id => {
                result.unwrap();
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(replay, ["Question?", "Answer."]);
}

#[test]
fn errors_and_crashes() {
    let conn = connect(script(json!({"turns": [
        {"when": "fail", "steps": [{"do": "fail", "code": -32000, "message": "Authentication required"}]},
        {"when": "crash", "steps": [{"do": "text", "text": "bye"}, {"do": "crash", "code": 1}]}
    ]})));
    let (_, session) = conn.start();
    let failed = turn(&conn, &session, "fail please", no_requests);
    assert_eq!(failed.error.unwrap().code, -32000);

    let id = conn.client.prompt(&session, vec![text_block("crash now")]);
    let mut closed = false;
    let mut response_failed = false;
    while !closed {
        match conn.event() {
            ClientEvent::Update(_) => {}
            ClientEvent::Response { id: rid, result } => {
                assert_eq!(rid, id);
                assert_eq!(result.unwrap_err().code, nv_jsonrpc::CONNECTION_CLOSED);
                response_failed = true;
            }
            ClientEvent::Closed(_) => closed = true,
            other => panic!("{other:?}"),
        }
    }
    assert!(response_failed);
}

#[test]
fn new_session_can_fail_like_a_logged_out_agent() {
    let conn = connect(script(
        json!({"new_session_error": {"code": -32000, "message": "Authentication required"}}),
    ));
    let init = conn.client.initialize();
    conn.response(&init).unwrap();
    let new = conn.client.new_session(Path::new("/work"));
    assert_eq!(
        conn.response(&new).unwrap_err().message,
        "Authentication required"
    );
}

#[test]
fn the_binary_speaks_acp_over_stdio() {
    speaks_acp_over_stdio(&["--script"]);
}

#[test]
fn the_binary_takes_a_bare_script_path() {
    speaks_acp_over_stdio(&[]);
}

fn speaks_acp_over_stdio(flag: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    std::fs::write(
        &path,
        json!({"turns": [{"steps": [
            {"do": "text", "text": "from the binary"},
            {"do": "stderr", "text": "boom: agent crashed"},
            {"do": "crash", "code": 7}
        ]}]})
        .to_string(),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nv-fake-agent"));
    cmd.args(flag).arg(&path);
    let (peer, rx) = Peer::spawn(cmd).unwrap();
    let conn = Conn {
        client: AcpClient::new(peer),
        rx,
    };
    let (_, session) = conn.start();
    conn.client.prompt(&session, vec![text_block("hi")]);
    let mut text = String::new();
    let info = loop {
        match conn.event() {
            ClientEvent::Update(n) => {
                if let SessionUpdate::AgentMessageChunk(c) = n.update
                    && let nv_acp::schema::v1::ContentBlock::Text(t) = c.content
                {
                    text.push_str(&t.text);
                }
            }
            ClientEvent::Response { .. } => {}
            ClientEvent::Closed(info) => break info,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(text, "from the binary");
    assert_eq!(info.exit.unwrap().code, Some(7));
    assert!(info.stderr_tail.contains("boom: agent crashed"));
}

#[test]
fn the_demo_script_parses() {
    assert!(!nv_fake_agent::demo_script().turns.is_empty());
}

#[test]
fn slash_commands_step_sends_descriptions() {
    let conn = connect(script(json!({"turns": [{"steps": [
        {"do": "slash_commands", "commands": [
            {"name": "compact", "description": "Summarize the conversation", "hint": "<instructions>"},
            {"name": "init", "description": "Initialize"}
        ]}
    ]}]})));
    let (_, session) = conn.start();
    let id = conn.client.prompt(&session, vec![text_block("go")]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut commands = None;
    loop {
        assert!(Instant::now() < deadline, "no prompt response");
        match conn.event() {
            ClientEvent::Update(n) => {
                if let SessionUpdate::AvailableCommandsUpdate(c) = n.update {
                    commands = Some(c.available_commands);
                }
            }
            ClientEvent::Response { id: rid, .. } if rid == id => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    let got: Vec<(String, String, Option<String>)> = commands
        .expect("the update was sent")
        .into_iter()
        .map(|c| {
            let hint = c.input.map(|i| match i {
                AvailableCommandInput::Unstructured(u) => u.hint,
                #[allow(unreachable_patterns)]
                _ => panic!("unstructured"),
            });
            (c.name, c.description, hint)
        })
        .collect();
    assert_eq!(
        got,
        [
            (
                "compact".to_string(),
                "Summarize the conversation".to_string(),
                Some("<instructions>".to_string())
            ),
            ("init".to_string(), "Initialize".to_string(), None)
        ]
    );
}
