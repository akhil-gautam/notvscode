//! A second launch of the app binary while an instance holds the user data folder: it hands
//! its paths over and exits before it touches anything there (VS Code's `claimInstance`). The
//! instance here is this test, holding the lock of a temp HOME's user data folder; the binary
//! runs with that HOME, so nothing of the real one is read or written.
use nv_workspace::{
    backup::{BackupKey, BackupMeta, BackupStore},
    instance::{Claim, Request, claim},
};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

#[test]
fn a_second_launch_hands_its_paths_over_and_leaves_the_backups_alone() {
    let home = tempfile::tempdir().unwrap();
    let user_data = home.path().join("Library/Application Support/notvscode");
    let root = user_data.join("Backups");
    let store = BackupStore::new(root.clone());
    // The running instance's backups: an empty window's untitled text with a write in
    // progress beside it, and a folder that its own housekeeping would remove.
    let meta = BackupMeta {
        resource: "untitled:1".into(),
        ..BackupMeta::default()
    };
    store
        .write(
            "1d2c-empty-window",
            &BackupKey::Untitled(1),
            &meta,
            "unsaved",
        )
        .unwrap();
    let in_progress = root.join("1d2c-empty-window/untitled-1.4242-0.tmp");
    std::fs::write(&in_progress, "half a write").unwrap();
    let empty = root.join("folder-00000000000000ff");
    std::fs::create_dir_all(&empty).unwrap();

    let version = env!("CARGO_PKG_VERSION");
    let mut first = match claim(&user_data, version, &Request::default()) {
        Ok(Claim::Primary(instance)) => instance,
        _ => panic!("the test is the instance"),
    };
    let (tx, requests) = mpsc::channel();
    first.serve(move |req, reply| {
        let _ = tx.send(req);
        reply.done();
    });

    let work = home.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut second = Command::new(env!("CARGO_BIN_EXE_notvscode"))
        .arg("a.txt")
        .current_dir(&work)
        .env("HOME", home.path())
        .env_remove(nv_shell::window::BOUNDS_ENV)
        .env(nv_shell::window::BACKGROUND_ENV, "1")
        .env("RUST_LOG", "warn")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = second.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = second.kill();
            let _ = second.wait();
            panic!("the second launch kept running beside the instance");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");

    let req = requests.try_recv().expect("the instance got no request");
    assert_eq!(req.args, [std::ffi::OsString::from("a.txt")]);
    assert_eq!(
        req.cwd.canonicalize().unwrap(),
        work.canonicalize().unwrap()
    );
    assert!(
        in_progress.exists(),
        "the second launch deleted a write in progress"
    );
    assert!(
        empty.exists(),
        "the second launch ran the startup housekeeping"
    );
    assert_eq!(
        store.read("1d2c-empty-window", &BackupKey::Untitled(1)),
        Some((meta, "unsaved".to_string()))
    );
    let entries: Vec<PathBuf> = std::fs::read_dir(&user_data)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert!(
        !entries.iter().any(|p| p.ends_with("storage.json")),
        "the second launch wrote the session: {entries:?}"
    );
}

/// The binary, run with a temp HOME (nothing of the real one is touched). TMPDIR stays the
/// test's: a long HOME puts the instance's socket there, and both sides must agree on it.
fn binary(home: &std::path::Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_notvscode"));
    c.args(args)
        .current_dir(home)
        .env("HOME", home)
        .env_remove(nv_shell::window::BOUNDS_ENV)
        .env(nv_shell::window::BACKGROUND_ENV, "1")
        .env("RUST_LOG", "warn");
    c
}

/// Runs a launch that must end by itself, with a deadline.
fn finish(mut child: std::process::Child, limit: Duration) -> std::process::ExitStatus {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the launch did not end within {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// R1 (1), T5-08: help, version and a goto format error print and exit before the instance
/// claim, the log and the crash hook: nothing is created under HOME.
#[test]
fn help_version_and_a_goto_error_touch_nothing() {
    let home = tempfile::tempdir().unwrap();
    let out = binary(home.path(), &["--version"]).output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{stdout}");
    assert_eq!(lines[0], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        lines[2],
        if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        }
    );

    let out = binary(home.path(), &["-h"]).output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.starts_with(&format!(
            "notvscode {}\n\nUsage: notvscode [options] [paths...]\n",
            env!("CARGO_PKG_VERSION")
        )),
        "{stdout}"
    );

    let out = binary(home.path(), &["-g", "a.rs:x"]).output().unwrap();
    assert!(out.status.success(), "VS Code exits 0");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "Arguments in `--goto` mode should be in the format of `FILE(:LINE(:CHARACTER))`.\n"
    );
    assert!(
        !home.path().join("Library").exists(),
        "a launch that only prints wrote under HOME"
    );
}

fn serve_requests(
    user_data: &std::path::Path,
) -> (nv_workspace::instance::Instance, mpsc::Receiver<Request>) {
    let mut first = match claim(user_data, env!("CARGO_PKG_VERSION"), &Request::default()) {
        Ok(Claim::Primary(instance)) => instance,
        _ => panic!("the test is the instance"),
    };
    let (tx, requests) = mpsc::channel();
    first.serve(move |req, reply| {
        let _ = tx.send(req);
        reply.done();
    });
    (first, requests)
}

/// T3-03: an unknown option warns on stderr and the launch is handed over as it was typed
/// (the instance parses it); the forwarding process writes no log (T2-03).
#[test]
fn an_unknown_option_warns_and_the_launch_goes_on() {
    let home = tempfile::tempdir().unwrap();
    let user_data = home.path().join("Library/Application Support/notvscode");
    let (_instance, requests) = serve_requests(&user_data);
    let out = binary(home.path(), &["--nope", "x", "a.txt"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", out.status);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("Warning: 'nope' is not in the list of known options."),
        "{stderr}"
    );
    let req = requests
        .recv_timeout(Duration::from_secs(30))
        .expect("the instance got no request");
    assert_eq!(
        req.args,
        ["--nope", "x", "a.txt"].map(std::ffi::OsString::from)
    );
    assert!(
        !home.path().join("Library/Logs").exists(),
        "the forwarder opened the log"
    );
}

/// T5-06, AM-7E-C1-1: `notvscode -w a.txt` while an instance runs returns only once the
/// instance deletes the marker it was handed (git's `core.editor`).
#[test]
fn wait_returns_when_the_instance_deletes_the_marker() {
    let home = tempfile::tempdir().unwrap();
    let user_data = home.path().join("Library/Application Support/notvscode");
    let (_instance, requests) = serve_requests(&user_data);
    let child_pid_file = home.path().join("wait-child.pid");
    let waiting = binary(home.path(), &["-w", "a.txt"])
        .env("NV_TEST_WAIT_CHILD_PID_FILE", &child_pid_file)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut guard = WaitChildGuard::new(waiting, child_pid_file);
    let req = requests
        .recv_timeout(Duration::from_secs(60))
        .expect("the instance got no request");
    let at = req
        .args
        .iter()
        .position(|a| a == "--waitMarkerFilePath")
        .expect("the marker is handed over");
    let marker = std::path::PathBuf::from(&req.args[at + 1]);
    assert!(marker.starts_with(std::env::temp_dir()), "{marker:?}");
    assert!(marker.exists());
    assert!(req.args.iter().any(|a| a == "-w") && req.args.iter().any(|a| a == "a.txt"));
    // The forwarding child has exited; the launch still waits.
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        guard.waiting_mut().try_wait().unwrap().is_none(),
        "--wait returned before the files closed"
    );
    std::fs::remove_file(&marker).unwrap();
    let status = finish(guard.take_waiting(), Duration::from_secs(30));
    assert!(status.success(), "{status}");
}

/// M-7: drop guard that kills and reaps the `--wait` process and any recorded child pid on
/// failure/unwind, so a failing test never leaves an orphaned app process behind.
struct WaitChildGuard {
    waiting: Option<std::process::Child>,
    child_pid_file: std::path::PathBuf,
}

impl WaitChildGuard {
    fn new(waiting: std::process::Child, child_pid_file: std::path::PathBuf) -> Self {
        Self {
            waiting: Some(waiting),
            child_pid_file,
        }
    }

    fn waiting_mut(&mut self) -> &mut std::process::Child {
        self.waiting.as_mut().expect("waiting child already taken")
    }

    fn take_waiting(&mut self) -> std::process::Child {
        self.waiting.take().expect("waiting child already taken")
    }
}

impl Drop for WaitChildGuard {
    fn drop(&mut self) {
        if let Some(mut waiting) = self.waiting.take() {
            let _ = waiting.kill();
            let _ = waiting.wait();
        }
        if let Ok(text) = std::fs::read_to_string(&self.child_pid_file)
            && let Ok(pid) = text.trim().parse::<libc::pid_t>()
            && pid > 0
        {
            // SAFETY: `pid` is the exact child pid spawned by this test's `--wait` process.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}

#[test]
fn wait_child_guard_kills_and_reaps_on_drop() {
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("child.pid");
    let waiting = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let waiting_pid = waiting.id() as libc::pid_t;
    let mut grandchild = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let grandchild_pid = grandchild.id() as libc::pid_t;
    std::fs::write(&pid_file, grandchild_pid.to_string()).unwrap();

    {
        let _guard = WaitChildGuard::new(waiting, pid_file);
    }

    // Reap grandchild (we are its parent in this unit test) with a short deadline.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let grandchild_exited = loop {
        if grandchild.try_wait().unwrap().is_some() {
            break true;
        }
        if std::time::Instant::now() >= deadline {
            let _ = grandchild.kill();
            let _ = grandchild.wait();
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let waiting_alive = unsafe { libc::kill(waiting_pid, 0) } == 0;
    if waiting_alive {
        unsafe { libc::kill(waiting_pid, libc::SIGKILL) };
    }
    assert!(
        grandchild_exited,
        "guard must kill the recorded child pid on drop"
    );
    assert!(
        !waiting_alive,
        "guard must kill and reap the waiting process on drop"
    );
}
