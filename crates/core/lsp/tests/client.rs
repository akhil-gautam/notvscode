mod common;

use common::{DocumentText, fake_command, fake_launcher, wait_for};
use futures::executor::block_on;
use nv_lsp::lsp::{self, notification, request};
use nv_lsp::{
    LanguageServer, RequestError, ServerEvent, ServerId, ServerRequest, StartOptions, Transport,
};
use serde_json::json;
use std::path::PathBuf;

fn start(args: &[&str]) -> (LanguageServer, common::Events) {
    let (tx, rx) = async_channel::unbounded();
    let options = StartOptions {
        name: "fake".into(),
        root: PathBuf::from("/ws"),
        initialization_options: Some(json!({"fast": true})),
    };
    let server = LanguageServer::start(
        ServerId(1),
        &fake_command(args),
        options,
        &fake_launcher,
        tx,
    )
    .expect("started");
    (server, rx)
}

fn initialized(rx: &common::Events) -> lsp::InitializeResult {
    match wait_for(rx, "initialized", |e| {
        matches!(
            e,
            ServerEvent::Initialized(_) | ServerEvent::InitializeFailed(_)
        )
    }) {
        ServerEvent::Initialized(r) => *r,
        other => panic!("initialize failed: {other:?}"),
    }
}

fn uri() -> lsp::Uri {
    nv_lsp::path_to_uri(std::path::Path::new("/ws/a.fake"))
}

fn open(server: &LanguageServer, text: &str) {
    server.notify::<notification::DidOpenTextDocument>(lsp::DidOpenTextDocumentParams {
        text_document: lsp::TextDocumentItem::new(uri(), "fake".into(), 1, text.into()),
    });
}

#[test]
fn the_handshake_reports_the_servers_capabilities() {
    let (_server, rx) = start(&[]);
    let result = initialized(&rx);
    assert!(result.capabilities.hover_provider.is_some());
    assert_eq!(result.server_info.map(|i| i.name).as_deref(), Some("fake"));
    let (_bare, rx) = start(&["--bare"]);
    assert!(initialized(&rx).capabilities.hover_provider.is_none());
}

#[test]
fn requests_notifications_and_diagnostics_round_trip() {
    let (server, rx) = start(&[]);
    initialized(&rx);
    open(&server, "fn add() {}\nadd();\nerror\n");
    let ServerEvent::Diagnostics(d) = wait_for(&rx, "diagnostics", |e| {
        matches!(e, ServerEvent::Diagnostics(_))
    }) else {
        unreachable!()
    };
    assert_eq!(d.uri, uri());
    assert_eq!(d.diagnostics[0].message, "found error");
    let params = lsp::GotoDefinitionParams {
        text_document_position_params: lsp::TextDocumentPositionParams::new(
            lsp::TextDocumentIdentifier::new(uri()),
            lsp::Position::new(1, 1),
        ),
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
    };
    let def = block_on(server.request::<request::GotoDefinition>(params)).expect("reply");
    let Some(lsp::GotoDefinitionResponse::Array(locations)) = def else {
        panic!("{def:?}")
    };
    assert_eq!(locations[0].range.start, lsp::Position::new(0, 3));
    let text = block_on(server.request::<DocumentText>(json!({"uri": uri()}))).unwrap();
    assert_eq!(text.as_deref(), Some("fn add() {}\nadd();\nerror\n"));
}

#[test]
fn server_requests_are_answered_by_the_owner() {
    let (server, rx) = start(&[]);
    initialized(&rx);
    let ServerEvent::Request(ServerRequest::Configuration(params, reply)) =
        wait_for(&rx, "configuration", |e| {
            matches!(e, ServerEvent::Request(ServerRequest::Configuration(..)))
        })
    else {
        unreachable!()
    };
    assert_eq!(params.items[0].section.as_deref(), Some("fake"));
    reply.send(vec![json!({"answer": 42})]);
    let ServerEvent::Log(log) = wait_for(&rx, "log", |e| matches!(e, ServerEvent::Log(_))) else {
        unreachable!()
    };
    assert_eq!(log.message, "configuration: [{\"answer\":42}]");
    assert!(server.log().contains(&log.message));

    open(&server, "x\n");
    let exec = server.request::<request::ExecuteCommand>(lsp::ExecuteCommandParams {
        command: "fake.applyEdit".into(),
        arguments: vec![json!(uri())],
        work_done_progress_params: Default::default(),
    });
    let waiter = std::thread::spawn(move || block_on(exec));
    let ServerEvent::Request(ServerRequest::ApplyEdit(params, reply)) =
        wait_for(&rx, "applyEdit", |e| {
            matches!(e, ServerEvent::Request(ServerRequest::ApplyEdit(..)))
        })
    else {
        unreachable!()
    };
    assert_eq!(params.label.as_deref(), Some("Fake Edit"));
    reply.send(lsp::ApplyWorkspaceEditResponse {
        applied: true,
        failure_reason: None,
        failed_change: None,
    });
    assert_eq!(
        waiter.join().unwrap().unwrap(),
        Some(json!({"applied": true}))
    );
}

#[test]
fn unanswered_server_requests_get_defaults() {
    let (_server, rx) = start(&[]);
    initialized(&rx);
    let ServerEvent::Request(ServerRequest::Configuration(_, reply)) =
        wait_for(&rx, "configuration", |e| {
            matches!(e, ServerEvent::Request(_))
        })
    else {
        unreachable!()
    };
    drop(reply);
    let ServerEvent::Log(log) = wait_for(&rx, "log", |e| matches!(e, ServerEvent::Log(_))) else {
        unreachable!()
    };
    assert_eq!(log.message, "configuration: [null]");
}

#[test]
fn a_crash_ends_the_connection_with_its_stderr() {
    let (server, rx) = start(&["--crash-on", "boom", "--stderr", "fake: about to start"]);
    initialized(&rx);
    open(&server, "boom\n");
    let ServerEvent::Exited(info) = wait_for(&rx, "exit", |e| matches!(e, ServerEvent::Exited(_)))
    else {
        unreachable!()
    };
    assert!(!info.requested);
    assert_eq!(info.code, None, "an in-process server has no exit code");
    assert!(
        info.stderr_tail.contains("fake: about to start"),
        "{info:?}"
    );
    let params = lsp::HoverParams {
        text_document_position_params: lsp::TextDocumentPositionParams::new(
            lsp::TextDocumentIdentifier::new(uri()),
            lsp::Position::new(0, 0),
        ),
        work_done_progress_params: Default::default(),
    };
    assert_eq!(
        block_on(server.request::<request::HoverRequest>(params)),
        Err(RequestError::Stopped)
    );
}

#[test]
fn stop_shuts_the_server_down() {
    let (server, rx) = start(&[]);
    initialized(&rx);
    server.stop();
    let ServerEvent::Exited(info) = wait_for(&rx, "exit", |e| matches!(e, ServerEvent::Exited(_)))
    else {
        unreachable!()
    };
    assert!(info.requested);
    assert_eq!(info.error, None);
}

/// The wait is for the stop to finish: it cannot return at once while a slow server is
/// still shutting down.
#[test]
fn waiting_for_stops_waits_for_a_slow_shutdown() {
    let (server, rx) = start(&["--shutdown-delay", "800"]);
    initialized(&rx);
    server.stop();
    let started = std::time::Instant::now();
    assert!(nv_lsp::wait_for_stops(std::time::Duration::from_secs(20)));
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(600),
        "returned after {:?}, before the server had shut down",
        started.elapsed()
    );
    wait_for(&rx, "exit", |e| matches!(e, ServerEvent::Exited(_)));
}

/// A server that never finishes does not hold the quit past the limit.
#[test]
fn waiting_for_stops_gives_up_at_its_limit() {
    let (server, rx) = start(&["--shutdown-delay", "1500"]);
    initialized(&rx);
    server.stop();
    let started = std::time::Instant::now();
    assert!(!nv_lsp::wait_for_stops(std::time::Duration::from_millis(
        100
    )));
    assert!(started.elapsed() < std::time::Duration::from_millis(1000));
    assert!(nv_lsp::wait_for_stops(std::time::Duration::from_secs(20)));
}

#[test]
fn a_huge_stderr_line_is_cut_in_the_log() {
    let long = "e".repeat(200_000);
    let (server, rx) = start(&["--stderr", &long]);
    initialized(&rx);
    let line = log_has(&server, "eeee");
    assert!(
        line.len() + 4 <= nv_lsp::client::LOG_LINE_BYTES + 8,
        "{} bytes",
        line.len() + 4
    );
    // The lines after it are still read.
    server.stop();
}

#[test]
fn junk_from_the_server_does_not_end_the_connection() {
    use nv_fake_lsp::{read_message, write_message};
    let (stdin_r, stdin_w) = std::io::pipe().unwrap();
    let (stdout_r, mut stdout_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut input = std::io::BufReader::new(stdin_r);
        while let Ok(Some(msg)) = read_message(&mut input) {
            let id = msg.get("id").cloned();
            match msg["method"].as_str() {
                Some("initialize") => {
                    let send = |out: &mut std::io::PipeWriter, v| write_message(out, &v).unwrap();
                    send(
                        &mut stdout_w,
                        json!({"jsonrpc": "2.0", "method": "custom/unknown", "params": {}}),
                    );
                    send(
                        &mut stdout_w,
                        json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": 5}}),
                    );
                    send(
                        &mut stdout_w,
                        json!({"jsonrpc": "2.0", "id": "s1", "method": "custom/serverRequest"}),
                    );
                    send(
                        &mut stdout_w,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"capabilities": {}}}),
                    );
                }
                Some("fake/documentText") => {
                    write_message(
                        &mut stdout_w,
                        &json!({"jsonrpc": "2.0", "id": id, "result": "alive"}),
                    )
                    .unwrap();
                }
                _ => {}
            }
        }
    });
    let launcher = move |_: &nv_lsp::ServerCommand, _: &std::path::Path| {
        Ok(Transport::Streams {
            reader: Box::new(stdout_r.try_clone()?),
            writer: Box::new(stdin_w.try_clone()?),
            stderr: None,
        })
    };
    let (tx, rx) = async_channel::unbounded();
    let options = StartOptions {
        name: "junk".into(),
        root: PathBuf::from("/ws"),
        initialization_options: None,
    };
    let server =
        LanguageServer::start(ServerId(7), &fake_command(&[]), options, &launcher, tx).unwrap();
    initialized(&rx);
    let text = block_on(server.request::<DocumentText>(json!({"uri": "file:///x"}))).unwrap();
    assert_eq!(text.as_deref(), Some("alive"));
}

/// A hand-written server that writes `junk` (raw bytes) before every reply and answers
/// `fake/documentText` with "alive" afterwards.
fn start_with_raw_junk(junk: Vec<u8>) -> (LanguageServer, common::Events) {
    use nv_fake_lsp::{read_message, write_message};
    use std::io::Write;
    let (stdin_r, stdin_w) = std::io::pipe().unwrap();
    let (stdout_r, mut stdout_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut input = std::io::BufReader::new(stdin_r);
        while let Ok(Some(msg)) = read_message(&mut input) {
            let id = msg.get("id").cloned();
            let reply = match msg["method"].as_str() {
                Some("initialize") => {
                    json!({"jsonrpc": "2.0", "id": id, "result": {"capabilities": {}}})
                }
                Some("fake/documentText") => json!({"jsonrpc": "2.0", "id": id, "result": "alive"}),
                _ => continue,
            };
            if stdout_w.write_all(&junk).is_err() {
                return;
            }
            write_message(&mut stdout_w, &reply).unwrap();
        }
    });
    let launcher = move |_: &nv_lsp::ServerCommand, _: &std::path::Path| {
        Ok(Transport::Streams {
            reader: Box::new(stdout_r.try_clone()?),
            writer: Box::new(stdin_w.try_clone()?),
            stderr: None,
        })
    };
    let (tx, rx) = async_channel::unbounded();
    let options = StartOptions {
        name: "raw".into(),
        root: PathBuf::from("/ws"),
        initialization_options: None,
    };
    let server =
        LanguageServer::start(ServerId(8), &fake_command(&[]), options, &launcher, tx).unwrap();
    (server, rx)
}

/// The connection survives `junk` before every message: initialize and a later request are
/// both answered.
fn survives(junk: Vec<u8>) {
    let (server, rx) = start_with_raw_junk(junk);
    initialized(&rx);
    let request = server.request::<DocumentText>(json!({"uri": "file:///x"}));
    let text = block_on(async {
        futures::select_biased! {
            r = futures::FutureExt::fuse(request) => Some(r),
            () = futures::FutureExt::fuse(async_io_sleep()) => None,
        }
    });
    assert_eq!(text.expect("answered").unwrap().as_deref(), Some("alive"));
}

async fn async_io_sleep() {
    let (tx, rx) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(10));
        let _ = tx.send(());
    });
    let _ = rx.await;
}

#[test]
fn raw_junk_bytes_between_messages_are_skipped() {
    survives(b"server banner: listening on stdout\r\nanother line\r\n".to_vec());
}

#[test]
fn a_bad_content_length_is_skipped() {
    survives(b"Content-Length: banana\r\n\r\nContent-Length: -5\r\n\r\n".to_vec());
}

#[test]
fn a_huge_content_length_is_skipped_without_allocating_it() {
    survives(b"Content-Length: 9223372036854775807\r\n\r\n".to_vec());
    survives(b"Content-Length: 4294967296\r\n\r\nnot a body".to_vec());
}

#[test]
fn a_body_that_is_not_json_rpc_is_skipped() {
    survives(b"Content-Length: 9\r\n\r\nnot json!".to_vec());
    survives(b"Content-Length: 14\r\n\r\n{\"jsonrpc\":\"2\"}".to_vec());
    survives(b"Content-Length: 2\r\n\r\n[]".to_vec());
}

/// A server's error reply with JSON escapes in its message resolves the request at once
/// (it was dropped as undecodable, and the request waited out its timeout).
#[test]
fn an_error_reply_with_escapes_resolves_the_request() {
    use nv_fake_lsp::{read_message, write_message};
    let (stdin_r, stdin_w) = std::io::pipe().unwrap();
    let (stdout_r, mut stdout_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut input = std::io::BufReader::new(stdin_r);
        while let Ok(Some(msg)) = read_message(&mut input) {
            let id = msg.get("id").cloned();
            let reply = match msg["method"].as_str() {
                Some("initialize") => {
                    json!({"jsonrpc": "2.0", "id": id, "result": {"capabilities": {}}})
                }
                Some("fake/documentText") => json!({"jsonrpc": "2.0", "id": id, "error": {
                    "code": -32603, "message": "bad \"x\"\nC:\\dir\\f.rs \u{e9}"}}),
                _ => continue,
            };
            write_message(&mut stdout_w, &reply).unwrap();
        }
    });
    let launcher = move |_: &nv_lsp::ServerCommand, _: &std::path::Path| {
        Ok(Transport::Streams {
            reader: Box::new(stdout_r.try_clone()?),
            writer: Box::new(stdin_w.try_clone()?),
            stderr: None,
        })
    };
    let (tx, rx) = async_channel::unbounded();
    let options = StartOptions {
        name: "escapes".into(),
        root: PathBuf::from("/ws"),
        initialization_options: None,
    };
    let server =
        LanguageServer::start(ServerId(9), &fake_command(&[]), options, &launcher, tx).unwrap();
    initialized(&rx);
    let request = server.request::<DocumentText>(json!({"uri": "file:///x"}));
    let answer = block_on(async {
        futures::select_biased! {
            r = futures::FutureExt::fuse(request) => Some(r),
            () = futures::FutureExt::fuse(async_io_sleep()) => None,
        }
    });
    let err = answer.expect("answered, not timed out").unwrap_err();
    // The message as the server wrote it, escapes decoded.
    assert_eq!(err.to_string(), "bad \"x\"\nC:\\dir\\f.rs \u{e9}");
}

#[test]
fn a_panic_in_the_connection_still_reports_exited() {
    struct Panics;
    impl std::io::Read for Panics {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("reader blew up");
        }
    }
    let launcher = |_: &nv_lsp::ServerCommand, _: &std::path::Path| {
        Ok(Transport::Streams {
            reader: Box::new(Panics),
            writer: Box::new(std::io::sink()),
            stderr: None,
        })
    };
    let (tx, rx) = async_channel::unbounded();
    let options = StartOptions {
        name: "panics".into(),
        root: PathBuf::from("/ws"),
        initialization_options: None,
    };
    let _server =
        LanguageServer::start(ServerId(9), &fake_command(&[]), options, &launcher, tx).unwrap();
    let ServerEvent::Exited(info) = wait_for(&rx, "exit", |e| matches!(e, ServerEvent::Exited(_)))
    else {
        unreachable!()
    };
    // The panic reached the loop's thread (the blocking pool hands it to whoever awaits the
    // read), and the guard turned it into this report: without it the thread would die
    // silently and no `Exited` would come.
    assert_eq!(
        info.error.as_deref(),
        Some("the language server connection panicked")
    );
}

/// The spec forbids advertising what the client refuses: no resource operations, no change
/// annotations, no line-ending normalisation.
#[test]
fn the_client_does_not_advertise_what_it_refuses() {
    let caps = nv_lsp::client::client_capabilities_json();
    let edit = &caps["workspace"]["workspaceEdit"];
    assert!(edit["documentChanges"] == json!(true));
    // Edits are not rolled back when a later one fails: "abort", not a transaction.
    assert_eq!(edit["failureHandling"], json!("abort"));
    for key in [
        "resourceOperations",
        "changeAnnotationSupport",
        "normalizesLineEndings",
    ] {
        assert!(edit.get(key).is_none(), "{key} is advertised: {edit}");
    }
    assert!(
        caps["textDocument"]["rename"]
            .get("honorsChangeAnnotations")
            .is_none()
    );
    assert!(
        caps["textDocument"]["codeAction"]
            .get("honorsChangeAnnotations")
            .is_none()
    );
}

fn hover_params() -> lsp::HoverParams {
    lsp::HoverParams {
        text_document_position_params: lsp::TextDocumentPositionParams::new(
            lsp::TextDocumentIdentifier::new(uri()),
            lsp::Position::new(0, 1),
        ),
        work_done_progress_params: Default::default(),
    }
}

/// The ids the fake saw delayed and cancelled, from its log.
fn id_in_log(server: &LanguageServer, prefix: &str) -> Option<String> {
    server
        .log()
        .iter()
        .find_map(|l| l.strip_prefix(prefix).map(str::to_string))
}

fn log_has(server: &LanguageServer, prefix: &str) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(id) = id_in_log(server, prefix) {
            return id;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no {prefix:?} in {:?}",
            server.log()
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_request_that_goes_unanswered_times_out_and_the_server_is_told_to_cancel_it() {
    let (server, rx) = start(&["--delay", "textDocument/hover", "800"]);
    initialized(&rx);
    open(&server, "word\n");
    // Other requests first, so the id is not 1 by luck.
    for _ in 0..3 {
        block_on(server.request::<DocumentText>(json!({"uri": uri()}))).unwrap();
    }
    let started = std::time::Instant::now();
    let err = block_on(server.request_within::<request::HoverRequest>(
        hover_params(),
        std::time::Duration::from_millis(100),
    ))
    .unwrap_err();
    assert_eq!(err, RequestError::TimedOut);
    assert!(started.elapsed() < std::time::Duration::from_millis(700));
    let delayed = log_has(&server, "delayed textDocument/hover ");
    let cancelled = log_has(&server, "cancelled ");
    assert_eq!(delayed, cancelled, "the cancel names the request");
}

#[test]
fn dropping_a_request_cancels_it() {
    let (server, rx) = start(&["--delay", "textDocument/hover", "400"]);
    initialized(&rx);
    open(&server, "word\n");
    block_on(server.request::<DocumentText>(json!({"uri": uri()}))).unwrap();
    let pending = server.request::<request::HoverRequest>(hover_params());
    let kept = server.request::<request::HoverRequest>(hover_params());
    drop(pending);
    let delayed = log_has(&server, "delayed textDocument/hover ");
    let cancelled = log_has(&server, "cancelled ");
    assert_eq!(delayed, cancelled);
    // The other one is answered.
    assert!(block_on(kept).is_ok());
    // And a request after the dropped one still gets its own reply.
    assert!(block_on(server.request::<DocumentText>(json!({"uri": uri()}))).is_ok());
}

/// A server that answers at once can reply before the send has even returned.
#[test]
fn replies_that_beat_the_first_poll_are_not_lost() {
    for _ in 0..100 {
        let (server, rx) = start(&[]);
        initialized(&rx);
        open(&server, "word\n");
        let futs: Vec<_> = (0..20)
            .map(|_| server.request::<DocumentText>(json!({"uri": uri()})))
            .collect();
        for f in futs {
            assert_eq!(block_on(f).unwrap().as_deref(), Some("word\n"));
        }
    }
}

/// A process that closes its output and stays alive is killed after the stop timeout, and
/// the end of the connection is reported (`reap` locked the child twice and hung).
#[test]
fn a_server_that_closes_stdout_but_stays_alive_is_killed_and_reported() {
    use std::process::{Command, Stdio};
    let launcher = |_: &nv_lsp::ServerCommand, _: &std::path::Path| {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exec 1>&-; sleep 60"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        nv_process::spawn(&mut cmd).map(Transport::Process)
    };
    let (tx, rx) = async_channel::unbounded();
    let options = StartOptions {
        name: "lingering".into(),
        root: PathBuf::from("/ws"),
        initialization_options: None,
    };
    let started = std::time::Instant::now();
    let _server =
        LanguageServer::start(ServerId(3), &fake_command(&[]), options, &launcher, tx).unwrap();
    let ServerEvent::Exited(info) =
        wait_for(&rx, "exited", |e| matches!(e, ServerEvent::Exited(_)))
    else {
        unreachable!()
    };
    assert!(!info.requested);
    // Killed by the reaper, not exited by itself: no exit code.
    assert_eq!(info.code, None);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}

/// Whether process `pid` exists (a zombie counts).
fn alive(pid: u32) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// X2-I5: a server is the leader of its own process group, and the process it started (the
/// `tsserver` behind `typescript-language-server`) goes with it, whether the server is
/// killed (a restart, an idle stop, a failed initialize) or stopped and does not answer.
#[test]
fn what_a_server_started_is_killed_with_it() {
    for stop in [false, true] {
        let dir = std::env::temp_dir().join(format!(
            "nv-lsp-group-{}-{}",
            std::process::id(),
            if stop { "stop" } else { "kill" }
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("child");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pidfile.display());
        let launcher = move |_: &nv_lsp::ServerCommand, _: &std::path::Path| {
            nv_lsp::Launcher::launch(
                &nv_lsp::ProcessLauncher,
                &nv_lsp::ServerCommand {
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), script.clone()],
                },
                &PathBuf::from("/"),
            )
        };
        let (tx, rx) = async_channel::unbounded();
        let options = StartOptions {
            name: "forking".into(),
            root: PathBuf::from("/ws"),
            initialization_options: None,
        };
        let server =
            LanguageServer::start(ServerId(4), &fake_command(&[]), options, &launcher, tx).unwrap();
        let child = loop {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok())
            {
                break pid;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(alive(child));
        // The server never answers, so a stop takes the timeouts and ends in the kill.
        if stop {
            server.stop();
        } else {
            server.kill();
        }
        wait_for(&rx, "exited", |e| matches!(e, ServerEvent::Exited(_)));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while alive(child) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let survived = alive(child);
        if survived {
            // Not left behind by the failing test.
            let _ = std::process::Command::new("/bin/kill")
                .arg(child.to_string())
                .status();
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            !survived,
            "the server's child outlived it ({})",
            if stop { "stop" } else { "kill" }
        );
    }
}

fn registered(rx: &common::Events) {
    wait_for(rx, "a registration", |e| {
        matches!(e, ServerEvent::RegistrationsChanged)
    });
}

#[test]
fn the_client_answers_register_capability_with_null_and_remembers_it() {
    let (server, rx) = start(&["--register-watch", "**/*.rs"]);
    initialized(&rx);
    registered(&rx);
    // The fake logs once its request was answered (with a result, not an error).
    log_has(&server, "registration answered");
    let watchers = server.registrations().watchers().len();
    assert_eq!(watchers, 1);
    let u = uri();
    server.with_registrations(|r| assert!(!r.has("textDocument/declaration", &u, "fake")));
}

fn execute(server: &LanguageServer, command: &str, arguments: serde_json::Value) {
    block_on(
        server.request::<request::ExecuteCommand>(lsp::ExecuteCommandParams {
            command: command.into(),
            arguments: arguments.as_array().cloned().unwrap_or_default(),
            work_done_progress_params: Default::default(),
        }),
    )
    .expect("the fake runs it");
}

#[test]
fn unregister_capability_forgets_it() {
    let (server, rx) = start(&[]);
    initialized(&rx);
    let u = uri();
    execute(
        &server,
        "fake.register",
        json!(["d1", "textDocument/declaration", {"documentSelector": [{"language": "fake"}]}]),
    );
    registered(&rx);
    assert!(server.has_registration("textDocument/declaration", &u, "fake"));
    assert!(!server.has_registration("textDocument/declaration", &u, "rust"));
    execute(
        &server,
        "fake.unregister",
        json!(["d1", "textDocument/declaration"]),
    );
    registered(&rx);
    assert!(!server.has_registration("textDocument/declaration", &u, "fake"));
    assert!(server.registrations().is_empty());
}

#[test]
fn registrations_are_freed_when_the_server_stops() {
    let (server, rx) = start(&["--register-watch", "**/*.rs"]);
    initialized(&rx);
    registered(&rx);
    assert_eq!(server.registrations().len(), 1);
    server.stop();
    assert!(server.registrations().is_empty());
}

#[test]
fn capabilities_advertise_didchangewatchedfiles() {
    let caps = nv_lsp::client::client_capabilities_json();
    assert_eq!(
        caps["workspace"]["didChangeWatchedFiles"],
        json!({"dynamicRegistration": true, "relativePatternSupport": true})
    );
    assert_eq!(
        caps["textDocument"]["declaration"]["dynamicRegistration"],
        true
    );
    assert_eq!(
        caps["textDocument"]["typeDefinition"]["dynamicRegistration"],
        true
    );
}

#[test]
fn capabilities_advertise_inlay_hints() {
    let caps = nv_lsp::client::client_capabilities_json();
    // The bundle's languageclient: dynamic registration, and the properties a server may
    // fill in by `inlayHint/resolve`; `workspace/inlayHint/refresh` is answered.
    assert_eq!(
        caps["textDocument"]["inlayHint"],
        json!({"dynamicRegistration": true, "resolveSupport": {"properties": [
            "tooltip", "textEdits", "label.tooltip", "label.location", "label.command"
        ]}})
    );
    assert_eq!(
        caps["workspace"]["inlayHint"],
        json!({"refreshSupport": true})
    );
}

#[test]
fn capabilities_advertise_code_lens_and_document_links() {
    let caps = nv_lsp::client::client_capabilities_json();
    assert_eq!(
        caps["textDocument"]["codeLens"],
        json!({"dynamicRegistration": true, "resolveSupport": {"properties": ["command"]}})
    );
    assert_eq!(
        caps["textDocument"]["documentLink"],
        json!({"dynamicRegistration": true, "tooltipSupport": true})
    );
    assert_eq!(
        caps["workspace"]["codeLens"],
        json!({"refreshSupport": true})
    );
}

#[test]
fn capabilities_advertise_folding_selection_and_on_type() {
    let caps = nv_lsp::client::client_capabilities_json();
    assert_eq!(
        caps["textDocument"]["foldingRange"],
        json!({
            "dynamicRegistration": true,
            "rangeLimit": 5000,
            "lineFoldingOnly": true,
            "foldingRangeKind": {"valueSet": ["comment", "imports", "region"]},
            "foldingRange": {"collapsedText": false}
        })
    );
    assert_eq!(
        caps["textDocument"]["selectionRange"],
        json!({"dynamicRegistration": true})
    );
    assert_eq!(
        caps["textDocument"]["onTypeFormatting"],
        json!({"dynamicRegistration": true})
    );
    assert_eq!(
        caps["workspace"]["foldingRange"],
        json!({"refreshSupport": true})
    );
}

#[test]
fn log_since_returns_each_line_once_with_its_level() {
    let (server, rx) = start(&["--stderr", "boot message"]);
    initialized(&rx);
    execute(
        &server,
        "fake.register",
        json!(["x", "textDocument/rename", {}]),
    );
    log_has(&server, "registration answered");
    let (cursor, lines) = server.log_since(0);
    assert!(
        lines
            .iter()
            .any(|l| l.text == "boot message" && l.level.is_none())
    );
    assert!(lines.iter().any(|l| l.level == Some(lsp::MessageType::LOG)));
    let (again, none) = server.log_since(cursor);
    assert_eq!(again, cursor);
    assert!(none.is_empty());
}
