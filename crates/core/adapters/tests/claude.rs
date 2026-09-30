//! The Claude Code bridge against a scripted stand-in for `claude` that replays a recorded
//! session (tests/fixtures/claude-write.jsonl) and answers control requests like it does.
use nv_acp::{
    AcpClient, AgentRequest, ClientEvent, classify, decode,
    schema::v1::{
        ContentBlock, InitializeResponse, LoadSessionResponse, NewSessionResponse,
        PermissionOptionId, PlanEntryStatus, PromptResponse, RequestPermissionOutcome,
        RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
        SessionConfigId, SessionConfigKind, SessionConfigValueId, SessionId, SessionModeId,
        SessionUpdate, StopReason, ToolCallContent, ToolCallStatus, ToolKind,
    },
    text_block,
};
use nv_adapters::{Launch, Transport, claude};
use nv_jsonrpc::{Incoming, Peer, RequestId, RpcError};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, PipeWriter, Write, pipe},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const FIXTURE: &str = include_str!("fixtures/claude-write.jsonl");

/// What the stand-in saw: its arguments per launch and every line written to it.
#[derive(Default)]
struct Seen {
    launches: Vec<Vec<String>>,
    stdin: Vec<Value>,
}

#[derive(Clone, Default)]
struct FakeClaude {
    seen: Arc<Mutex<Seen>>,
    /// Exit before answering `initialize`, with this on stderr.
    fail_start: Option<&'static str>,
}

fn send(out: &mut PipeWriter, v: &Value) {
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn fixture() -> Vec<Value> {
    FIXTURE
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn control_success(id: &Value, response: Value) -> Value {
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}})
}

fn result(subtype: &str, is_error: bool, text: &str) -> Value {
    json!({"type": "result", "subtype": subtype, "is_error": is_error, "result": text, "session_id": ""})
}

impl FakeClaude {
    fn run(&self, stdin: io::PipeReader, mut out: PipeWriter, mut err: PipeWriter) {
        if let Some(message) = self.fail_start {
            let _ = writeln!(err, "{message}");
            return;
        }
        let lines = fixture();
        let mut pending_tool: Option<Value> = None;
        let mut hanging = false;
        for line in BufReader::new(stdin).lines() {
            let Ok(line) = line else { break };
            let m: Value = serde_json::from_str(&line).unwrap();
            self.seen.lock().unwrap().stdin.push(m.clone());
            match m["type"].as_str().unwrap() {
                "control_request" => {
                    let id = &m["request_id"];
                    match m["request"]["subtype"].as_str().unwrap() {
                        "initialize" => {
                            let mut init = lines[0].clone();
                            init["response"]["request_id"] = id.clone();
                            send(&mut out, &init);
                        }
                        "interrupt" => {
                            send(&mut out, &control_success(id, json!({})));
                            if hanging {
                                hanging = false;
                                send(&mut out, &result("error_during_execution", true, ""));
                            }
                        }
                        _ => send(&mut out, &control_success(id, json!({}))),
                    }
                }
                "control_response" => {
                    let Some(asked) = pending_tool.take() else {
                        continue;
                    };
                    assert_eq!(m["response"]["request_id"], asked["request_id"]);
                    if m["response"]["response"]["behavior"] == "allow" {
                        for l in &lines[16..] {
                            send(&mut out, l);
                        }
                    } else {
                        let tool = &asked["request"]["tool_use_id"];
                        send(
                            &mut out,
                            &json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
                                {"type": "tool_result", "tool_use_id": tool, "is_error": true, "content": "The user doesn't want to proceed with this tool use."}
                            ]}}),
                        );
                        send(&mut out, &result("success", false, "Not done."));
                    }
                }
                "user" => {
                    let text = m["message"]["content"][0]["text"].as_str().unwrap_or("");
                    match text {
                        "write" => {
                            for l in &lines[1..15] {
                                send(&mut out, l);
                            }
                            pending_tool = Some(lines[15].clone());
                            send(&mut out, &lines[15]);
                        }
                        "hang" => {
                            hanging = true;
                            send(
                                &mut out,
                                &json!({"type": "stream_event", "parent_tool_use_id": null, "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Working"}}}),
                            );
                        }
                        "todo" => {
                            send(
                                &mut out,
                                &json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
                                    {"type": "tool_use", "id": "toolu_todo", "name": "TodoWrite", "input": {"todos": [
                                        {"content": "Read the code", "status": "completed", "activeForm": "Reading"},
                                        {"content": "Fix the bug", "status": "in_progress", "activeForm": "Fixing"}
                                    ]}}
                                ]}}),
                            );
                            send(
                                &mut out,
                                &json!({"type": "assistant", "parent_tool_use_id": "toolu_task", "message": {"content": [
                                    {"type": "tool_use", "id": "toolu_nested", "name": "Read", "input": {"file_path": "/work/demo/a.rs"}}
                                ]}}),
                            );
                            send(&mut out, &result("success", false, "ok"));
                        }
                        "limit" => send(&mut out, &result("error_max_turns", true, "")),
                        "fail" => send(
                            &mut out,
                            &result("error_during_execution", true, "API Error: 529 Overloaded"),
                        ),
                        "die" => {
                            let _ = writeln!(err, "fatal: out of memory");
                            let _ = err.flush();
                            return;
                        }
                        _ => send(&mut out, &result("success", false, "")),
                    }
                }
                _ => {}
            }
        }
    }
}

impl Launch for FakeClaude {
    fn launch(&self, args: &[String], _cwd: &Path) -> io::Result<Transport> {
        self.seen.lock().unwrap().launches.push(args.to_vec());
        let (stdin_r, stdin_w) = pipe()?;
        let (stdout_r, stdout_w) = pipe()?;
        let (stderr_r, stderr_w) = pipe()?;
        let me = self.clone();
        thread::spawn(move || me.run(stdin_r, stdout_w, stderr_w));
        Ok(Transport {
            reader: Box::new(stdout_r),
            writer: Box::new(stdin_w),
            stderr: Some(Box::new(stderr_r)),
            child: None,
        })
    }
}

struct Client {
    acp: AcpClient,
    rx: async_channel::Receiver<Incoming>,
    updates: Vec<SessionUpdate>,
    asked: Vec<RequestPermissionRequest>,
    /// The option picked for permission requests.
    answer: &'static str,
}

impl Client {
    fn new(fake: &FakeClaude) -> Client {
        let (reader, writer) = claude::bridge(Arc::new(fake.clone())).unwrap();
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
    fn wait(&mut self, id: RequestId) -> Result<Value, RpcError> {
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
    fn drain(&mut self, ms: u64) {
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

    fn start(&mut self) -> SessionId {
        let init: InitializeResponse = decode(self.wait(self.acp.initialize()).unwrap()).unwrap();
        assert!(init.agent_capabilities.load_session);
        let new: NewSessionResponse = decode(
            self.wait(self.acp.new_session(Path::new("/work/demo")))
                .unwrap(),
        )
        .unwrap();
        new.session_id
    }

    fn prompt(&mut self, session: &SessionId, text: &str) -> Result<StopReason, RpcError> {
        let id = self.acp.prompt(session, vec![text_block(text)]);
        self.wait(id)
            .map(|v| decode::<PromptResponse>(v).unwrap().stop_reason)
    }

    fn text(&self) -> String {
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

#[test]
fn a_new_session_starts_claude_in_stream_json_mode_with_modes_models_and_commands() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    let init: InitializeResponse = decode(client.wait(client.acp.initialize()).unwrap()).unwrap();
    assert_eq!(init.agent_info.unwrap().name, "Claude Code");
    let id = client.acp.new_session(Path::new("/work/demo"));
    let new: NewSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    let args = fake.seen.lock().unwrap().launches[0].clone();
    let mut expected = claude::base_args();
    expected.extend(["--session-id".to_string(), new.session_id.0.to_string()]);
    assert_eq!(args, expected);

    let modes = new.modes.unwrap();
    assert_eq!(modes.current_mode_id.0.as_ref(), "default");
    let names: Vec<_> = modes
        .available_modes
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Always Ask",
            "Accept Edits",
            "Plan Mode",
            "Bypass Permissions"
        ]
    );

    let options = new.config_options.unwrap();
    assert_eq!(options[0].id.0.as_ref(), "model");
    let SessionConfigKind::Select(select) = &options[0].kind else {
        panic!("model is a select")
    };
    assert_eq!(select.current_value.0.as_ref(), "default");

    client.drain(200);
    let commands = client.updates.iter().find_map(|u| match u {
        SessionUpdate::AvailableCommandsUpdate(c) => Some(c.available_commands.clone()),
        _ => None,
    });
    let names: Vec<_> = commands.unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["review", "init"]);
}

#[test]
fn a_recorded_turn_streams_text_and_a_write_that_asks_for_permission() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    let session = client.start();
    assert_eq!(client.prompt(&session, "write"), Ok(StopReason::EndTurn));
    assert_eq!(client.text(), "Done.");

    let asked = &client.asked[0];
    assert_eq!(
        asked.tool_call.tool_call_id.0.as_ref(),
        "toolu_01C5uBCsVNV9LMSzqDKLh9v7"
    );
    assert_eq!(
        asked.tool_call.fields.title.as_deref(),
        Some("Write /work/demo/hello.txt")
    );
    let options: Vec<_> = asked.options.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(options, ["Allow", "Always Allow", "Reject"]);

    let SessionUpdate::ToolCall(call) = client
        .updates
        .iter()
        .find(|u| matches!(u, SessionUpdate::ToolCall(_)))
        .unwrap()
    else {
        unreachable!()
    };
    assert_eq!(call.kind, ToolKind::Edit);
    assert_eq!(call.status, ToolCallStatus::Pending);
    let patches: Vec<_> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::ToolCallUpdate(u) => Some(&u.fields),
            _ => None,
        })
        .collect();
    let [inputs, done] = patches[..] else {
        panic!("{patches:?}")
    };
    let Some([ToolCallContent::Diff(diff)]) = inputs.content.as_deref() else {
        panic!("{inputs:?}")
    };
    assert_eq!(
        (diff.path.to_str(), diff.new_text.as_str()),
        (Some("/work/demo/hello.txt"), "hi")
    );
    assert_eq!(
        inputs.locations.as_ref().unwrap()[0].path,
        Path::new("/work/demo/hello.txt")
    );
    assert_eq!(done.status, Some(ToolCallStatus::Completed));
    assert_eq!(done.content, None, "an edit keeps its diff");

    // The answer went back as the control response Claude Code waits for.
    let seen = fake.seen.lock().unwrap();
    let answer = seen
        .stdin
        .iter()
        .find(|m| m["type"] == "control_response")
        .unwrap();
    assert_eq!(
        answer["response"]["request_id"],
        "0e8e254f-2779-469f-a752-4dd4f34e6618"
    );
    assert_eq!(answer["response"]["response"]["behavior"], "allow");
    assert_eq!(
        answer["response"]["response"]["updatedInput"],
        json!({"file_path": "/work/demo/hello.txt", "content": "hi"})
    );
    let prompt = seen.stdin.iter().find(|m| m["type"] == "user").unwrap();
    assert_eq!(
        prompt["message"]["content"],
        json!([{"type": "text", "text": "write"}])
    );
}

#[test]
fn always_allow_passes_claudes_suggested_rule_and_reject_denies() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    let session = client.start();
    client.answer = "always";
    assert_eq!(client.prompt(&session, "write"), Ok(StopReason::EndTurn));
    client.answer = "reject";
    client.updates.clear();
    assert_eq!(client.prompt(&session, "write"), Ok(StopReason::EndTurn));
    let failed = client.updates.iter().any(|u| {
        matches!(u, SessionUpdate::ToolCallUpdate(u) if u.fields.status == Some(ToolCallStatus::Failed))
    });
    assert!(failed, "{:?}", client.updates);

    let seen = fake.seen.lock().unwrap();
    let answers: Vec<_> = seen
        .stdin
        .iter()
        .filter(|m| m["type"] == "control_response")
        .map(|m| &m["response"]["response"])
        .collect();
    assert_eq!(
        answers[0]["updatedPermissions"],
        json!([{"type": "setMode", "mode": "acceptEdits", "destination": "session"}])
    );
    assert_eq!(answers[1]["behavior"], "deny");
}

#[test]
fn cancel_interrupts_the_turn() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    let session = client.start();
    let id = client.acp.prompt(&session, vec![text_block("hang")]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while client.text().is_empty() {
        assert!(Instant::now() < deadline);
        client.drain(10);
    }
    client.acp.cancel(&session);
    let stop: PromptResponse = decode(client.wait(id).unwrap()).unwrap();
    assert_eq!(stop.stop_reason, StopReason::Cancelled);
    let seen = fake.seen.lock().unwrap();
    assert!(
        seen.stdin
            .iter()
            .any(|m| m["request"]["subtype"] == "interrupt")
    );
}

#[test]
fn todo_write_becomes_the_plan_and_subagent_messages_are_not_shown() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    let session = client.start();
    assert_eq!(client.prompt(&session, "todo"), Ok(StopReason::EndTurn));
    let plan = client
        .updates
        .iter()
        .find_map(|u| match u {
            SessionUpdate::Plan(p) => Some(p),
            _ => None,
        })
        .unwrap();
    let entries: Vec<_> = plan
        .entries
        .iter()
        .map(|e| (e.content.as_str(), e.status.clone()))
        .collect();
    assert_eq!(
        entries,
        [
            ("Read the code", PlanEntryStatus::Completed),
            ("Fix the bug", PlanEntryStatus::InProgress)
        ]
    );
    let nested = client.updates.iter().any(
        |u| matches!(u, SessionUpdate::ToolCall(c) if c.tool_call_id.0.as_ref() == "toolu_nested"),
    );
    assert!(!nested);
}

#[test]
fn turn_limits_errors_and_crashes_end_the_turn() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    let session = client.start();
    assert_eq!(
        client.prompt(&session, "limit"),
        Ok(StopReason::MaxTurnRequests)
    );
    let err = client.prompt(&session, "fail").unwrap_err();
    assert_eq!(err.message, "API Error: 529 Overloaded");
    let err = client.prompt(&session, "die").unwrap_err();
    assert!(err.message.contains("exited"), "{}", err.message);
    assert!(
        err.message.contains("fatal: out of memory"),
        "{}",
        err.message
    );
    let err = client.prompt(&session, "again").unwrap_err();
    assert!(err.message.contains("exited"), "{}", err.message);
}

#[test]
fn a_claude_that_cannot_start_reports_its_stderr() {
    let fake = FakeClaude {
        fail_start: Some("Invalid API key · Please run /login"),
        ..FakeClaude::default()
    };
    let mut client = Client::new(&fake);
    client.wait(client.acp.initialize()).unwrap();
    let err = client
        .wait(client.acp.new_session(Path::new("/work/demo")))
        .unwrap_err();
    assert!(err.message.contains("Please run /login"), "{}", err.message);
}

#[test]
fn load_resumes_the_session_and_mode_and_model_changes_are_control_requests() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    client.wait(client.acp.initialize()).unwrap();
    let session = SessionId::new("c1593083-cfdf-404e-a4ae-b71785651cc1");
    let id = client.acp.load_session(&session, Path::new("/work/demo"));
    let _: LoadSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    assert_eq!(
        fake.seen.lock().unwrap().launches[0][claude::base_args().len()..],
        ["--resume".to_string(), session.0.to_string()]
    );

    client
        .wait(
            client
                .acp
                .set_mode(&session, &SessionModeId::new("acceptEdits")),
        )
        .unwrap();
    let id = client.acp.set_config_option(
        &session,
        &SessionConfigId::new("model"),
        &SessionConfigValueId::new("opus"),
    );
    let options = client.wait(id).unwrap();
    assert_eq!(options["configOptions"][0]["currentValue"], "opus");
    let seen = fake.seen.lock().unwrap();
    let controls: Vec<_> = seen
        .stdin
        .iter()
        .map(|m| &m["request"])
        .filter(|r| r.is_object())
        .collect();
    assert_eq!(
        controls[1],
        &json!({"subtype": "set_permission_mode", "mode": "acceptEdits"})
    );
    assert_eq!(
        controls[2],
        &json!({"subtype": "set_model", "model": "opus"})
    );
}

#[test]
fn unknown_sessions_are_errors() {
    let fake = FakeClaude::default();
    let mut client = Client::new(&fake);
    client.wait(client.acp.initialize()).unwrap();
    let err = client.prompt(&SessionId::new("nope"), "hi").unwrap_err();
    assert_eq!(err.message, "unknown session");
}
