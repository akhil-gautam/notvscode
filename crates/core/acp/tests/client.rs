//! The ACP client against a scripted remote over in-memory pipes, including a session recorded
//! from OpenCode 1.18.33.
use nv_acp::{
    AcpClient, AgentInfo, AgentRequest, ClientEvent, classify, decode,
    schema::v1::{
        InitializeResponse, NewSessionResponse, PermissionOptionKind, PromptResponse,
        ReadTextFileResponse, RequestPermissionOutcome, RequestPermissionResponse,
        SelectedPermissionOutcome, SessionId, SessionUpdate, StopReason, ToolCallContent,
        ToolCallStatus, ToolKind,
    },
    text_block,
};
use nv_jsonrpc::{Message, Peer, RequestId, RpcError};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, PipeReader, PipeWriter, Write, pipe},
    path::Path,
};

struct Remote {
    lines: std::io::Lines<BufReader<PipeReader>>,
    out: PipeWriter,
}

impl Remote {
    fn recv(&mut self) -> Message {
        Message::parse(&self.lines.next().unwrap().unwrap()).unwrap()
    }
    fn send(&mut self, line: &str) {
        writeln!(self.out, "{line}").unwrap();
        self.out.flush().unwrap();
    }
}

fn connect() -> (
    AcpClient,
    async_channel::Receiver<nv_jsonrpc::Incoming>,
    Remote,
) {
    let (peer_in, remote_out) = pipe().unwrap();
    let (remote_in, peer_out) = pipe().unwrap();
    let (peer, rx) = Peer::from_streams(peer_in, peer_out);
    (
        AcpClient::new(peer),
        rx,
        Remote {
            lines: BufReader::new(remote_in).lines(),
            out: remote_out,
        },
    )
}

fn next_event(rx: &async_channel::Receiver<nv_jsonrpc::Incoming>) -> Option<ClientEvent> {
    classify(rx.recv_blocking().unwrap())
}

#[test]
fn initialize_advertises_file_access_and_terminals() {
    let (client, _rx, mut remote) = connect();
    let id = client.initialize();
    let Message::Request {
        id: wire,
        method,
        params,
    } = remote.recv()
    else {
        panic!()
    };
    assert_eq!((wire, method.as_str()), (id, "initialize"));
    assert_eq!(params["protocolVersion"], json!(1));
    assert_eq!(
        params["clientCapabilities"]["fs"],
        json!({"readTextFile": true, "writeTextFile": true})
    );
    assert_eq!(params["clientCapabilities"]["terminal"], json!(true));
    assert_eq!(params["clientInfo"]["name"], json!("notvscode"));
}

#[test]
fn session_requests_have_acp_shapes() {
    let (client, _rx, mut remote) = connect();
    let session = SessionId::new("s-1");
    client.new_session(Path::new("/work/demo"));
    client.load_session(&session, Path::new("/work/demo"));
    client.prompt(&session, vec![text_block("fix the bug")]);
    client.cancel(&session);
    let params: Vec<(String, Value)> = (0..4)
        .map(|_| match remote.recv() {
            Message::Request { method, params, .. } => (method, params),
            Message::Notification { method, params } => (method, params),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        params[0],
        (
            "session/new".into(),
            json!({"cwd": "/work/demo", "mcpServers": []})
        )
    );
    assert_eq!(
        params[1],
        (
            "session/load".into(),
            json!({"mcpServers": [], "cwd": "/work/demo", "sessionId": "s-1"})
        )
    );
    assert_eq!(
        params[2],
        (
            "session/prompt".into(),
            json!({"sessionId": "s-1", "prompt": [{"type": "text", "text": "fix the bug"}]})
        )
    );
    assert_eq!(
        params[3],
        ("session/cancel".into(), json!({"sessionId": "s-1"}))
    );
}

#[test]
fn a_recorded_opencode_session_classifies() {
    let (client, rx, mut remote) = connect();
    let init = client.initialize();
    let new = client.new_session(Path::new("/work/demo"));
    let session = SessionId::new("ses_f107298f0ffev5xjwf4LpG5xoz");
    let prompt = client.prompt(&session, vec![text_block("change hello to goodbye")]);
    for _ in 0..3 {
        remote.recv();
    }
    let fixture = include_str!("fixtures/opencode-edit.jsonl");
    for line in fixture.lines() {
        remote.send(line);
    }
    let mut kinds = Vec::new();
    let mut agent = None;
    let mut stop = None;
    let mut diffs = Vec::new();
    for _ in 0..fixture.lines().count() {
        match next_event(&rx).expect("every recorded line is understood") {
            ClientEvent::Response { id, result } if id == init => {
                agent = Some(AgentInfo::from_response(
                    &decode::<InitializeResponse>(result.unwrap()).unwrap(),
                ));
            }
            ClientEvent::Response { id, result } if id == new => {
                let r: NewSessionResponse = decode(result.unwrap()).unwrap();
                assert_eq!(r.session_id, session);
                assert_eq!(r.config_options.unwrap().len(), 2);
            }
            ClientEvent::Response { id, result } if id == prompt => {
                stop = Some(
                    decode::<PromptResponse>(result.unwrap())
                        .unwrap()
                        .stop_reason,
                );
            }
            ClientEvent::Update(n) => {
                assert_eq!(n.session_id, session);
                let kind = match &n.update {
                    SessionUpdate::AgentMessageChunk(_) => "agent_message_chunk",
                    SessionUpdate::ToolCall(tc) => {
                        assert_eq!(tc.status, ToolCallStatus::Pending);
                        "tool_call"
                    }
                    SessionUpdate::ToolCallUpdate(u) => {
                        for c in u.fields.content.iter().flatten() {
                            if let ToolCallContent::Diff(d) = c {
                                diffs.push((d.path.clone(), d.new_text.clone()));
                            }
                        }
                        "tool_call_update"
                    }
                    SessionUpdate::AvailableCommandsUpdate(_) => "available_commands_update",
                    SessionUpdate::UsageUpdate(_) => "usage_update",
                    other => panic!("unexpected {other:?}"),
                };
                kinds.push(kind);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    let agent = agent.unwrap();
    assert_eq!(agent.name.as_deref(), Some("OpenCode"));
    assert_eq!(agent.version.as_deref(), Some("1.18.33"));
    assert!(agent.load_session && agent.prompt_image && agent.prompt_embedded_context);
    assert_eq!(agent.auth_methods[0].id, "opencode-login");
    assert_eq!(stop, Some(StopReason::EndTurn));
    assert_eq!(kinds.iter().filter(|k| **k == "tool_call").count(), 3);
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == "agent_message_chunk")
            .count(),
        4
    );
    assert_eq!(
        diffs,
        [(
            "/work/demo/main.rs".into(),
            "    println!(\"goodbye\");".to_string()
        )]
    );
}

#[test]
fn tool_kinds_from_the_recording() {
    let fixture = include_str!("fixtures/opencode-edit.jsonl");
    let kinds: Vec<ToolKind> = fixture
        .lines()
        .filter_map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            (v["params"]["update"]["sessionUpdate"] == "tool_call")
                .then(|| serde_json::from_value(v["params"]["update"]["kind"].clone()).unwrap())
        })
        .collect();
    assert_eq!(kinds, [ToolKind::Execute, ToolKind::Read, ToolKind::Edit]);
}

#[test]
fn agent_requests_are_typed_and_answered() {
    let (_client, rx, mut remote) = connect();
    remote.send(r#"{"jsonrpc":"2.0","id":0,"method":"fs/read_text_file","params":{"sessionId":"s","path":"/work/a.rs","line":3,"limit":2}}"#);
    let Some(ClientEvent::Request(AgentRequest::ReadTextFile(req, reply))) = next_event(&rx) else {
        panic!()
    };
    assert_eq!((req.line, req.limit), (Some(3), Some(2)));
    assert_eq!(req.path, Path::new("/work/a.rs"));
    reply.ok(ReadTextFileResponse::new("line 3\nline 4\n"));
    assert_eq!(
        remote.recv(),
        Message::Response {
            id: RequestId::Number(0),
            result: Ok(json!({"content": "line 3\nline 4\n"})),
        }
    );

    remote.send(r#"{"jsonrpc":"2.0","id":1,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"t1","title":"Edit main.rs","kind":"edit"},"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},{"optionId":"always","name":"Always Allow","kind":"allow_always"},{"optionId":"reject","name":"Reject","kind":"reject_once"}]}}"#);
    let Some(ClientEvent::Request(AgentRequest::RequestPermission(req, reply))) = next_event(&rx)
    else {
        panic!()
    };
    assert_eq!(req.tool_call.fields.title.as_deref(), Some("Edit main.rs"));
    assert_eq!(
        req.options.iter().map(|o| o.kind).collect::<Vec<_>>(),
        [
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowAlways,
            PermissionOptionKind::RejectOnce
        ]
    );
    reply.ok(RequestPermissionResponse::new(
        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new("always")),
    ));
    assert_eq!(
        remote.recv(),
        Message::Response {
            id: RequestId::Number(1),
            result: Ok(json!({"outcome": {"outcome": "selected", "optionId": "always"}})),
        }
    );
}

#[test]
fn unknown_and_malformed_messages_are_answered_or_skipped() {
    let (_client, rx, mut remote) = connect();
    remote.send(r#"{"jsonrpc":"2.0","id":5,"method":"elicitation/create","params":{}}"#);
    assert!(next_event(&rx).is_none());
    let Message::Response { id, result } = remote.recv() else {
        panic!()
    };
    assert_eq!(id, RequestId::Number(5));
    assert_eq!(result.unwrap_err().code, RpcError::METHOD_NOT_FOUND);

    remote.send(
        r#"{"jsonrpc":"2.0","id":6,"method":"fs/write_text_file","params":{"sessionId":"s"}}"#,
    );
    assert!(next_event(&rx).is_none());
    let Message::Response { result, .. } = remote.recv() else {
        panic!()
    };
    assert_eq!(result.unwrap_err().code, RpcError::INVALID_PARAMS);

    // A newer agent's update kind is skipped, and the next one still arrives.
    remote.send(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"notice","severity":"info","title":"hi"}}}"#);
    remote.send(r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hmm"}}}}"#);
    assert!(next_event(&rx).is_none());
    let Some(ClientEvent::Update(n)) = next_event(&rx) else {
        panic!()
    };
    assert!(matches!(n.update, SessionUpdate::AgentThoughtChunk(_)));

    drop(remote);
    assert!(matches!(next_event(&rx), Some(ClientEvent::Closed(_))));
}

#[test]
fn new_and_load_session_with_send_mcp_servers() {
    use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};

    let (client, _rx, mut remote) = connect();
    let session = SessionId::new("s-mcp");
    let server = McpServer::Stdio(
        McpServerStdio::new("fs", "/usr/bin/npx")
            .args(vec!["-y".into(), "server".into()])
            .env(vec![EnvVariable::new("A", "1")]),
    );
    client.new_session_with(Path::new("/work/demo"), vec![server.clone()]);
    client.load_session_with(&session, Path::new("/work/demo"), vec![server]);
    client.new_session(Path::new("/work/demo"));

    let expected = json!([{
        "name": "fs",
        "command": "/usr/bin/npx",
        "args": ["-y", "server"],
        "env": [{"name": "A", "value": "1"}]
    }]);
    let Message::Request { method, params, .. } = remote.recv() else {
        panic!()
    };
    assert_eq!(method, "session/new");
    assert_eq!(params["mcpServers"], expected);

    let Message::Request { method, params, .. } = remote.recv() else {
        panic!()
    };
    assert_eq!(method, "session/load");
    assert_eq!(params["mcpServers"], expected);

    let Message::Request { method, params, .. } = remote.recv() else {
        panic!()
    };
    assert_eq!(method, "session/new");
    assert_eq!(params["mcpServers"], json!([]));
}

#[test]
fn agent_info_reads_mcp_capabilities() {
    use nv_acp::schema::v1::{AgentCapabilities, McpCapabilities};

    let caps = AgentCapabilities::new()
        .load_session(true)
        .mcp_capabilities(McpCapabilities::new().http(true).sse(false));
    let resp =
        InitializeResponse::new(nv_acp::schema::ProtocolVersion::V1).agent_capabilities(caps);
    let info = AgentInfo::from_response(&resp);
    assert!(info.mcp_http);
    assert!(!info.mcp_sse);
}
