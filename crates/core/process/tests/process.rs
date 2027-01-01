#![cfg(unix)]
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn sh(script: &str) -> Command {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(script);
    c
}

/// Whether process `pid` exists (a zombie counts).
fn alive(pid: u32) -> bool {
    Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// The pid a script wrote to `file`, once it is there.
fn pid_in(file: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(pid) = fs::read_to_string(file)
            .ok()
            .and_then(|t| t.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no pid in {}", file.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wait (bounded) for `pid` to be gone.
fn gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn killing_a_child_kills_its_whole_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let mut cmd = sh(&format!(
        "sleep 30 & echo $! > '{}'; sleep 30; true",
        file.display()
    ));
    cmd.stdout(Stdio::piped());
    let mut child = nv_process::spawn(&mut cmd).expect("spawn");
    let grandchild = pid_in(&file);
    let started = Instant::now();
    child.kill_and_wait();
    assert!(gone(grandchild), "the background sleep was killed too");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn dropping_a_running_child_kills_its_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let child = nv_process::spawn(&mut sh(&format!(
        "sleep 30 & echo $! > '{}'; sleep 30; true",
        file.display()
    )))
    .expect("spawn");
    let grandchild = pid_in(&file);
    let leader = child.id();
    drop(child);
    assert!(gone(grandchild) && gone(leader));
}

#[test]
fn what_a_finished_child_left_behind_is_killed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let mut child = nv_process::spawn(
        sh(&format!("sleep 30 & echo $! > '{}'", file.display())).stdout(Stdio::null()),
    )
    .expect("spawn");
    let grandchild = pid_in(&file);
    assert!(child.wait().expect("wait").success());
    assert!(gone(grandchild));
}

#[test]
fn a_timed_out_command_and_its_children_are_killed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("pid");
    let started = Instant::now();
    let err = nv_process::output(
        sh(&format!(
            "sleep 30 & echo $! > '{}'; sleep 30; true",
            file.display()
        )),
        // Long enough for `sh` to start and write the pid under load.
        Duration::from_secs(5),
    )
    .expect_err("times out");
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    // The pipes closed with the group, so this did not wait for the sleeps.
    assert!(started.elapsed() < Duration::from_secs(25));
    assert!(gone(pid_in(&file)));
}

#[test]
fn output_collects_status_stdout_and_stderr() {
    let out = nv_process::output(
        sh("echo out; echo err >&2; exit 4"),
        Duration::from_secs(60),
    )
    .expect("ran");
    assert_eq!(
        (out.status.code(), &out.stdout[..], &out.stderr[..]),
        (Some(4), &b"out\n"[..], &b"err\n"[..])
    );
}

#[test]
fn a_child_leads_its_own_session_and_group() {
    let out =
        nv_process::output(sh("ps -o pid=,pgid= -p $$"), Duration::from_secs(60)).expect("ran");
    let fields: Vec<u32> = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|f| f.parse().ok())
        .collect();
    assert_eq!(fields.len(), 2, "{fields:?}");
    assert_eq!(fields[0], fields[1], "the shell leads its group");
}

/// The members of process group `pgid` (`pgrep -g`).
fn members(pgid: u32) -> Vec<String> {
    let out = Command::new("/usr/bin/pgrep")
        .args(["-g", &pgid.to_string()])
        .output()
        .expect("pgrep");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_group_killed_while_it_forks_leaves_nothing_behind() {
    // A process the shell forks while the group's signal is delivered can miss it (macOS
    // does not retry the fork); it would hold the pipes for the whole `sleep`.
    let mut escaped = Vec::new();
    for trial in 0..10 {
        let mut cmd = sh("i=0; while [ $i -lt 200 ]; do sleep 30 & i=$((i+1)); done; sleep 30");
        cmd.stdout(Stdio::null());
        let mut child = nv_process::spawn(&mut cmd).expect("spawn");
        let pgid = child.id();
        std::thread::sleep(Duration::from_millis(20 + trial * 5));
        child.kill();
        let deadline = Instant::now() + Duration::from_secs(2);
        let left = loop {
            let left = members(pgid);
            if left.is_empty() || Instant::now() >= deadline {
                break left;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !left.is_empty() {
            // Clean up before failing.
            let _ = Command::new("/bin/kill")
                .args(["-9", "--", &format!("-{pgid}")])
                .status();
            escaped.extend(left);
        }
    }
    assert!(escaped.is_empty(), "outlived the kill: {escaped:?}");
}

/// X2-I3/I4: the input is written to the command's stdin, which is then closed.
#[test]
fn output_with_input_feeds_stdin() {
    let out = nv_process::output_with_input(
        Command::new("/bin/cat"),
        Some(b"a message\nover two lines\n"),
        Duration::from_secs(60),
    )
    .expect("ran");
    assert!(out.status.success());
    assert_eq!(out.stdout, b"a message\nover two lines\n");
}

/// X2-I4: something that left the command's group but kept its output open (a hook's
/// daemon that started its own session) does not hold the call until its deadline: the
/// output stops being read a moment after the command exits.
#[test]
fn a_daemon_that_keeps_the_output_open_does_not_hold_the_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ready = dir.path().join("ready");
    let started = Instant::now();
    // The command waits until the daemon has left its group, or the group kill at the
    // command's exit would take the daemon with it.
    let out = nv_process::output(
        sh(&format!(
            "perl -MPOSIX -e 'POSIX::setsid(); open F, q(>{0}); close F; exec q(sleep), q(20)' & \
             while [ ! -e '{0}' ]; do sleep 0.05; done; echo done",
            ready.display()
        )),
        Duration::from_secs(30),
    )
    .expect("ran");
    assert!(out.status.success());
    assert_eq!(out.stdout, b"done\n");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
}

/// A command that times out is asked to stop first (SIGTERM, then a grace, then SIGKILL), so
/// git can remove `index.lock` (a commit hook that runs too long).
#[test]
fn a_timed_out_command_is_asked_to_stop_and_removes_its_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("index.lock");
    let script = format!(
        "trap 'rm -f {lock}; exit 143' TERM; touch {lock}; sleep 30 & wait",
        lock = lock.display()
    );
    let err = nv_process::output(sh(&script), Duration::from_millis(500)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    assert!(!lock.exists(), "the lock file was left behind");
}

#[test]
fn public_output_cap_bounds_memory_and_never_truncates_silently() {
    // The cap is sized so large real git logs and diffs are not broken.
    const {
        assert!(nv_process::MAX_OUTPUT_BYTES >= 64 * 1024 * 1024);
    }
    // 16 MiB of harmless spaces from printf is well under the cap and arrives whole.
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg("printf '%16777216s'");
    let out = nv_process::output(cmd, Duration::from_secs(30)).expect("16 MiB is fine");
    assert!(out.status.success());
    assert_eq!(out.stdout.len(), 16 * 1024 * 1024);

    // Far past MAX_OUTPUT_BYTES (4 x 100 MB = 400 MB via builtin printf): error, never Ok.
    let mut script = String::new();
    for _ in 0..4 {
        script.push_str("printf '%100000000s'; ");
    }
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(&script);
    let err = nv_process::output(cmd, Duration::from_secs(60)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{err}");
    assert!(err.to_string().contains("capture limit"), "{err}");
}
