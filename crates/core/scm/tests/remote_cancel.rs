//! A cancelled fetch: an error that is not shown, no process left, one log line ending in
//! "(cancelled)". This binary owns the process-wide Git log and holds ONE test: a second one
//! would race on it.
mod support;

use nv_process::CancelToken;
use nv_scm::{CommandLogLine, FetchOptions, Progress, Repository, ScmError, set_command_log};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use support::origin_and_repo;

fn alive(pid: &str) -> bool {
    std::process::Command::new("/bin/ps")
        .args(["-o", "pid=", "-p", pid])
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[test]
fn a_cancelled_fetch_is_cancelled_leaves_no_process_and_logs_it() {
    let (_bare, a) = origin_and_repo();
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("PID");
    // The "server" records its pid and never answers; the `#` comments out the path git adds.
    a.git(&[
        "config",
        "remote.origin.uploadpack",
        &format!("echo $$ > '{}'; sleep 30 #", pid_file.display()),
    ]);
    let repo = Repository::discover(&a.root).unwrap().unwrap();

    let seen: Arc<Mutex<Vec<CommandLogLine>>> = Arc::default();
    let sink = seen.clone();
    set_command_log(Some(Arc::new(move |l| sink.lock().unwrap().push(l))));

    let cancel = CancelToken::new();
    let token = cancel.clone();
    let watched = pid_file.clone();
    let canceller = std::thread::spawn(move || {
        // Once the server has started, so something is running to cancel.
        let give_up = Instant::now() + Duration::from_secs(10);
        while !watched.exists() && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        token.cancel();
    });
    let started = Instant::now();
    let opts = FetchOptions {
        remote: Some("origin".into()),
        ..FetchOptions::default()
    };
    let result = repo.fetch(
        &opts,
        &mut Progress {
            cancel,
            on_line: &mut |_| {},
        },
    );
    canceller.join().unwrap();
    assert!(
        matches!(result, Err(ScmError::Cancelled { .. })),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));

    let pid = std::fs::read_to_string(&pid_file).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid.trim()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid.trim()), "the server process is still running");

    let lines = seen.lock().unwrap();
    let fetches: Vec<&CommandLogLine> = lines.iter().filter(|l| l.args[0] == "fetch").collect();
    assert_eq!(fetches.len(), 1, "{lines:?}");
    assert!(
        fetches[0].text().ends_with(" (cancelled)"),
        "{}",
        fetches[0].text()
    );
    assert_eq!(
        fetches[0].entries().len(),
        1,
        "a cancelled command logs only its line"
    );
    set_command_log(None);
}
