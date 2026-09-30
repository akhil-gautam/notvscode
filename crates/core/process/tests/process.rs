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
        Duration::from_millis(500),
    )
    .expect_err("times out");
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    // The pipes closed with the group, so this did not wait for the sleeps.
    assert!(started.elapsed() < Duration::from_secs(10));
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
