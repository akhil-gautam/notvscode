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
    let status = guard.finish(Duration::from_secs(30));
    assert!(status.success(), "{status}");
}

/// Returns the parent pid of `pid` on macOS, or `None` if `pid` does not exist.
#[cfg(target_os = "macos")]
fn parent_pid(pid: libc::pid_t) -> Option<libc::pid_t> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is valid for `size` bytes; `proc_pidinfo` fills `proc_bsdinfo` and returns
    // the byte count written (or <= 0 if the pid does not exist).
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if n == size {
        Some(info.pbi_ppid as libc::pid_t)
    } else {
        None
    }
}

/// M-7 / I-1: drop guard that stops the `--wait` process on failure/unwind, proves the recorded
/// child pid is still its child (`ppid == waiting_pid`) before sending `SIGKILL` to it (launchd
/// adopts and reaps the grandchild once `waiting` exits), then kills and reaps `waiting`. On
/// the success path [`Self::finish`] disarms the guard and removes the pid file so `Drop` never
/// signals a reaped pid.
struct WaitChildGuard {
    waiting: Option<std::process::Child>,
    child_pid_file: std::path::PathBuf,
    disarmed: bool,
}

impl WaitChildGuard {
    fn new(waiting: std::process::Child, child_pid_file: std::path::PathBuf) -> Self {
        Self {
            waiting: Some(waiting),
            child_pid_file,
            disarmed: false,
        }
    }

    fn waiting_mut(&mut self) -> &mut std::process::Child {
        self.waiting.as_mut().expect("waiting child already taken")
    }

    /// Waits for `waiting` to exit within `limit`, then disarms the guard and removes the pid
    /// file. If `limit` expires, panics while still armed so `Drop` cleans up both processes.
    fn finish(&mut self, limit: Duration) -> std::process::ExitStatus {
        let started = Instant::now();
        loop {
            if let Some(status) = self.waiting_mut().try_wait().unwrap() {
                self.waiting = None;
                self.disarmed = true;
                let _ = std::fs::remove_file(&self.child_pid_file);
                return status;
            }
            if started.elapsed() > limit {
                panic!("the launch did not end within {limit:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// Stops `waiting` and kills any still-owned child recorded in `child_pid_file`, ONLY when
    /// `waiting.try_wait()` returns `Ok(None)` (still running and unreaped, so its pid is
    /// provably ours). Extracted from `Drop` so unit tests can observe every raw signal sent on
    /// the already-reaped path.
    fn cleanup_with(
        waiting: &mut std::process::Child,
        child_pid_file: &std::path::Path,
        mut send_signal: impl FnMut(libc::pid_t, libc::c_int),
    ) {
        match waiting.try_wait() {
            Ok(None) => {
                let waiting_pid = waiting.id() as libc::pid_t;
                if waiting_pid > 0 {
                    // Stop `waiting` before reading the pid file so it cannot reap its child and
                    // free the pid for reuse between the ppid check and SIGKILL.
                    // SAFETY: `waiting.try_wait()` returned `Ok(None)`, so `waiting_pid` is still
                    // running and unreaped and owned by this guard; even if it exits before
                    // `SIGSTOP`, it remains our zombie until `waiting.wait()` so the pid cannot
                    // be reused.
                    send_signal(waiting_pid, libc::SIGSTOP);
                    if let Ok(text) = std::fs::read_to_string(child_pid_file)
                        && let Ok(child_pid) = text.trim().parse::<libc::pid_t>()
                        && child_pid > 0
                        && parent_pid(child_pid) == Some(waiting_pid)
                    {
                        // SAFETY: `waiting` is stopped and `child_pid`'s parent is `waiting_pid`,
                        // so `child_pid` is either alive or a zombie of `waiting` and cannot be
                        // reused.
                        send_signal(child_pid, libc::SIGKILL);
                    }
                }
                let _ = waiting.kill();
                let _ = waiting.wait();
            }
            _ => {
                // Already reaped (or just exited and now reaped), or `try_wait` failed: send no
                // raw signal because the pid may already be freed for reuse.
            }
        }
    }
}

impl Drop for WaitChildGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        if let Some(mut waiting) = self.waiting.take() {
            Self::cleanup_with(&mut waiting, &self.child_pid_file, |pid, sig| unsafe {
                libc::kill(pid, sig);
            });
        }
        let _ = std::fs::remove_file(&self.child_pid_file);
    }
}

#[test]
fn wait_child_guard_ignores_pid_whose_parent_is_not_waiting() {
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("child.pid");
    let waiting = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .unwrap();
    // `unrelated` is a child of this test process, NOT of `waiting`.
    let mut unrelated = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .unwrap();
    std::fs::write(&pid_file, unrelated.id().to_string()).unwrap();

    {
        let _guard = WaitChildGuard::new(waiting, pid_file);
    }

    // Give any stray signal time to be delivered, then assert `unrelated` is still alive.
    std::thread::sleep(Duration::from_millis(100));
    let alive = unrelated.try_wait().unwrap().is_none();
    let _ = unrelated.kill();
    let _ = unrelated.wait();
    assert!(
        alive,
        "guard must not signal a pid whose parent is not the waiting process"
    );
}

#[test]
fn wait_child_guard_disarmed_on_finish_clears_pid_file_and_sends_no_signal() {
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("child.pid");
    let waiting = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("exit 0")
        .spawn()
        .unwrap();
    let mut unrelated = std::process::Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .unwrap();
    std::fs::write(&pid_file, unrelated.id().to_string()).unwrap();

    let status = {
        let mut guard = WaitChildGuard::new(waiting, pid_file.clone());
        guard.finish(Duration::from_secs(5))
    };

    assert!(status.success(), "{status}");
    assert!(
        !pid_file.exists(),
        "finish() must clear the pid file on the success path"
    );
    std::thread::sleep(Duration::from_millis(100));
    let alive = unrelated.try_wait().unwrap().is_none();
    let _ = unrelated.kill();
    let _ = unrelated.wait();
    assert!(
        alive,
        "disarmed guard must not signal any recorded pid on drop"
    );
}

#[test]
fn wait_child_guard_kills_owned_grandchild_and_reaps_waiting_on_drop() {
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("child.pid");
    // Spawn a waiting process that spawns a real child (grandchild of this test), writes the
    // child's pid atomically to `pid_file`, and stays alive keeping the same pid via `exec`.
    // Use a short sleep (10s > 5s test deadline) so even on a failing run no raw SIGKILL is
    // needed to avoid a lingering process.
    let waiting = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("sleep 10 & echo $! > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; exec sleep 10")
        .arg("_")
        .arg(&pid_file)
        .spawn()
        .unwrap();
    let waiting_pid = waiting.id() as libc::pid_t;
    let guard = WaitChildGuard::new(waiting, pid_file.clone());

    let deadline = Instant::now() + Duration::from_secs(5);
    let grandchild_pid = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<libc::pid_t>()
            && pid > 0
        {
            break pid;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for grandchild pid file");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        parent_pid(grandchild_pid),
        Some(waiting_pid),
        "grandchild must be a direct child of waiting before drop"
    );

    drop(guard);

    // M-1: never send raw signals to freed/reparented pids on failure paths. Check via
    // `parent_pid` (no signal sent): once `waiting` is killed and reaped, its pid is no longer
    // a child of this test, and launchd adopts and reaps the killed grandchild.
    let waiting_still_ours = parent_pid(waiting_pid) == Some(std::process::id() as libc::pid_t);
    let deadline = Instant::now() + Duration::from_secs(5);
    let grandchild_gone = loop {
        match parent_pid(grandchild_pid) {
            None => break true,
            Some(ppid) if ppid != waiting_pid && ppid != 1 => break true,
            Some(_) => {}
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        grandchild_gone,
        "guard must kill the owned grandchild pid on drop"
    );
    assert!(
        !waiting_still_ours,
        "guard must kill and reap the waiting process on drop"
    );
}

#[test]
fn wait_child_guard_sends_no_raw_signal_when_waiting_was_already_reaped() {
    let tmp = tempfile::tempdir().unwrap();
    let pid_file = tmp.path().join("child.pid");
    let waiting = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("exit 0")
        .spawn()
        .unwrap();
    let mut guard = WaitChildGuard::new(waiting, pid_file.clone());

    // Simulate `wait_returns_when_the_instance_deletes_the_marker` reaping `waiting` via
    // `guard.waiting_mut().try_wait()` before an assertion panics and drops the guard.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if guard.waiting_mut().try_wait().unwrap().is_some() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for exited child to be reaped"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut sent = Vec::new();
    let mut reaped = guard.waiting.take().unwrap();
    WaitChildGuard::cleanup_with(&mut reaped, &pid_file, |pid, sig| {
        sent.push((pid, sig));
    });
    assert!(
        sent.is_empty(),
        "Drop must send no raw signal after `waiting` was already reaped, got {sent:?}"
    );
}
