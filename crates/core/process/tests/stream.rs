#![cfg(unix)]
use std::{
    fs,
    io::ErrorKind,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use nv_process::{CancelToken, StreamEnd, output_streaming};

fn sh(script: &str) -> Command {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(script);
    c
}

const LONG: Duration = Duration::from_secs(30);

fn pid_in(file: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(pid) = fs::read_to_string(file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no pid in {file:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn gone(pid: i32) -> bool {
    // SAFETY: signal 0 only checks for existence.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[test]
fn stdout_stderr_and_the_exit_status_are_collected() {
    let mut pieces = Vec::new();
    let r = output_streaming(
        sh("echo out; echo err >&2; exit 3"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |p| pieces.push(p.to_string()),
    )
    .unwrap();
    match r.end {
        StreamEnd::Exited(s) => assert_eq!(s.code(), Some(3)),
        other => panic!("{other:?}"),
    }
    assert_eq!(r.stdout, b"out\n");
    assert_eq!(r.stderr, b"err\n");
    assert_eq!(pieces, ["err"]);
}

#[test]
fn stderr_arrives_while_the_command_runs() {
    let start = Instant::now();
    let mut times = Vec::new();
    output_streaming(
        sh("echo first >&2; sleep 1; echo second >&2"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |_| times.push(start.elapsed()),
    )
    .unwrap();
    assert_eq!(times.len(), 2);
    assert!(times[0] < Duration::from_millis(600), "{:?}", times[0]);
    assert!(times[1] > Duration::from_millis(800), "{:?}", times[1]);
}

#[test]
fn carriage_returns_split_progress_updates() {
    let mut pieces = Vec::new();
    output_streaming(
        sh("printf 'Receiving objects:  10%%\\rReceiving objects:  20%%\\rdone' >&2"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |p| pieces.push(p.to_string()),
    )
    .unwrap();
    assert_eq!(
        pieces,
        ["Receiving objects:  10%", "Receiving objects:  20%", "done"]
    );
}

#[test]
fn a_crlf_is_one_terminator() {
    let mut pieces = Vec::new();
    output_streaming(
        sh("printf 'a\\r\\nb\\r\\n' >&2"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |p| pieces.push(p.to_string()),
    )
    .unwrap();
    assert_eq!(pieces, ["a", "b"]);
}

#[test]
fn cancel_kills_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("pid");
    let token = CancelToken::new();
    let t = token.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        t.cancel();
    });
    let start = Instant::now();
    let r = output_streaming(
        sh(&format!("sleep 30 & echo $! > {}; wait", pidfile.display())),
        None,
        LONG,
        &token,
        &mut |_| {},
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(matches!(r.end, StreamEnd::Cancelled), "{:?}", r.end);
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn the_deadline_kills_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let pidfile = dir.path().join("pid");
    let start = Instant::now();
    let r = output_streaming(
        sh(&format!("sleep 30 & echo $! > {}; wait", pidfile.display())),
        None,
        Duration::from_millis(300),
        &CancelToken::new(),
        &mut |_| {},
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(matches!(r.end, StreamEnd::TimedOut), "{:?}", r.end);
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn a_token_set_before_the_call_returns_cancelled_at_once() {
    let token = CancelToken::new();
    token.cancel();
    let mut called = false;
    let start = Instant::now();
    let r = output_streaming(sh("echo x >&2; sleep 30"), None, LONG, &token, &mut |_| {
        called = true
    })
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(matches!(r.end, StreamEnd::Cancelled), "{:?}", r.end);
    assert!(!called);
}

#[test]
fn input_is_written_to_stdin() {
    let r = output_streaming(
        Command::new("cat"),
        Some(b"hi"),
        LONG,
        &CancelToken::new(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(r.stdout, b"hi");
}

#[test]
fn a_flood_of_stderr_is_streamed_without_loss() {
    let mut bytes = 0usize;
    let r = output_streaming(
        sh("i=0; while [ $i -lt 20000 ]; do echo 0123456789012345678901234567890123456789 >&2; i=$((i+1)); done"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |p| bytes += p.len(),
    )
    .unwrap();
    assert!(matches!(r.end, StreamEnd::Exited(_)));
    assert_eq!(bytes, 20000 * 40);
}

#[test]
fn a_missing_program_is_an_io_error() {
    let e = output_streaming(
        Command::new("/nonexistent/prog"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |_| {},
    )
    .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
}
