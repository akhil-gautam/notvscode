//! A cancelled clone returns `Cancelled`, leaves no process behind and no half-made folder.
//! The "server" is a `uploadpack.packObjectsHook` in this binary's own global git config (only
//! the global config may set it), which records its pid and sleeps. This binary holds ONE test:
//! it writes the process-wide (temp) global config.
mod support;

use nv_process::CancelToken;
use nv_scm::{
    ScmError,
    clone::{CloneOptions, clone},
};
use std::time::{Duration, Instant};
use support::origin_and_repo;

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", pid])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[test]
fn a_cancelled_clone_returns_cancelled_and_kills_the_group() {
    let (bare, _repo) = origin_and_repo();
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("PID");
    let hook = dir.path().join("hook.sh");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\necho $$ > '{}'\nsleep 30\n", pid_file.display()),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let global = std::env::var("GIT_CONFIG_GLOBAL").expect("support::isolate ran");
    std::fs::write(
        &global,
        format!("[uploadpack]\n\tpackObjectsHook = {}\n", hook.display()),
    )
    .unwrap();

    let parent = dir.path().join("into");
    let cancel = CancelToken::new();
    let token = cancel.clone();
    let watched = pid_file.clone();
    let canceller = std::thread::spawn(move || {
        let give_up = Instant::now() + Duration::from_secs(10);
        while !watched.exists() && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(150));
        token.cancel();
    });
    let started = Instant::now();
    let result = clone(
        &CloneOptions {
            url: format!("file://{}", bare.path().display()),
            parent: parent.clone(),
            ..CloneOptions::default()
        },
        &mut nv_scm::Progress {
            cancel,
            on_line: &mut |_| {},
        },
    );
    canceller.join().unwrap();
    assert!(pid_file.exists(), "the server started");
    assert!(
        matches!(result, Err(ScmError::Cancelled { .. })),
        "{result:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );

    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid.trim()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid.trim()), "the server's sleep is still running");
    let leftovers: Vec<_> = std::fs::read_dir(&parent)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(
        leftovers.is_empty(),
        "a half-made clone is left: {leftovers:?}"
    );
}
