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

/// Kills a test's child on drop, panic or not: a test that fails before its own cleanup would
/// otherwise leave a child that ignores EOF running (the peer's delayed kill dies with the
/// test process). Its process group goes (it leads one), and so do pids a script recorded.
struct Cleanup {
    groups: Vec<u32>,
    pids: Vec<u32>,
}

impl Cleanup {
    /// For the child behind `peer`.
    fn of(peer: &Peer) -> Cleanup {
        Cleanup {
            groups: peer.pid().into_iter().collect(),
            pids: Vec::new(),
        }
    }

    /// Also `pid`, which the child started.
    fn also(&mut self, pid: u32) {
        self.pids.push(pid);
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let targets = self
            .groups
            .iter()
            .map(|g| format!("-{g}"))
            .chain(self.pids.iter().map(u32::to_string));
        for target in targets {
            let _ = Command::new("kill")
                .args(["-KILL", "--", &target])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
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
    let _cleanup = Cleanup::of(&peer);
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
    let _cleanup = Cleanup::of(&peer);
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
    let _cleanup = Cleanup::of(&peer);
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

/// Whether process `pid` exists (a zombie counts).
fn alive(pid: u32) -> bool {
    Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// Wait (bounded) for `pid` to be gone.
fn gone(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while alive(pid) {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// The pid a script wrote to `file`, once it is there.
fn pid_in(file: &std::path::Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no pid in {}", file.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dropping_the_peer_stops_the_child() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(Command::new("cat")).unwrap();
    let _cleanup = Cleanup::of(&peer);
    let pid = peer.pid().expect("pid");
    drop(peer);
    drop(rx);
    assert!(
        gone(pid, Duration::from_secs(5)),
        "cat got EOF on stdin and was reaped"
    );
}

#[test]
fn dropping_the_peer_kills_a_child_that_ignores_eof() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("sleep 30; true")).unwrap();
    let _cleanup = Cleanup::of(&peer);
    let pid = peer.pid().expect("pid");
    drop(peer);
    drop(rx);
    assert!(gone(pid, Duration::from_secs(10)), "killed after the grace");
}

/// X2-I1: an app that quits drops its windows (and with them the peers' owners, which only
/// schedule the stop 2 s ahead) and exits at once. `stop_all` finishes every peer's stop, owned
/// or not, within the grace it is given.
#[test]
fn stop_all_ends_the_children_of_peers_already_dropped() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("trap '' HUP; sleep 30; true")).unwrap();
    let _cleanup = Cleanup::of(&peer);
    let pid = peer.pid().expect("pid");
    drop(peer);
    drop(rx);
    let started = Instant::now();
    nv_jsonrpc::stop_all(Duration::from_millis(300));
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "one grace, not the peer's own 2 s: {:?}",
        started.elapsed()
    );
    assert!(
        gone(pid, Duration::from_millis(500)),
        "killed when it returned"
    );
}

/// The same for a peer still owned: it is told to exit and gets the grace, and a child that
/// exits on EOF is not killed.
#[test]
fn stop_all_lets_a_polite_child_exit_and_kills_the_rest_together() {
    let _serial = serial();
    let (polite, _rx1) = Peer::spawn(Command::new("cat")).unwrap();
    let (stubborn, _rx2) = Peer::spawn(sh("trap '' HUP; sleep 30; true")).unwrap();
    let (c1, c2) = (Cleanup::of(&polite), Cleanup::of(&stubborn));
    let (p1, p2) = (polite.pid().unwrap(), stubborn.pid().unwrap());
    let started = Instant::now();
    nv_jsonrpc::stop_all(Duration::from_millis(400));
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "one shared grace"
    );
    assert!(gone(p1, Duration::from_millis(500)));
    assert!(gone(p2, Duration::from_millis(500)));
    drop((c1, c2));
}

#[test]
fn kill_stops_what_the_child_started() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pid");
    let (peer, rx) = Peer::spawn(sh(&format!(
        "sleep 30 & echo $! > '{}'; sleep 30; true",
        file.display()
    )))
    .unwrap();
    let mut cleanup = Cleanup::of(&peer);
    let grandchild = pid_in(&file);
    cleanup.also(grandchild);
    let start = Instant::now();
    peer.kill();
    let info = closed(&rx);
    assert_eq!(info.exit.unwrap().signal, Some(9));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert!(gone(grandchild, Duration::from_secs(5)));
}

#[test]
fn shutdown_kills_what_a_child_that_ignores_eof_started() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("sleep 30; true")).unwrap();
    let _cleanup = Cleanup::of(&peer);
    let start = Instant::now();
    peer.shutdown();
    let info = closed(&rx);
    assert_eq!(info.exit.expect("exit").signal, Some(9));
    assert!(
        start.elapsed() < Duration::from_secs(8),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_line_over_the_cap_is_dropped_and_the_next_one_read() {
    let _serial = serial();
    // 65 MiB without a newline, then a real message.
    let (peer, rx) = Peer::spawn(sh(
        r#"head -c 68157440 /dev/zero | tr '\0' x; echo; printf '%s\n' '{"jsonrpc":"2.0","method":"after","params":{}}'"#,
    ))
    .unwrap();
    let mut methods = Vec::new();
    let info = loop {
        match rx.recv_blocking().expect("events until Closed") {
            Incoming::Notification { method, .. } => methods.push(method),
            Incoming::Closed(info) => break info,
            _ => {}
        }
    };
    assert_eq!(methods, ["after"]);
    assert_eq!(info.malformed_lines, 1);
    drop(peer);
}

#[test]
fn an_endless_line_is_counted_without_being_kept() {
    let _serial = serial();
    let (peer, rx) = Peer::spawn(sh("yes x | tr -d '\\n'")).unwrap();
    let _cleanup = Cleanup::of(&peer);
    assert_eq!(
        rx.capacity(),
        Some(nv_jsonrpc::EVENTS_CAPACITY),
        "events are bounded"
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    while peer.malformed_lines() == 0 {
        assert!(
            Instant::now() < deadline,
            "the line passed the cap without being dropped"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    peer.kill();
    let info = closed(&rx);
    assert_eq!(info.malformed_lines, 1);
}

#[test]
fn a_blocking_shutdown_has_killed_a_child_that_ignores_eof_when_it_returns() {
    let _serial = serial();
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!(
        "trap '' HUP; sleep 30 & echo $! > '{}'; while :; do sleep 1; done",
        file.display()
    ));
    let (peer, _rx) = Peer::spawn(cmd).expect("spawn");
    let mut cleanup = Cleanup::of(&peer);
    let deadline = Instant::now() + Duration::from_secs(20);
    let background: i32 = loop {
        if let Some(pid) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "the child did not start");
        std::thread::sleep(Duration::from_millis(10));
    };
    cleanup.also(background.cast_unsigned());
    let started = Instant::now();
    peer.shutdown_blocking(Duration::from_millis(200));
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "it waited for the exit"
    );
    // The group was signalled before the call returned: nothing to wait for but the kernel.
    let deadline = Instant::now() + Duration::from_secs(2);
    let alive = || {
        Command::new("kill")
            .args(["-0", &background.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    while alive() {
        assert!(
            Instant::now() < deadline,
            "the child's command outlived the shutdown"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_cleanup_kills_the_group_and_a_recorded_pid_even_when_the_test_panics() {
    let _serial = serial();
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let (peer, _rx) = Peer::spawn(sh(&format!(
        "sleep 30 & echo $! > '{}'; while :; do sleep 1; done",
        file.display()
    )))
    .unwrap();
    let child = peer.pid().expect("pid");
    let started = pid_in(&file);
    let mut cleanup = Cleanup::of(&peer);
    // A pid outside the group, as a daemonised helper would be.
    let mut stray = Command::new("sleep").arg("30").spawn().expect("sleep");
    cleanup.also(stray.id());
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _cleanup = cleanup;
        panic!("an assertion failed before the test's own cleanup");
    }));
    assert!(failed.is_err());
    assert!(gone(child, Duration::from_secs(5)), "the group leader");
    assert!(gone(started, Duration::from_secs(5)), "what it started");
    assert!(stray.wait().is_ok_and(|s| !s.success()), "the recorded pid");
}
