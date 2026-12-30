//! The Claude Code bridge against a scripted stand-in for `claude` that replays a recorded
//! session (tests/fixtures/claude-write.jsonl) and answers control requests like it does.
mod common;

use common::Client;
use nv_acp::{
    decode,
    schema::v1::{
        AvailableCommandInput, InitializeResponse, LoadSessionResponse, NewSessionResponse,
        PlanEntryStatus, PromptResponse, SessionConfigId, SessionConfigKind, SessionConfigValueId,
        SessionId, SessionModeId, SessionUpdate, StopReason, ToolCallContent, ToolCallStatus,
        ToolKind,
    },
    text_block,
};
use nv_adapters::{Launch, Transport, claude};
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
    /// Run a real process as well ([`common::lingering_cli`]), writing its child's pid here.
    lingering: Option<std::path::PathBuf>,
    /// After answering `initialize`, stop reading stdin (wedged) for this long, then exit.
    deaf_for: Option<Duration>,
    /// After answering `initialize`, stop reading stdin for this long, then go on.
    pause_for: Option<Duration>,
    /// Exits on EOF, as Claude Code does ([`common::eof_cli`]): this file is created when the
    /// stand-in's stdin closes, and the process writes the second one on exiting.
    exits_on_eof: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// `initialize`'s `commands`, in place of the recorded ones.
    commands: Option<Value>,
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
                            if let Some(commands) = &self.commands {
                                init["response"]["response"]["commands"] = commands.clone();
                            }
                            send(&mut out, &init);
                            if let Some(deaf) = self.deaf_for {
                                thread::sleep(deaf);
                                return;
                            }
                            if let Some(pause) = self.pause_for {
                                thread::sleep(pause);
                            }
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
                        "latin1" => {
                            let line = b"{\"type\": \"stream_event\", \"parent_tool_use_id\": null, \"event\": {\"type\": \"content_block_delta\", \"index\": 0, \"delta\": {\"type\": \"text_delta\", \"text\": \"caf\xe9\"}}}\n";
                            let _ = out.write_all(line);
                            send(&mut out, &result("success", false, ""));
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
        if let Some((eof, _)) = &self.exits_on_eof {
            let _ = std::fs::write(eof, "");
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
        let child = match (&self.lingering, &self.exits_on_eof) {
            (Some(file), _) => Some(common::lingering_cli(file)?),
            (None, Some((eof, done))) => Some(common::eof_cli(eof, done)?),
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

#[test]
fn a_new_session_starts_claude_in_stream_json_mode_with_modes_models_and_commands() {
    let fake = FakeClaude::default();
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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

/// Claude's `argumentHint` reaches the client as the command's unstructured input hint; an
/// empty one is no hint (pre-audit T16-03).
#[test]
fn command_argument_hints_become_input_hints() {
    let fake = FakeClaude {
        commands: Some(json!([
            {"name": "compact", "description": "Summarize the conversation", "argumentHint": "<instructions>"},
            {"name": "init", "description": "Initialize", "argumentHint": ""}
        ])),
        ..FakeClaude::default()
    };
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
    client.wait(client.acp.initialize()).unwrap();
    let id = client.acp.new_session(Path::new("/work/demo"));
    client.wait(id).unwrap();
    client.drain(200);
    let commands = client
        .updates
        .iter()
        .find_map(|u| match u {
            SessionUpdate::AvailableCommandsUpdate(c) => Some(c.available_commands.clone()),
            _ => None,
        })
        .expect("the commands are sent");
    let hints: Vec<(String, Option<String>)> = commands
        .into_iter()
        .map(|c| {
            let hint = c.input.map(|i| match i {
                AvailableCommandInput::Unstructured(u) => u.hint,
                #[allow(unreachable_patterns)]
                _ => panic!("unstructured"),
            });
            (c.name, hint)
        })
        .collect();
    assert_eq!(
        hints,
        [
            ("compact".to_string(), Some("<instructions>".to_string())),
            ("init".to_string(), None)
        ]
    );
}

#[test]
fn a_recorded_turn_streams_text_and_a_write_that_asks_for_permission() {
    let fake = FakeClaude::default();
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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
fn a_line_that_is_not_utf8_is_read_lossily_not_taken_for_an_exit() {
    let fake = FakeClaude::default();
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
    let session = client.start();
    assert_eq!(client.prompt(&session, "latin1"), Ok(StopReason::EndTurn));
    assert_eq!(client.text(), "caf\u{FFFD}");
    assert_eq!(client.prompt(&session, "again"), Ok(StopReason::EndTurn));
}

#[test]
fn a_claude_that_cannot_start_reports_its_stderr() {
    let fake = FakeClaude {
        fail_start: Some("Invalid API key · Please run /login"),
        ..FakeClaude::default()
    };
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
    client.wait(client.acp.initialize()).unwrap();
    let err = client
        .wait(client.acp.new_session(Path::new("/work/demo")))
        .unwrap_err();
    assert!(err.message.contains("Please run /login"), "{}", err.message);
}

#[test]
fn load_resumes_the_session_and_mode_and_model_changes_are_control_requests() {
    let fake = FakeClaude::default();
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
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
    let mut client = Client::new(claude::bridge(Arc::new(fake.clone())).unwrap());
    client.wait(client.acp.initialize()).unwrap();
    let err = client.prompt(&SessionId::new("nope"), "hi").unwrap_err();
    assert_eq!(err.message, "unknown session");
}

#[test]
fn quitting_stops_claude_and_what_it_started() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let fake = FakeClaude {
        lingering: Some(file.clone()),
        ..FakeClaude::default()
    };
    let mut client = Client::stopping(
        claude::start_in(Arc::new(fake.clone()), Some(dir.path().to_path_buf())).unwrap(),
    );
    client.wait(client.acp.initialize()).unwrap();
    client
        .wait(client.acp.new_session(Path::new("/work/demo")))
        .unwrap();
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
    // Killed before the call returned (the bridge's own kill comes 2 s later, and on quit
    // never): only the kernel's reaping is left.
    assert!(
        common::gone(started, Duration::from_millis(500)),
        "what Claude Code started outlived the quit"
    );
}

#[test]
fn stopping_a_claude_that_stopped_reading_does_not_wait_for_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fake = FakeClaude {
        lingering: Some(dir.path().join("pid")),
        deaf_for: Some(Duration::from_secs(5)),
        ..FakeClaude::default()
    };
    let mut client = Client::stopping(
        claude::start_in(Arc::new(fake.clone()), Some(dir.path().to_path_buf())).unwrap(),
    );
    client.wait(client.acp.initialize()).unwrap();
    let new: NewSessionResponse = decode(
        client
            .wait(client.acp.new_session(Path::new("/work/demo")))
            .unwrap(),
    )
    .unwrap();
    // More than the pipe holds: the bridge's write to Claude blocks, holding its stdin.
    let _ = client
        .acp
        .prompt(&new.session_id, vec![text_block("x".repeat(1 << 20))]);
    thread::sleep(Duration::from_secs(1));
    let peer = client.acp.peer().clone();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let started = Instant::now();
        peer.shutdown();
        let shutdown = started.elapsed();
        let started = Instant::now();
        peer.shutdown_blocking(Duration::from_millis(300));
        let _ = tx.send((shutdown, started.elapsed()));
    });
    let (shutdown, blocking) = rx
        .recv_timeout(Duration::from_secs(4))
        .expect("the shutdown waited for the wedged write");
    assert!(
        shutdown < Duration::from_millis(100),
        "shutdown took {shutdown:?}"
    );
    assert!(
        blocking < Duration::from_millis(800),
        "a blocking shutdown past its deadline: {blocking:?}"
    );
}

#[test]
fn a_quit_while_the_bridge_reaps_claude_keeps_its_deadline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    // Claude closes its output right after `initialize` but its process lingers: the
    // bridge's reader is busy reaping it (holding it) when the quit comes.
    let fake = FakeClaude {
        lingering: Some(file.clone()),
        deaf_for: Some(Duration::ZERO),
        ..FakeClaude::default()
    };
    let mut client = Client::stopping(
        claude::start_in(Arc::new(fake.clone()), Some(dir.path().to_path_buf())).unwrap(),
    );
    client.wait(client.acp.initialize()).unwrap();
    let _ = client.wait(client.acp.new_session(Path::new("/work/demo")));
    let started = common::pid_in(&file);
    thread::sleep(Duration::from_millis(100));
    let quit = Instant::now();
    client
        .acp
        .peer()
        .shutdown_blocking(Duration::from_millis(300));
    assert!(
        quit.elapsed() < Duration::from_millis(650),
        "the quit waited for the reaper: {:?}",
        quit.elapsed()
    );
    assert!(
        common::gone(started, Duration::from_secs(3)),
        "the reaper kills it"
    );
}

#[test]
fn a_write_in_progress_at_the_stop_still_gets_claude_a_graceful_eof() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (eof, done) = (dir.path().join("eof"), dir.path().join("done"));
    let fake = FakeClaude {
        pause_for: Some(Duration::from_millis(600)),
        exits_on_eof: Some((eof, done.clone())),
        ..FakeClaude::default()
    };
    let bridged = claude::start_in(Arc::new(fake.clone()), Some(dir.path().to_path_buf())).unwrap();
    let stop = bridged.stop.clone();
    let mut client = Client::stopping(bridged);
    client.wait(client.acp.initialize()).unwrap();
    let new: NewSessionResponse = decode(
        client
            .wait(client.acp.new_session(Path::new("/work/demo")))
            .unwrap(),
    )
    .unwrap();
    // More than the pipe holds: the bridge's write blocks, holding its stdin, until the
    // stand-in reads on again.
    let _ = client
        .acp
        .prompt(&new.session_id, vec![text_block("x".repeat(1 << 20))]);
    thread::sleep(Duration::from_millis(200));
    // The processes alone, as a quit finds them: the bridge's own thread is the one writing,
    // so it does not close the session either.
    let quit = Instant::now();
    stop.close();
    stop.stop_by(Instant::now() + Duration::from_secs(3));
    let took = quit.elapsed();
    // The write finishes at ~600 ms and the stop closes stdin then, not at the deadline.
    assert!(
        took < Duration::from_millis(2500),
        "waited out the deadline: {took:?}"
    );
    assert!(done.exists(), "Claude was killed, not closed: {took:?}");
}

#[test]
fn claude_bridge_advertises_mcp_capabilities_and_passes_0600_config_file() {
    use nv_acp::schema::v1::{EnvVariable, HttpHeader, McpServer, McpServerHttp, McpServerStdio};

    let cfg_dir = tempfile::tempdir().unwrap();
    let fake = FakeClaude::default();
    let bridged =
        claude::start_in(Arc::new(fake.clone()), Some(cfg_dir.path().to_path_buf())).unwrap();
    let mut client = Client::stopping(bridged);
    let init: InitializeResponse = decode(client.wait(client.acp.initialize()).unwrap()).unwrap();
    // Pre-audit T18-02: Claude bridge advertises http + sse MCP capabilities.
    assert!(init.agent_capabilities.mcp_capabilities.http);
    assert!(init.agent_capabilities.mcp_capabilities.sse);

    let servers = vec![
        McpServer::Stdio(
            McpServerStdio::new("fs", "npx")
                .args(vec!["-y".into(), "x".into()])
                .env(vec![EnvVariable::new("SECRET", "never-in-argv")]),
        ),
        McpServer::Http(
            McpServerHttp::new("api", "https://example.test/mcp")
                .headers(vec![HttpHeader::new("X-Auth", "hdr-never-in-argv")]),
        ),
    ];

    let id = client
        .acp
        .new_session_with(Path::new("/work/demo"), servers.clone());
    let new: NewSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    let args0 = fake.seen.lock().unwrap().launches[0].clone();
    let flag = args0
        .iter()
        .position(|a| a == "--mcp-config")
        .expect("--mcp-config");
    let cfg_path = std::path::PathBuf::from(&args0[flag + 1]);
    assert!(
        cfg_path.starts_with(cfg_dir.path()),
        "test must use injected config dir, not gate-home: {}",
        cfg_path.display()
    );
    assert!(cfg_path.exists(), "config file should exist during session");
    for a in &args0 {
        assert!(!a.contains("never-in-argv"));
        assert!(!a.contains("hdr-never-in-argv"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let body: Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(body["mcpServers"]["fs"]["env"]["SECRET"], "never-in-argv");
    assert_eq!(
        body["mcpServers"]["api"]["headers"]["X-Auth"],
        "hdr-never-in-argv"
    );

    // Resumed session also passes --mcp-config and immediately removes the replaced session's file.
    let load_id = client
        .acp
        .load_session_with(&new.session_id, Path::new("/work/demo"), servers);
    let _: LoadSessionResponse = decode(client.wait(load_id).unwrap()).unwrap();
    let args1 = fake.seen.lock().unwrap().launches[1].clone();
    let flag1 = args1
        .iter()
        .position(|a| a == "--mcp-config")
        .expect("--mcp-config on resume");
    let cfg_path1 = std::path::PathBuf::from(&args1[flag1 + 1]);
    assert!(args1.contains(&"--resume".to_string()));
    assert!(cfg_path1.exists());
    assert!(
        !cfg_path.exists(),
        "replaced session's --mcp-config file must be removed immediately (not after 2 s)"
    );

    // Closing the client removes the active session's --mcp-config file immediately.
    client
        .acp
        .peer()
        .shutdown_blocking(Duration::from_millis(300));
    assert!(
        !cfg_path1.exists(),
        "closed session's --mcp-config file must be removed on close"
    );
}

#[test]
fn claude_bridge_removes_mcp_config_on_exit_quit_and_sweeps_stale_files() {
    use nv_acp::schema::v1::{EnvVariable, McpServer, McpServerStdio};

    let cfg_dir = tempfile::tempdir().unwrap();
    let stale = cfg_dir
        .path()
        .join("mcp-999999-11111111-2222-3333-4444-555555555555.json");
    let keep = cfg_dir.path().join("keep.json");
    std::fs::write(&stale, "{}").unwrap();
    std::fs::write(&keep, "keep").unwrap();

    let servers = vec![McpServer::Stdio(
        McpServerStdio::new("fs", "npx").env(vec![EnvVariable::new("TOKEN", "secret-val")]),
    )];

    // 1. Bridge startup sweeps stale files in its cache dir, leaving unrelated files alone.
    let fake_die = FakeClaude::default();
    let bridged = claude::start_in(
        Arc::new(fake_die.clone()),
        Some(cfg_dir.path().to_path_buf()),
    )
    .unwrap();
    assert!(
        !stale.exists(),
        "stale config file must be swept at startup"
    );
    assert!(keep.exists(), "unrelated file must be preserved");

    // 2. When the CLI exits on its own, its --mcp-config file is removed immediately.
    let mut client = Client::stopping(bridged);
    client.wait(client.acp.initialize()).unwrap();
    let id = client
        .acp
        .new_session_with(Path::new("/work/demo"), servers.clone());
    let new: NewSessionResponse = decode(client.wait(id).unwrap()).unwrap();
    let args = fake_die.seen.lock().unwrap().launches[0].clone();
    let flag = args.iter().position(|a| a == "--mcp-config").unwrap();
    let die_cfg = std::path::PathBuf::from(&args[flag + 1]);
    assert!(die_cfg.exists());

    assert!(client.prompt(&new.session_id, "die").is_err());
    let deadline = Instant::now() + Duration::from_secs(2);
    while die_cfg.exists() {
        assert!(
            Instant::now() < deadline,
            "--mcp-config file outlived process exit"
        );
        thread::sleep(Duration::from_millis(10));
    }

    // 3. On app quit (`stop.close()`), the file is removed synchronously even while a
    //    stdout reader / 5 s deaf process still holds an Arc<Session>.
    let fake_deaf = FakeClaude {
        deaf_for: Some(Duration::from_secs(5)),
        ..FakeClaude::default()
    };
    let bridged2 = claude::start_in(
        Arc::new(fake_deaf.clone()),
        Some(cfg_dir.path().to_path_buf()),
    )
    .unwrap();
    let stop = bridged2.stop.clone();
    let mut client2 = Client::stopping(bridged2);
    client2.wait(client2.acp.initialize()).unwrap();
    let id2 = client2
        .acp
        .new_session_with(Path::new("/work/demo"), servers);
    let _new2: NewSessionResponse = decode(client2.wait(id2).unwrap()).unwrap();
    let args2 = fake_deaf.seen.lock().unwrap().launches[0].clone();
    let flag2 = args2.iter().position(|a| a == "--mcp-config").unwrap();
    let quit_cfg = std::path::PathBuf::from(&args2[flag2 + 1]);
    assert!(quit_cfg.exists());

    // Simulate app quit (only `stop.close()` runs before exit, Arc<Session> is still held!).
    stop.close();
    assert!(
        !quit_cfg.exists(),
        "--mcp-config file must be removed explicitly on quit, not only when Arc<Session> drops"
    );
}

#[test]
fn bash_tool_title_shows_the_command_not_just_its_description() {
    let input = serde_json::json!({
        "command": "printf 'real shell line'",
        "description": "Run unit tests"
    });
    let title = nv_adapters::claude::tool_title("Bash", &input);
    assert!(title.contains("printf 'real shell line'"), "{title}");
    let fields = nv_adapters::claude::tool_title("Bash", &serde_json::json!({}));
    assert_eq!(fields, "Bash");
}

#[cfg(unix)]
#[test]
fn session_new_with_a_non_utf8_mcp_config_dir_fails_before_starting_claude() {
    use nv_acp::schema::v1::{McpServer, McpServerStdio};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let bad_dir = dir.path().join(OsStr::from_bytes(b"mcp-\xff"));
    let fake = FakeClaude::default();
    let mut client =
        Client::stopping(claude::start_in(Arc::new(fake.clone()), Some(bad_dir.clone())).unwrap());
    client.wait(client.acp.initialize()).unwrap();

    let mcp = vec![McpServer::Stdio(McpServerStdio::new(
        "fs",
        "/usr/bin/printenv",
    ))];
    let err = client
        .wait(client.acp.new_session_with(Path::new("/work/demo"), mcp))
        .expect_err("a non-UTF-8 --mcp-config path must not be handed to Claude lossily");
    assert!(
        err.message.contains("--mcp-config") && err.message.contains("not valid UTF-8"),
        "unclear error for non-UTF-8 config path: {err}"
    );
    assert!(
        fake.seen.lock().unwrap().launches.is_empty(),
        "Claude was started with a lossy --mcp-config path"
    );
}
