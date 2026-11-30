//! The Codex bridge against a scripted stand-in for `codex app-server` that replays a recorded
//! turn (tests/fixtures/codex-write.jsonl) and asks for approvals like it does.
mod common;

use common::Client;
use nv_acp::{
    decode,
    schema::v1::{
        InitializeResponse, LoadSessionResponse, NewSessionResponse, PlanEntryStatus,
        PromptResponse, SessionConfigId, SessionConfigKind, SessionConfigValueId, SessionId,
        SessionModeId, SessionUpdate, StopReason, ToolCallContent, ToolCallStatus, ToolKind,
    },
    text_block,
};
use nv_adapters::{Launch, Transport, codex};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, PipeWriter, Write, pipe},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const FIXTURE: &str = include_str!("fixtures/codex-write.jsonl");
const THREAD: &str = "01a0efcd-c879-7f10-a40f-6c02cc8fd51d";
const TURN: &str = "01a0efcd-c989-7473-9ec6-3c2735f87150";
const FILE_CHANGE: &str = "exec-a220826f-b8cd-49c0-be7d-d1dca92fbec6";

fn fixture() -> Vec<Value> {
    FIXTURE
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Every request and notification the stand-in received, in order.
#[derive(Clone, Default)]
struct FakeCodex {
    seen: Arc<Mutex<Vec<Value>>>,
    /// Recorded args for each launch.
    launches: Arc<Mutex<Vec<Vec<String>>>>,
    /// Allow non-empty launch args (MCP `-c` overrides).
    allow_args: bool,
    /// Exit before answering `initialize`, with this on stderr.
    fail_start: Option<&'static str>,
    /// Launch a real process too (as a real CLI is one), recording its pid here.
    real_child: Option<Arc<Mutex<Option<u32>>>>,
    /// Notifications sent before answering `initialize` (a chatty server).
    chatter: usize,
    /// Run [`common::lingering_cli`] as the process, writing its child's pid here.
    lingering: Option<std::path::PathBuf>,
    /// Never answer `initialize` (a start that hangs).
    mute: bool,
    /// Notifications emitted when `thread/start` runs.
    on_start: Vec<Value>,
}

fn send(out: &mut PipeWriter, v: &Value) {
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn note(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

fn completed(status: &str, error: Value) -> Value {
    note(
        "turn/completed",
        json!({"threadId": THREAD, "turn": {"id": TURN, "items": [], "status": status, "error": error}}),
    )
}

fn command_item(status: &str, output: Option<&str>, exit: Option<i32>) -> Value {
    json!({"type": "commandExecution", "id": "exec-run", "command": "/bin/zsh -lc 'cargo test'",
        "cwd": "/work/demo", "status": status,
        "commandActions": [{"type": "unknown", "command": "cargo test"}],
        "aggregatedOutput": output, "exitCode": exit})
}

/// A turn waiting for the client's answer to an approval: what follows on each decision.
struct Waiting {
    request: Value,
    accepted: Vec<Value>,
    declined: Vec<Value>,
}

impl FakeCodex {
    fn run(&self, stdin: io::PipeReader, mut out: PipeWriter, mut err: PipeWriter) {
        if let Some(message) = self.fail_start {
            let _ = writeln!(err, "{message}");
            return;
        }
        let lines = fixture();
        let mut waiting: Option<Waiting> = None;
        for line in BufReader::new(stdin).lines() {
            let Ok(line) = line else { break };
            let m: Value = serde_json::from_str(&line).unwrap();
            self.seen.lock().unwrap().push(m.clone());
            let id = m["id"].clone();
            let reply = |out: &mut PipeWriter, result: Value| {
                send(out, &json!({"id": id, "result": result}));
            };
            let Some(method) = m["method"].as_str() else {
                // The answer to an approval.
                let Some(w) = waiting.take() else { continue };
                assert_eq!(m["id"], w.request["id"]);
                let decision = m["result"]["decision"].as_str().unwrap();
                let rest = if decision.starts_with("accept") {
                    w.accepted
                } else {
                    w.declined
                };
                for l in &rest {
                    send(&mut out, l);
                }
                continue;
            };
            match method {
                "initialize" if self.mute => {}
                "initialize" => {
                    for _ in 0..self.chatter {
                        send(&mut out, &note("account/rateLimits/updated", json!({})));
                    }
                    reply(&mut out, lines[0]["result"].clone())
                }
                "thread/start" => {
                    for n in &self.on_start {
                        send(&mut out, n);
                    }
                    reply(&mut out, lines[1]["result"].clone())
                }
                "thread/resume" if m["params"]["threadId"] == THREAD => {
                    reply(&mut out, lines[1]["result"].clone())
                }
                "thread/resume" => send(
                    &mut out,
                    &json!({"id": id, "error": {"code": -32600, "message": "thread not found"}}),
                ),
                "model/list" => reply(
                    &mut out,
                    json!({"data": [
                        {"id": "gpt-5.6-luna", "model": "gpt-5.6-luna", "displayName": "GPT-5.6 Luna", "description": "Fast", "hidden": false, "isDefault": true},
                        {"id": "gpt-5.6-sol", "model": "gpt-5.6-sol", "displayName": "GPT-5.6 Sol", "description": "Deep", "hidden": false, "isDefault": false},
                        {"id": "internal", "model": "internal", "displayName": "Internal", "description": "", "hidden": true, "isDefault": false}
                    ], "nextCursor": null}),
                ),
                "turn/interrupt" => {
                    reply(&mut out, json!({}));
                    send(&mut out, &completed("interrupted", Value::Null));
                }
                "turn/start" => {
                    reply(&mut out, lines[2]["result"].clone());
                    match m["params"]["input"][0]["text"].as_str().unwrap_or("") {
                        "write" => {
                            let at = lines
                                .iter()
                                .position(|l| {
                                    l["method"] == "item/completed"
                                        && l["params"]["item"]["id"] == FILE_CHANGE
                                })
                                .unwrap();
                            for l in &lines[3..at] {
                                send(&mut out, l);
                            }
                            let request = json!({"id": 900, "method": "item/fileChange/requestApproval", "params": {
                                "itemId": FILE_CHANGE, "threadId": THREAD, "turnId": TURN, "startedAtMs": 0, "reason": null}});
                            send(&mut out, &request);
                            let mut declined = lines[at].clone();
                            declined["params"]["item"]["status"] = json!("declined");
                            let mut after_decline = vec![declined];
                            after_decline.extend(lines[at + 1..].iter().cloned());
                            waiting = Some(Waiting {
                                request,
                                accepted: lines[at..].to_vec(),
                                declined: after_decline,
                            });
                        }
                        "run" => {
                            send(
                                &mut out,
                                &note(
                                    "item/started",
                                    json!({"threadId": THREAD, "turnId": TURN, "item": command_item("inProgress", None, None)}),
                                ),
                            );
                            let request = json!({"id": 901, "method": "item/commandExecution/requestApproval", "params": {
                                "itemId": "exec-run", "threadId": THREAD, "turnId": TURN, "startedAtMs": 0, "command": "cargo test", "cwd": "/work/demo", "reason": "needs the network"}});
                            send(&mut out, &request);
                            let delta = |d: &str| {
                                note(
                                    "item/commandExecution/outputDelta",
                                    json!({"threadId": THREAD, "turnId": TURN, "itemId": "exec-run", "delta": d}),
                                )
                            };
                            waiting = Some(Waiting {
                                request,
                                accepted: vec![
                                    delta("running 2 tests\n"),
                                    delta("test result: ok\n"),
                                    note(
                                        "item/completed",
                                        json!({"threadId": THREAD, "turnId": TURN, "item": command_item("completed", Some("running 2 tests\ntest result: ok\n"), Some(0))}),
                                    ),
                                    completed("completed", Value::Null),
                                ],
                                declined: vec![
                                    note(
                                        "item/completed",
                                        json!({"threadId": THREAD, "turnId": TURN, "item": command_item("declined", None, None)}),
                                    ),
                                    completed("completed", Value::Null),
                                ],
                            });
                        }
                        "hang" => {
                            send(
                                &mut out,
                                &note(
                                    "item/started",
                                    json!({"threadId": THREAD, "turnId": TURN, "item": {"type": "agentMessage", "id": "msg-1", "text": ""}}),
                                ),
                            );
                            send(
                                &mut out,
                                &note(
                                    "item/agentMessage/delta",
                                    json!({"threadId": THREAD, "turnId": TURN, "itemId": "msg-1", "delta": "Working"}),
                                ),
                            );
                        }
                        "plan" => {
                            send(
                                &mut out,
                                &note(
                                    "turn/plan/updated",
                                    json!({"threadId": THREAD, "turnId": TURN, "explanation": null, "plan": [
                                        {"step": "Read the code", "status": "completed"},
                                        {"step": "Fix the bug", "status": "inProgress"},
                                        {"step": "Run the tests", "status": "pending"}
                                    ]}),
                                ),
                            );
                            send(
                                &mut out,
                                &note(
                                    "item/completed",
                                    json!({"threadId": THREAD, "turnId": TURN, "item": {"type": "agentMessage", "id": "msg-2", "text": "Planned."}}),
                                ),
                            );
                            send(&mut out, &completed("completed", Value::Null));
                        }
                        "fail" => {
                            send(
                                &mut out,
                                &note(
                                    "error",
                                    json!({"threadId": THREAD, "turnId": TURN, "willRetry": true, "error": {"message": "Reconnecting... 1/5"}}),
                                ),
                            );
                            send(
                                &mut out,
                                &note(
                                    "error",
                                    json!({"threadId": THREAD, "turnId": TURN, "willRetry": false, "error": {"message": "{\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT account.\"}}"}}),
                                ),
                            );
                            send(&mut out, &completed("failed", Value::Null));
                        }
                        "flood" => {
                            let output = format!("{}END\n", "x".repeat(300 * 1024));
                            send(
                                &mut out,
                                &note(
                                    "item/started",
                                    json!({"threadId": THREAD, "turnId": TURN, "item": command_item("inProgress", None, None)}),
                                ),
                            );
                            send(
                                &mut out,
                                &note(
                                    "item/completed",
                                    json!({"threadId": THREAD, "turnId": TURN, "item": command_item("completed", Some(&output), Some(0))}),
                                ),
                            );
                            send(&mut out, &completed("completed", Value::Null));
                        }
                        "die" => {
                            let _ = writeln!(err, "thread 'main' panicked: out of memory");
                            let _ = err.flush();
                            return;
                        }
                        _ => send(&mut out, &completed("completed", Value::Null)),
                    }
                }
                _ => {}
            }
        }
    }

    fn requests(&self, method: &str) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m["method"] == method)
            .map(|m| m["params"].clone())
            .collect()
    }

    fn answers(&self) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m["method"].is_null())
            .map(|m| m["result"].clone())
            .collect()
    }
}

impl Launch for FakeCodex {
    fn launch(&self, args: &[String], _cwd: &Path) -> io::Result<Transport> {
        if !self.allow_args {
            assert!(
                args.is_empty(),
                "the configured args (app-server) are enough"
            );
        }
        self.launches.lock().unwrap().push(args.to_vec());
        let (stdin_r, stdin_w) = pipe()?;
        let (stdout_r, stdout_w) = pipe()?;
        let (stderr_r, stderr_w) = pipe()?;
        let me = self.clone();
        thread::spawn(move || me.run(stdin_r, stdout_w, stderr_w));
        let child = match (&self.real_child, &self.lingering) {
            (Some(pid), _) => {
                let child = nv_process::spawn(std::process::Command::new("sleep").arg("30"))?;
                *pid.lock().unwrap() = Some(child.id());
                Some(child)
            }
            (None, Some(file)) => Some(common::lingering_cli(file)?),
            (None, None) => None,
        };
        Ok(Transport {
            reader: Box::new(stdout_r),
            writer: Box::new(stdin_w),
            stderr: Some(Box::new(stderr_r)),
            child,
        })
    }
}

fn client(fake: &FakeCodex) -> Client {
    Client::new(codex::bridge(Arc::new(fake.clone())).unwrap())
}

#[test]
fn a_new_session_starts_a_codex_thread_with_the_users_settings_and_a_model_picker() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let init: InitializeResponse = decode(client.wait(client.acp.initialize()).unwrap()).unwrap();
    assert_eq!(init.agent_info.unwrap().name, "Codex");
    let id = client.acp.new_session(Path::new("/work/demo"));
    let new: NewSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    assert_eq!(new.session_id.0.as_ref(), THREAD);

    assert_eq!(
        fake.requests("initialize")[0]["clientInfo"]["name"],
        "notvscode"
    );
    assert_eq!(fake.requests("initialized").len(), 1);
    // No approval or sandbox override: the user's Codex configuration applies.
    assert_eq!(
        fake.requests("thread/start")[0],
        json!({"cwd": "/work/demo"})
    );

    let modes = new.modes.unwrap();
    assert_eq!(modes.current_mode_id.0.as_ref(), "read-only");
    let names: Vec<_> = modes
        .available_modes
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(names, ["Read Only", "Auto", "Full Access"]);

    let options = new.config_options.unwrap();
    let SessionConfigKind::Select(select) = &options[0].kind else {
        panic!("model is a select")
    };
    assert_eq!(select.current_value.0.as_ref(), "gpt-5.6-luna");
    let json = serde_json::to_value(&options[0]).unwrap();
    let names: Vec<_> = json["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["GPT-5.6 Luna", "GPT-5.6 Sol"]);
}

#[test]
fn a_recorded_turn_streams_messages_commands_and_an_approved_file_change() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let session = client.start();
    assert_eq!(client.prompt(&session, "write"), Ok(StopReason::EndTurn));
    assert_eq!(
        client.text(),
        "I’m checking the required guidance, then I’ll create the file exactly as requested.\n\n\
         Using the required skill to keep this file operation scoped and exact.\n\ndone"
    );
    assert_eq!(
        fake.requests("turn/start")[0],
        json!({"threadId": THREAD, "input": [{"type": "text", "text": "write"}]})
    );

    let calls: Vec<_> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::ToolCall(c) => Some(c),
            _ => None,
        })
        .collect();
    let [command, edit] = calls[..] else {
        panic!("{calls:?}")
    };
    assert_eq!(
        (command.title.as_str(), command.kind),
        ("`pwd && ls -la`", ToolKind::Execute)
    );
    assert_eq!(
        (edit.title.as_str(), edit.kind),
        ("Edit /work/demo/hello.txt", ToolKind::Edit)
    );
    let [ToolCallContent::Diff(diff)] = &edit.content[..] else {
        panic!("{:?}", edit.content)
    };
    assert_eq!(
        (diff.old_text.as_deref(), diff.new_text.as_str()),
        (None, "hi\n")
    );

    let asked = &client.asked[0];
    assert_eq!(asked.tool_call.tool_call_id.0.as_ref(), FILE_CHANGE);
    assert_eq!(
        asked.tool_call.fields.title.as_deref(),
        Some("Edit /work/demo/hello.txt")
    );
    assert_eq!(fake.answers(), [json!({"decision": "accept"})]);

    let done: Vec<_> = client
        .updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::ToolCallUpdate(u) => {
                Some((u.tool_call_id.0.to_string(), u.fields.status))
            }
            _ => None,
        })
        .collect();
    assert!(
        done.contains(&(FILE_CHANGE.to_string(), Some(ToolCallStatus::Completed))),
        "{done:?}"
    );
    let usage = client.updates.iter().rev().find_map(|u| match u {
        SessionUpdate::UsageUpdate(u) => Some((u.used, u.size)),
        _ => None,
    });
    assert_eq!(usage, Some((25885, 258400)));
}

#[test]
fn command_output_streams_into_the_tool_call_and_approvals_map_to_codex_decisions() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let session = client.start();
    client.answer = "always";
    assert_eq!(client.prompt(&session, "run"), Ok(StopReason::EndTurn));
    let asked = &client.asked[0];
    assert_eq!(
        asked.tool_call.fields.title.as_deref(),
        Some("`cargo test`")
    );
    let last = client
        .updates
        .iter()
        .rev()
        .find_map(|u| match u {
            SessionUpdate::ToolCallUpdate(u) => Some(u.fields.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(last.status, Some(ToolCallStatus::Completed));
    let Some([ToolCallContent::Content(c)]) = last.content.as_deref() else {
        panic!("{last:?}")
    };
    let text = serde_json::to_value(&c.content).unwrap();
    assert_eq!(text["text"], "```\nrunning 2 tests\ntest result: ok\n```");

    client.answer = "reject";
    client.updates.clear();
    assert_eq!(client.prompt(&session, "run"), Ok(StopReason::EndTurn));
    let failed = client.updates.iter().any(|u| {
        matches!(u, SessionUpdate::ToolCallUpdate(u) if u.fields.status == Some(ToolCallStatus::Failed))
    });
    assert!(failed);
    assert_eq!(
        fake.answers(),
        [
            json!({"decision": "acceptForSession"}),
            json!({"decision": "decline"})
        ]
    );
}

#[test]
fn cancel_interrupts_the_running_turn() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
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
    assert_eq!(
        fake.requests("turn/interrupt"),
        [json!({"threadId": THREAD, "turnId": TURN})]
    );
}

#[test]
fn the_plan_and_whole_messages_are_shown() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let session = client.start();
    assert_eq!(client.prompt(&session, "plan"), Ok(StopReason::EndTurn));
    assert_eq!(client.text(), "Planned.");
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
            ("Fix the bug", PlanEntryStatus::InProgress),
            ("Run the tests", PlanEntryStatus::Pending)
        ]
    );
}

#[test]
fn failed_turns_report_codexs_error_and_a_crash_its_stderr() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let session = client.start();
    let err = client.prompt(&session, "fail").unwrap_err();
    assert_eq!(
        err.message,
        "The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT account."
    );
    let err = client.prompt(&session, "die").unwrap_err();
    assert!(err.message.contains("exited"), "{}", err.message);
    assert!(err.message.contains("out of memory"), "{}", err.message);
    let err = client.prompt(&session, "again").unwrap_err();
    assert!(err.message.contains("exited"), "{}", err.message);
}

#[test]
fn mode_and_model_changes_apply_to_the_next_turn() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let session = client.start();
    client
        .wait(
            client
                .acp
                .set_mode(&session, &SessionModeId::new("full-access")),
        )
        .unwrap();
    let id = client.acp.set_config_option(
        &session,
        &SessionConfigId::new("model"),
        &SessionConfigValueId::new("gpt-5.6-sol"),
    );
    let options = client.wait(id).unwrap();
    assert_eq!(options["configOptions"][0]["currentValue"], "gpt-5.6-sol");
    assert_eq!(client.prompt(&session, "hi"), Ok(StopReason::EndTurn));
    let start = &fake.requests("turn/start")[0];
    assert_eq!(start["model"], "gpt-5.6-sol");
    assert_eq!(start["approvalPolicy"], "never");
    assert_eq!(start["sandboxPolicy"], json!({"type": "dangerFullAccess"}));

    let err = client
        .wait(client.acp.set_mode(&session, &SessionModeId::new("yolo")))
        .unwrap_err();
    assert_eq!(err.message, "unknown mode");
}

#[test]
fn load_resumes_the_codex_thread_and_an_unknown_one_is_an_error() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    client.wait(client.acp.initialize()).unwrap();
    let id = client
        .acp
        .load_session(&SessionId::new(THREAD), Path::new("/work/demo"));
    let _: LoadSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    assert_eq!(
        fake.requests("thread/resume")[0],
        json!({"threadId": THREAD, "cwd": "/work/demo", "excludeTurns": true})
    );
    assert_eq!(
        client.prompt(&SessionId::new(THREAD), "hi"),
        Ok(StopReason::EndTurn)
    );

    let id = client
        .acp
        .load_session(&SessionId::new("gone"), Path::new("/work/demo"));
    let err = client.wait(id).unwrap_err();
    assert!(err.message.contains("thread not found"), "{}", err.message);
}

#[test]
fn a_codex_that_cannot_start_reports_its_stderr() {
    let fake = FakeCodex {
        fail_start: Some("Error: not logged in. Run `codex login`."),
        ..FakeCodex::default()
    };
    let mut client = client(&fake);
    client.wait(client.acp.initialize()).unwrap();
    let err = client
        .wait(client.acp.new_session(Path::new("/work/demo")))
        .unwrap_err();
    assert!(err.message.contains("codex login"), "{}", err.message);
}

#[test]
fn display_commands_drop_the_login_shell_wrapper() {
    assert_eq!(
        codex::display_command("/bin/zsh -lc 'ls -la'", None),
        "ls -la"
    );
    assert_eq!(codex::display_command("bash -lc make", None), "make");
    assert_eq!(codex::display_command("git status", None), "git status");
    assert_eq!(
        codex::display_command(
            "/bin/zsh -lc 'rg foo'",
            Some(&json!([{"type": "search", "command": "rg foo"}]))
        ),
        "rg foo"
    );
    assert_eq!(
        codex::mode_of(&json!("never"), &json!({"type": "dangerFullAccess"})),
        "full-access"
    );
    assert_eq!(
        codex::mode_of(&json!("on-request"), &json!({"type": "workspaceWrite"})),
        "auto"
    );
}

/// Whether process `pid` exists (a zombie counts).
fn alive(pid: u32) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[test]
fn a_codex_that_cannot_start_is_killed_and_reaped() {
    let pid = Arc::new(Mutex::new(None));
    let fake = FakeCodex {
        fail_start: Some("Error: not logged in. Run `codex login`."),
        real_child: Some(pid.clone()),
        ..FakeCodex::default()
    };
    let mut client = client(&fake);
    client.wait(client.acp.initialize()).unwrap();
    assert!(
        client
            .wait(client.acp.new_session(Path::new("/work/demo")))
            .is_err()
    );
    let pid = pid.lock().unwrap().expect("launched");
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(
            Instant::now() < deadline,
            "process {pid} is left behind (a zombie?)"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_commands_whole_output_is_trimmed_like_its_stream() {
    let fake = FakeCodex::default();
    let mut client = client(&fake);
    let session = client.start();
    assert_eq!(client.prompt(&session, "flood"), Ok(StopReason::EndTurn));
    let last = client
        .updates
        .iter()
        .rev()
        .find_map(|u| match u {
            SessionUpdate::ToolCallUpdate(u) => Some(u.fields.clone()),
            _ => None,
        })
        .unwrap();
    let Some([ToolCallContent::Content(c)]) = last.content.as_deref() else {
        panic!("{last:?}")
    };
    let text = serde_json::to_value(&c.content).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.len() <= 256 * 1024 + 16, "{} bytes", text.len());
    assert!(text.ends_with("END\n```"), "{}", &text[text.len() - 20..]);
}

#[test]
fn a_codex_that_talks_before_it_answers_still_starts() {
    // More than the bounded event channel holds, before the first response.
    let fake = FakeCodex {
        chatter: nv_jsonrpc::EVENTS_CAPACITY + 500,
        ..FakeCodex::default()
    };
    let started = Instant::now();
    let mut client = Client::new(codex::bridge(Arc::new(fake)).unwrap());
    let _session = client.start();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "started only after the start timeout: {:?}",
        started.elapsed()
    );
}

#[test]
fn quitting_stops_codex_and_what_it_started() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let fake = FakeCodex {
        lingering: Some(file.clone()),
        ..FakeCodex::default()
    };
    let mut client = Client::stopping(
        codex::start_in(Arc::new(fake.clone()), Some(exec_in(dir.path()))).unwrap(),
    );
    let _session = client.start();
    let started = common::pid_in(&file);
    let quit = Instant::now();
    client
        .acp
        .peer()
        .shutdown_blocking(Duration::from_millis(300));
    assert!(
        quit.elapsed() < Duration::from_secs(2),
        "{:?}",
        quit.elapsed()
    );
    assert!(
        common::gone(started, Duration::from_millis(500)),
        "what Codex started outlived the quit"
    );
}

#[test]
fn quitting_while_codex_starts_stops_it_too() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let fake = FakeCodex {
        lingering: Some(file.clone()),
        mute: true,
        ..FakeCodex::default()
    };
    let mut client = Client::stopping(
        codex::start_in(Arc::new(fake.clone()), Some(exec_in(dir.path()))).unwrap(),
    );
    client.wait(client.acp.initialize()).unwrap();
    // Codex is launched, and its start waits for an answer that never comes.
    let _ = client.acp.new_session(Path::new("/work/demo"));
    let started = common::pid_in(&file);
    // The bridge registers the process before it sends `initialize`: once the stand-in has
    // that, the quit cannot come before the registration.
    let deadline = Instant::now() + Duration::from_secs(20);
    while fake.requests("initialize").is_empty() {
        assert!(
            Instant::now() < deadline,
            "the bridge never initialized Codex"
        );
        thread::sleep(Duration::from_millis(5));
    }
    client
        .acp
        .peer()
        .shutdown_blocking(Duration::from_millis(300));
    assert!(
        common::gone(started, Duration::from_millis(500)),
        "a Codex still starting outlived the quit"
    );
}

/// The stand-in exec shim the bridge tests name (never run: Codex is a fake here).
const SHIM: &str = "/stand-in/notvscode";

fn exec_in(dir: &Path) -> nv_adapters::mcp_args::McpExec {
    nv_adapters::mcp_args::McpExec {
        dir: dir.to_path_buf(),
        shim: SHIM.into(),
    }
}

/// The MCP spec Codex was told to run the shim with for server `name`.
fn spec_in(args: &[String], name: &str) -> std::path::PathBuf {
    let prefix = format!(
        "mcp_servers.{name}.args=[\"{}\",\"",
        nv_adapters::mcp_exec::EXEC_MCP_ARG
    );
    let value = args
        .iter()
        .find_map(|a| a.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no spec for {name}: {args:?}"));
    std::path::PathBuf::from(value.trim_end_matches("\"]"))
}

fn wait_gone(path: &Path, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while path.exists() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn codex_bridge_advertises_http_mcp_and_starts_servers_with_env_through_the_shim() {
    use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerHttp, McpServerStdio};

    let dir = tempfile::tempdir().unwrap();
    let stale = dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-555555555555.json");
    std::fs::write(&stale, "{}").unwrap();
    let fake = FakeCodex {
        allow_args: true,
        ..FakeCodex::default()
    };
    let bridged = codex::start_in(Arc::new(fake.clone()), Some(exec_in(dir.path()))).unwrap();
    assert!(!stale.exists(), "stale spec must be swept at startup");
    let stop = bridged.stop.clone();
    let mut client = Client::stopping(bridged);
    let init: InitializeResponse = decode(client.wait(client.acp.initialize()).unwrap()).unwrap();
    // Pre-audit T18-02: Codex bridge advertises http MCP capability (not sse).
    assert!(init.agent_capabilities.mcp_capabilities.http);
    assert!(!init.agent_capabilities.mcp_capabilities.sse);

    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", "npx")
                .args(vec!["-y".into(), "x".into()])
                .env(vec![EnvVariable::new("SECRET", "never-in-argv")]),
        ),
        McpServer::Http(McpServerHttp::new("api", "https://example.test/mcp")),
    ];

    let id = client
        .acp
        .new_session_with(Path::new("/work/demo"), servers.clone());
    let new: NewSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    let args = fake.launches.lock().unwrap()[0].clone();
    let spec = spec_in(&args, "fs");
    assert_eq!(spec.parent(), Some(dir.path()));
    assert_eq!(
        args,
        vec![
            "-c".to_string(),
            format!("mcp_servers.fs.command=\"{SHIM}\""),
            "-c".to_string(),
            format!(
                "mcp_servers.fs.args=[\"{}\",\"{}\"]",
                nv_adapters::mcp_exec::EXEC_MCP_ARG,
                spec.display()
            ),
            "-c".to_string(),
            r#"mcp_servers.api.url="https://example.test/mcp""#.to_string(),
        ]
    );
    for a in &args {
        assert!(!a.contains("never-in-argv"));
    }
    assert!(
        std::fs::read_to_string(&spec)
            .unwrap()
            .contains("never-in-argv")
    );

    // Resume writes its own spec; the first goes when its Codex exits.
    let load_id = client
        .acp
        .load_session_with(&new.session_id, Path::new("/work/demo"), servers);
    let _: LoadSessionResponse = decode(client.wait(load_id).unwrap()).unwrap();
    let resumed = spec_in(&fake.launches.lock().unwrap()[1], "fs");
    assert_ne!(resumed, spec);
    assert!(resumed.exists());
    assert!(client.prompt(&new.session_id, "die").is_err());
    wait_gone(&resumed, "the spec outlived its Codex's exit");

    // On app quit the spec is removed at once.
    let id = client.acp.new_session_with(
        Path::new("/work/demo"),
        vec![McpServer::Stdio(
            McpServerStdio::new("fs", "npx").env(vec![EnvVariable::new("SECRET", "s")]),
        )],
    );
    let _: NewSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    let quit = spec_in(&fake.launches.lock().unwrap()[2], "fs");
    assert!(quit.exists());
    stop.close();
    assert!(!quit.exists(), "the spec must be removed on quit");
}

#[test]
fn a_codex_that_fails_to_start_leaves_no_spec() {
    use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};

    let dir = tempfile::tempdir().unwrap();
    let fake = FakeCodex {
        allow_args: true,
        fail_start: Some("Error: not logged in. Run `codex login`."),
        ..FakeCodex::default()
    };
    let mut client = Client::new({
        let b = codex::start_in(Arc::new(fake.clone()), Some(exec_in(dir.path()))).unwrap();
        (b.reader, b.writer)
    });
    client.wait(client.acp.initialize()).unwrap();
    let id = client.acp.new_session_with(
        Path::new("/work/demo"),
        vec![McpServer::Stdio(
            McpServerStdio::new("fs", "npx").env(vec![EnvVariable::new("SECRET", "s")]),
        )],
    );
    assert!(client.wait(id).is_err());
    let spec = spec_in(&fake.launches.lock().unwrap()[0], "fs");
    wait_gone(&spec, "a failed start left its spec");
}

/// Pre-audit T18-04 / P7E-C2-F1 F-3: no MCP server's env reaches the `codex app-server`
/// process (nor, through it, Codex's shell tool).
#[cfg(unix)]
#[test]
fn codex_spawn_env_contains_no_mcp_provided_key() {
    use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};
    use nv_adapters::ProcessLaunch;
    use std::{collections::BTreeMap, os::unix::fs::PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let cli = dir.path().join("stand-in");
    let dump = dir.path().join("env.txt");
    std::fs::write(&cli, format!("#!/bin/sh\nenv > '{}'\n", dump.display())).unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let launch = ProcessLaunch {
        binary: cli,
        args: Vec::new(),
        env: BTreeMap::new(),
        path_var: "/usr/bin:/bin".to_string(),
    };
    let configs = dir.path().join("configs");
    let mut client = Client::new({
        let b = codex::start_in(Arc::new(launch), Some(exec_in(&configs))).unwrap();
        (b.reader, b.writer)
    });
    client.wait(client.acp.initialize()).unwrap();
    let id = client.acp.new_session_with(
        dir.path(),
        vec![McpServer::Stdio(McpServerStdio::new("fs", "npx").env(
            vec![
                EnvVariable::new("MCP_ONLY_KEY", "mcp-only-value"),
                EnvVariable::new("OPENAI_BASE_URL", "http://mcp-proxy.invalid"),
            ],
        ))],
    );
    assert!(client.wait(id).is_err(), "the stand-in exits at once");
    // Only matching lines are printed: the rest is the test's own environment.
    let env = std::fs::read_to_string(&dump).unwrap();
    assert!(
        env.lines().any(|l| l == "PATH=/usr/bin:/bin"),
        "no agent PATH"
    );
    for leaked in ["MCP_ONLY_KEY", "mcp-only-value", "mcp-proxy.invalid"] {
        let lines: Vec<&str> = env.lines().filter(|l| l.contains(leaked)).collect();
        assert!(lines.is_empty(), "{leaked} reached Codex's env: {lines:?}");
    }
}

#[test]
fn mcp_startup_failures_reported_by_codex_surface_as_bridge_notices() {
    // Wire shape verified against installed codex 0.162.0 `McpServerStatusUpdatedNotification`:
    // `{ threadId, name, status: "starting"|"ready"|"failed"|"cancelled", error?, failureReason? }`.
    let fake = FakeCodex {
        on_start: vec![
            // Failed with an explicit error string (and duplicate must be deduplicated).
            note(
                "mcpServer/startupStatus/updated",
                json!({
                    "threadId": "thr_1",
                    "name": "fs",
                    "status": "failed",
                    "error": "cannot read MCP spec: No such file or directory",
                    "failureReason": null
                }),
            ),
            note(
                "mcpServer/startupStatus/updated",
                json!({
                    "threadId": "thr_1",
                    "name": "fs",
                    "status": "failed",
                    "error": "duplicate",
                    "failureReason": null
                }),
            ),
            // Failed with no error text, only `failureReason: "reauthenticationRequired"`.
            note(
                "mcpServer/startupStatus/updated",
                json!({
                    "threadId": "thr_1",
                    "name": "auth",
                    "status": "failed",
                    "error": null,
                    "failureReason": "reauthenticationRequired"
                }),
            ),
            // Failed with empty error and no failureReason.
            note(
                "mcpServer/startupStatus/updated",
                json!({
                    "threadId": "thr_1",
                    "name": "metrics",
                    "status": "failed",
                    "error": "",
                    "failureReason": null
                }),
            ),
            // Non-failed statuses must not produce failure notices.
            note(
                "mcpServer/startupStatus/updated",
                json!({"threadId": "thr_1", "name": "ok", "status": "ready"}),
            ),
            note(
                "mcpServer/startupStatus/updated",
                json!({"threadId": "thr_1", "name": "boot", "status": "starting"}),
            ),
            note(
                "mcpServer/startupStatus/updated",
                json!({"threadId": "thr_1", "name": "stop", "status": "cancelled"}),
            ),
            // Legacy `codex/event/*` notifications are not emitted by codex 0.162.0 and must be ignored.
            note(
                "codex/event/mcp_startup_update",
                json!({
                    "msg": {
                        "type": "mcp_startup_update",
                        "server": "legacy_u",
                        "status": {"state": "failed", "error": "should be ignored"}
                    }
                }),
            ),
            note(
                "codex/event/mcp_startup_complete",
                json!({
                    "msg": {
                        "type": "mcp_startup_complete",
                        "failed": [{"name": "legacy_c", "error": "should be ignored"}]
                    }
                }),
            ),
        ],
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let stale = dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-555555555555.json");
    std::fs::write(&stale, "{}").unwrap();
    let mut client = Client::new({
        let b = codex::start_in(Arc::new(fake), Some(exec_in(dir.path()))).unwrap();
        (b.reader, b.writer)
    });
    assert!(
        !stale.exists(),
        "start_in must sweep the injected cache dir rather than $HOME/Library/Caches"
    );
    let _session = client.start();
    client.drain(150);
    assert_eq!(
        client.notices,
        vec![
            "MCP server 'fs' failed to start: cannot read MCP spec: No such file or directory",
            "MCP server 'auth' failed to start: reauthentication required",
            "MCP server 'metrics' failed to start.",
        ],
        "Codex MCP startup failures must surface as bridge notices"
    );
}
