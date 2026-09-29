//! The peer over a real child process (`/bin/sh` scripts), unix only.
#![cfg(unix)]
use futures::executor::block_on;
use nv_jsonrpc::{Incoming, Peer, STDERR_TAIL_BYTES};
use serde_json::{Value, json};
use std::{
    process::Command,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// One child at a time: on macOS a pipe created while another test spawns a child can leak
/// into that child (close-on-exec is set after the pipe exists), which would hold a polite
/// child's stdin open past `shutdown`.
fn serial() -> MutexGuard<'static, ()> {
    static SPAWN: Mutex<()> = Mutex::new(());
    SPAWN.lock().unwrap_or_else(|p| p.into_inner())
}

fn sh(script: &str) -> Command {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(script);
    c
}

fn closed(rx: &async_channel::Receiver<Incoming>) -> nv_jsonrpc::CloseInfo {
    loop {
        match rx.recv_blocking().expect("events until Closed") {
            Incoming::Closed(info) => return info,
            _ => continue,
        }
    }
}

#[test]
fn a_child_speaks_json_rpc_over_its_stdio() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh(
        r#"read line; printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}'"#,
    ))
    .unwrap();
    assert!(peer.pid().is_some());
    assert_eq!(
        block_on(peer.request("initialize", json!({"protocolVersion": 1}))).unwrap(),
        json!({"protocolVersion": 1})
    );
    let info = closed(&rx);
    assert!(info.exit.unwrap().success());
}

#[test]
fn a_crash_reports_the_exit_code_and_stderr() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh(
        "echo 'Error: not logged in. Run `agent login`.' >&2; exit 3",
    ))
    .unwrap();
    let pending = peer.request("initialize", Value::Null);
    let info = closed(&rx);
    assert_eq!(info.exit.unwrap().code, Some(3));
    assert!(info.stderr_tail.contains("not logged in"), "{info:?}");
    assert!(block_on(pending).is_err());
    assert!(peer.stderr_tail().contains("agent login"));
}

#[test]
fn the_stderr_tail_is_bounded_and_starts_at_a_line() {
    let _serial = serial();
    let (_peer, rx) = Peer::spawn(sh(
        r#"i=0; while [ $i -lt 4000 ]; do echo "stderr line $i ................................" >&2; i=$((i+1)); done"#,
    ))
    .unwrap();
    let info = closed(&rx);
    assert!(info.stderr_tail.len() <= STDERR_TAIL_BYTES);
    assert!(info.stderr_tail.len() > STDERR_TAIL_BYTES / 2);
    assert!(
        info.stderr_tail.starts_with("stderr line "),
        "{}",
        &info.stderr_tail[..40]
    );
    assert!(
        info.stderr_tail
            .trim_end()
            .ends_with("stderr line 3999 ................................")
    );
}

#[test]
fn shutdown_closes_stdin_so_a_polite_child_exits() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("cat >/dev/null; exit 0")).unwrap();
    let start = Instant::now();
    peer.shutdown();
    let info = closed(&rx);
    assert!(info.exit.unwrap().success());
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn shutdown_kills_a_child_that_ignores_eof() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("exec sleep 30")).unwrap();
    let start = Instant::now();
    peer.shutdown();
    let info = closed(&rx);
    let exit = info
        .exit
        .expect("killed within the grace period plus the exit wait");
    assert_eq!(exit.signal, Some(9));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn kill_is_immediate() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("exec sleep 30")).unwrap();
    let start = Instant::now();
    peer.kill();
    let info = closed(&rx);
    assert_eq!(info.exit.unwrap().signal, Some(9));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_missing_binary_is_an_error() {
    let _serial = serial();
    let err = Peer::spawn(Command::new("/nonexistent/agent-binary"))
        .err()
        .expect("spawn fails");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}
