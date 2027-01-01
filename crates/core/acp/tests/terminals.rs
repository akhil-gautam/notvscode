//! `terminal/*` run by the client, directly and for the fake agent.
#![cfg(unix)]
use nv_acp::{
    AcpClient, AgentRequest, ClientEvent, Terminals, classify, decode,
    schema::v1::{
        CreateTerminalRequest, EnvVariable, InitializeResponse, NewSessionResponse, SessionUpdate,
        TerminalId, ToolCallContent,
    },
    text_block,
};
use nv_jsonrpc::Peer;
use serde_json::json;
use std::{path::Path, time::Duration};

fn create(t: &Terminals, req: CreateTerminalRequest) -> TerminalId {
    t.create(&req, Path::new("/tmp")).expect("spawned")
}

#[test]
fn a_command_runs_with_merged_output_and_its_exit_code() {
    let t = Terminals::new();
    let id = create(
        &t,
        CreateTerminalRequest::new("s", "/bin/sh")
            .args(vec!["-c".into(), "echo out; sleep x; exit 3".into()]),
    );
    let exit = t.wait(&id).unwrap();
    assert_eq!(exit.exit_code, Some(3));
    let out = t.output(&id).unwrap();
    // `sleep x` complains on stderr.
    assert!(
        out.output.contains("out\n") && out.output.contains("sleep: invalid time interval"),
        "{out:?}"
    );
    assert!(!out.truncated);
    assert_eq!(out.exit_status.unwrap().exit_code, Some(3));
    let snap = t.snapshot(&id).unwrap();
    assert_eq!(snap.command, "/bin/sh -c echo out; sleep x; exit 3");
}

#[test]
fn a_bare_command_line_runs_in_a_shell_with_env_and_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let t = Terminals::new();
    let id = t
        .create(
            &CreateTerminalRequest::new("s", "echo $GREETING && pwd")
                .env(vec![EnvVariable::new("GREETING", "hi")]),
            dir.path(),
        )
        .unwrap();
    t.wait(&id).unwrap();
    let out = t.output(&id).unwrap().output;
    let pwd = std::fs::canonicalize(dir.path()).unwrap();
    assert_eq!(out, format!("hi\n{}\n", pwd.display()));
}

#[test]
fn output_is_capped_from_the_front_at_a_char_boundary() {
    let t = Terminals::new();
    let id = create(
        &t,
        CreateTerminalRequest::new("s", "echo 'aaaaaaaaaaéé-end'").output_byte_limit(8u64),
    );
    t.wait(&id).unwrap();
    let out = t.output(&id).unwrap();
    assert!(out.truncated);
    // 8 bytes from the end would split the first "é" (2 bytes); the cut moves forward to a
    // boundary.
    assert_eq!(out.output, "é-end\n");
}

#[test]
fn kill_stops_a_running_command_and_release_forgets_it() {
    let t = Terminals::new();
    let id = create(&t, CreateTerminalRequest::new("s", "sleep 30"));
    std::thread::sleep(Duration::from_millis(50));
    assert!(t.output(&id).unwrap().exit_status.is_none());
    t.kill(&id).unwrap();
    let exit = t.wait(&id).unwrap();
    assert_eq!(exit.signal.as_deref(), Some("SIGKILL"));
    t.release(&id).unwrap();
    assert_eq!(t.output(&id).unwrap_err().code, -32002);
    assert!(t.release(&id).is_err());
    // The tool card still shows how it ended.
    let last = t
        .snapshot(&id)
        .expect("the released terminal's last output");
    assert_eq!(last.command, "sleep 30");
    assert_eq!(last.exit.and_then(|e| e.signal).as_deref(), Some("SIGKILL"));
}

#[test]
fn a_missing_program_is_an_error() {
    let t = Terminals::new();
    let err = t
        .create(
            &CreateTerminalRequest::new("s", "/nonexistent/tool").args(vec!["x".into()]),
            Path::new("/tmp"),
        )
        .unwrap_err();
    assert!(
        err.message.contains("cannot run /nonexistent/tool"),
        "{err:?}"
    );
}

#[test]
fn the_fake_agent_runs_a_command_through_the_client() {
    let script = serde_json::from_value(json!({"turns": [{"steps": [
        {"do": "terminal", "id": "run", "command": "echo from-terminal", "echo": true}
    ]}]}))
    .unwrap();
    let (r, w) = nv_fake_agent::in_process(script);
    let (peer, rx) = Peer::from_streams(r, w);
    let client = AcpClient::new(peer);
    let terminals = Terminals::new();
    let next = || loop {
        if let Some(ev) = classify(rx.recv_blocking().unwrap()) {
            return ev;
        }
    };
    let init = client.initialize();
    let ClientEvent::Response { id, result } = next() else {
        panic!()
    };
    assert_eq!(id, init);
    decode::<InitializeResponse>(result.unwrap()).unwrap();
    client.new_session(Path::new("/tmp"));
    let ClientEvent::Response { result, .. } = next() else {
        panic!()
    };
    let session = decode::<NewSessionResponse>(result.unwrap())
        .unwrap()
        .session_id;
    let prompt = client.prompt(&session, vec![text_block("run it")]);
    let mut text = String::new();
    let mut embedded = None;
    loop {
        match next() {
            ClientEvent::Request(req) => {
                if let Some(other) = terminals.handle(req, Path::new("/tmp")) {
                    let AgentRequest::ReadTextFile(..) = other else {
                        panic!("{other:?}")
                    };
                }
            }
            ClientEvent::Update(n) => match n.update {
                SessionUpdate::ToolCall(tc) => {
                    if let Some(ToolCallContent::Terminal(term)) = tc.content.first() {
                        embedded = Some(term.terminal_id.clone());
                    }
                }
                SessionUpdate::AgentMessageChunk(c) => {
                    if let nv_acp::schema::v1::ContentBlock::Text(t) = c.content {
                        text.push_str(&t.text);
                    }
                }
                _ => {}
            },
            ClientEvent::Response { id, .. } if id == prompt => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(text, "from-terminal\n");
    // The agent released its terminal after reading the output; its card keeps it.
    let last = terminals
        .snapshot(&embedded.unwrap())
        .expect("kept after release");
    assert_eq!(last.output, "from-terminal\n");
}

/// A command that starts a second shell in its process group, which prints `started` once it
/// runs and then sleeps (the terminal fuse runs no `&` or `$!`, so the test watches the group).
const STARTS_A_SHELL: &str = "sh -c 'echo started; sleep 30'; :";

/// Whether process group `pgid` has a member left (a zombie counts): signal 0 to the group.
fn group_alive(pgid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", "--", &format!("-{pgid}")])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The process group of terminal `id`'s command (it leads it), once the shell it started has
/// printed `started`.
fn started_group(t: &Terminals, id: &TerminalId) -> u32 {
    let pgid = t.pid(id).expect("the command's pid");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !t.output(id).unwrap().output.contains("started\n") {
        assert!(
            std::time::Instant::now() < deadline,
            "the shell never started"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(group_alive(pgid), "the group runs");
    pgid
}

fn gone(pgid: u32) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while group_alive(pgid) {
        if std::time::Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn kill_and_release_stop_what_the_command_started() {
    let t = Terminals::new();
    for release in [false, true] {
        let id = create(&t, CreateTerminalRequest::new("s", STARTS_A_SHELL));
        let group = started_group(&t, &id);
        let started = std::time::Instant::now();
        if release {
            t.release(&id).unwrap();
        } else {
            t.kill(&id).unwrap();
            t.wait(&id).unwrap();
        }
        assert!(gone(group), "release: {release}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

/// Unfused (the app), a command finds programs on the login shell's `PATH` the terminals were
/// made with, and the agent's own variables come last, so they win. Read from the environment
/// the terminals build, not by running a command: armed (here), the test fuse replaces it with
/// its own fixed one (`terminal_fuse.rs`).
#[test]
fn commands_get_the_login_shell_path_and_the_agents_env_wins() {
    let t = Terminals::with_path("/login/bin:/usr/bin:/bin");
    let env = t.environment(
        &CreateTerminalRequest::new("s", "pwd").env(vec![EnvVariable::new("GREETING", "hi")]),
    );
    let last = |name: &str| {
        env.iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(last("PATH").as_deref(), Some("/login/bin:/usr/bin:/bin"));
    assert_eq!(
        env.last(),
        Some(&("GREETING".to_string(), "hi".to_string()))
    );
    assert!(
        Terminals::new()
            .environment(&CreateTerminalRequest::new("s", "pwd"))
            .iter()
            .all(|(n, _)| n != "PATH"),
        "no PATH of its own: the client's"
    );
}

#[test]
fn live_terminals_per_session_are_capped_until_released() {
    use nv_acp::MAX_LIVE_TERMINALS;
    let dir = tempfile::tempdir().unwrap();
    let t = Terminals::new();
    let mut ids = Vec::new();
    for i in 0..MAX_LIVE_TERMINALS {
        let id = t
            .create(
                &CreateTerminalRequest::new("s", "sleep").args(vec!["2".into()]),
                dir.path(),
            )
            .unwrap_or_else(|e| panic!("terminal {i} should spawn: {e}"));
        ids.push(id);
    }
    let err = t
        .create(
            &CreateTerminalRequest::new("s", "echo").args(vec!["overflow".into()]),
            dir.path(),
        )
        .expect_err("one more than the session cap is refused");
    assert!(
        err.message.contains("too many live terminals"),
        "{}",
        err.message
    );

    t.release(&ids[0]).unwrap();
    let extra = t
        .create(
            &CreateTerminalRequest::new("s", "echo").args(vec!["after-release".into()]),
            dir.path(),
        )
        .expect("a released slot frees capacity");
    t.wait(&extra).unwrap();
    assert_eq!(t.output(&extra).unwrap().output, "after-release\n");
    let _ = t.release(&extra);
    for id in &ids {
        let _ = t.release(id);
    }
}

#[test]
fn a_huge_output_byte_limit_still_returns_output_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let t = Terminals::new();
    let id = t
        .create(
            &CreateTerminalRequest::new("s", "echo")
                .args(vec!["clamped-ok".into()])
                .output_byte_limit(u64::MAX),
            dir.path(),
        )
        .unwrap();
    t.wait(&id).unwrap();
    let out = t.output(&id).unwrap();
    assert_eq!(out.output, "clamped-ok\n");
    assert!(!out.truncated);
    t.release(&id).unwrap();
}
