#![cfg(unix)]
use std::{
    fs,
    io::ErrorKind,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use nv_process::{CancelToken, StreamEnd, output_streaming, output_streaming_capped};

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

/// Whether `pid` is gone, allowing the moment it takes to be reaped (a zombie still answers
/// signal 0).
fn gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        // SAFETY: signal 0 only checks for existence.
        let rc = unsafe { libc::kill(pid, 0) };
        if rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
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

/// Cancelling asks the process to stop (SIGTERM, as VS Code's `ChildProcess.kill()`), so git can
/// remove its lock files; a SIGKILL would leave `index.lock` behind.
#[test]
fn cancel_lets_the_command_clean_up_its_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("index.lock");
    let pidfile = dir.path().join("pid");
    let script = format!(
        "trap 'rm -f {lock}; exit 143' TERM; touch {lock}; sleep 30 & echo $! > {pid}; wait",
        lock = lock.display(),
        pid = pidfile.display()
    );
    let token = CancelToken::new();
    let t = token.clone();
    let lock_seen = lock.clone();
    thread::spawn(move || {
        // Cancel once the script has taken its lock.
        while !lock_seen.exists() {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(100));
        t.cancel();
    });
    let r = output_streaming(sh(&script), None, LONG, &token, &mut |_| {}).unwrap();
    assert!(matches!(r.end, StreamEnd::Cancelled), "{:?}", r.end);
    assert!(!lock.exists(), "the lock file was left behind");
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn a_command_that_ignores_the_request_is_killed_after_the_grace() {
    let token = CancelToken::new();
    let t = token.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        t.cancel();
    });
    let start = Instant::now();
    let r = output_streaming(
        sh("trap '' TERM; while :; do sleep 1; done"),
        None,
        LONG,
        &token,
        &mut |_| {},
    )
    .unwrap();
    assert!(matches!(r.end, StreamEnd::Cancelled));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_huge_timeout_does_not_panic() {
    let r = output_streaming(
        sh("echo hi"),
        None,
        Duration::MAX,
        &CancelToken::new(),
        &mut |_| {},
    )
    .unwrap();
    assert!(matches!(r.end, StreamEnd::Exited(_)));
}

#[test]
fn a_long_unterminated_piece_is_never_cut_inside_a_character() {
    // 2 bytes per character, so a cut at any fixed size can land inside one.
    let mut pieces = Vec::new();
    output_streaming(
        sh("printf a >&2; i=0; while [ $i -lt 40000 ]; do printf '\\303\\251' >&2; i=$((i+1)); done"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |p| pieces.push(p.to_string()),
    )
    .unwrap();
    let all: String = pieces.concat();
    assert!(
        pieces.len() > 1,
        "the piece was long enough to be flushed early"
    );
    assert!(!all.contains('\u{fffd}'));
    assert_eq!(all.chars().count(), 40001);
}

#[test]
fn captures_are_bounded_and_keep_what_classification_needs() {
    let mut seen = 0usize;
    let r = output_streaming_capped(
        sh("i=0; while [ $i -lt 3000 ]; do echo \"out line $i\"; echo \"err line $i\" >&2; i=$((i+1)); done; echo 'fatal: the end' >&2"),
        None,
        LONG,
        &CancelToken::new(),
        2000,
        &mut |p| seen += p.len(),
    )
    .unwrap();
    assert!(r.truncated);
    assert!(r.stdout.len() <= 2000 && r.stderr.len() <= 2000 + 64);
    let err = String::from_utf8_lossy(&r.stderr);
    assert!(err.starts_with("err line 0"), "{err}");
    assert!(err.trim_end().ends_with("fatal: the end"), "{err}");
    assert!(String::from_utf8_lossy(&r.stdout).starts_with("out line 0"));
    // The callback still saw all of stderr.
    assert!(seen > 30_000);
    // Under the bound nothing is cut.
    let r = output_streaming(
        sh("echo a; echo b >&2"),
        None,
        LONG,
        &CancelToken::new(),
        &mut |_| {},
    )
    .unwrap();
    assert!(!r.truncated);
}

/// FW-7 (C1 N-2): the pipes are read while a cancelled command cleans up, so one that writes
/// more than the pipe and the queue hold on its way out still finishes before the grace ends
/// (and is not killed half way, which would leave a git lock behind).
#[test]
fn the_pipes_are_drained_while_a_cancelled_command_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("cleaned");
    let pidfile = dir.path().join("pid");
    let script = format!(
        "trap 'head -c 700000 /dev/zero | tr \"\\0\" x >&2; touch {mark}; exit 0' TERM; \
         sleep 30 & echo $! > {pid}; wait",
        mark = mark.display(),
        pid = pidfile.display()
    );
    let token = CancelToken::new();
    let t = token.clone();
    let started = pidfile.clone();
    thread::spawn(move || {
        // Cancel once the script waits.
        while !started.exists() {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(100));
        t.cancel();
    });
    let r = output_streaming(sh(&script), None, LONG, &token, &mut |_| {}).unwrap();
    assert!(matches!(r.end, StreamEnd::Cancelled), "{:?}", r.end);
    assert!(mark.exists(), "killed before it finished cleaning up");
}
