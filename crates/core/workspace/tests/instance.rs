//! One notvscode per user data folder: the lock, the socket a second launch sends its paths
//! over, a stale socket, a hung instance.
use nv_workspace::instance::{
    Claim, ClaimError, Instance, LOCK_FILE, Request, Timeouts, claim, claim_with, socket_path,
};
use std::{
    ffi::OsString,
    fs::File,
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const VERSION: &str = "0.1.0";

fn request(args: &[&str]) -> Request {
    Request {
        cwd: PathBuf::from("/work"),
        args: args.iter().map(OsString::from).collect(),
    }
}

fn quick() -> Timeouts {
    Timeouts {
        connect: Duration::from_millis(300),
        reply: Duration::from_millis(500),
    }
}

fn primary(dir: &Path) -> Instance {
    match claim(dir, VERSION, &request(&[])) {
        Ok(Claim::Primary(instance)) => instance,
        Ok(Claim::Forwarded) => panic!("the first launch forwarded"),
        Err(err) => panic!("the first launch failed: {err}"),
    }
}

/// The instance, answering every request at once; the requests arrive on the receiver.
fn serving(dir: &Path) -> (Instance, mpsc::Receiver<Request>) {
    let mut instance = primary(dir);
    let (tx, rx) = mpsc::channel();
    instance.serve(move |req, reply| {
        let _ = tx.send(req);
        reply.done();
    });
    (instance, rx)
}

fn is_forwarded(claim: &Result<Claim, ClaimError>) -> bool {
    matches!(claim, Ok(Claim::Forwarded))
}

#[test]
fn a_second_launch_hands_its_request_to_the_first_and_does_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let (_first, requests) = serving(dir.path());
    let second = claim(dir.path(), VERSION, &request(&["a.txt", "src"]));
    assert!(is_forwarded(&second), "a second instance started");
    assert_eq!(
        requests.try_recv().ok(),
        Some(request(&["a.txt", "src"])),
        "acknowledged before the instance had the request"
    );
}

#[test]
fn the_instance_writes_its_pid_in_the_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let _first = primary(dir.path());
    let pid = std::fs::read_to_string(dir.path().join(LOCK_FILE)).unwrap();
    assert_eq!(pid, std::process::id().to_string());
}

#[test]
fn the_lock_and_the_socket_go_with_the_instance() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_path(dir.path(), VERSION);
    let (first, _requests) = serving(dir.path());
    assert!(socket.exists());
    drop(first);
    assert!(!socket.exists(), "the socket outlived the instance");
    let again = claim_with(dir.path(), VERSION, &request(&[]), quick());
    assert!(
        matches!(again, Ok(Claim::Primary(_))),
        "the lock outlived the instance"
    );
}

#[test]
fn a_stale_socket_left_by_a_crash_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_path(dir.path(), VERSION);
    // A crash leaves the socket file, with nothing listening and no lock held.
    drop(UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    let (_first, requests) = serving(dir.path());
    let second = claim_with(dir.path(), VERSION, &request(&["b.txt"]), quick());
    assert!(is_forwarded(&second), "the stale socket was not replaced");
    assert_eq!(requests.try_recv().ok(), Some(request(&["b.txt"])));
}

#[test]
fn a_held_lock_with_no_one_listening_is_an_error_and_never_a_second_instance() {
    let dir = tempfile::tempdir().unwrap();
    // The instance holds the lock but does not listen (it hangs, or its listener is gone),
    // whether or not its socket file is there.
    let lock = File::create(dir.path().join(LOCK_FILE)).unwrap();
    lock.lock().unwrap();
    let started = Instant::now();
    let second = claim_with(dir.path(), VERSION, &request(&["c.txt"]), quick());
    assert!(
        matches!(second, Err(ClaimError::NotResponding)),
        "no socket: a second instance must not run"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(UnixListener::bind(socket_path(dir.path(), VERSION)).unwrap());
    let second = claim_with(dir.path(), VERSION, &request(&["c.txt"]), quick());
    assert!(
        matches!(second, Err(ClaimError::NotResponding)),
        "a refusing socket: a second instance must not run"
    );
}

#[test]
fn an_instance_that_takes_the_request_but_never_opens_it_is_not_responding() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = primary(dir.path());
    let (tx, held) = mpsc::channel();
    // The request reaches the instance, which never gets to it (its UI thread hangs).
    first.serve(move |_, reply| {
        let _ = tx.send(reply);
    });
    let started = Instant::now();
    let second = claim_with(dir.path(), VERSION, &request(&["d.txt"]), quick());
    assert!(matches!(second, Err(ClaimError::NotResponding)));
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(held);
}

#[test]
fn a_program_the_instance_starts_never_holds_its_lock() {
    let dir = tempfile::tempdir().unwrap();
    let first = primary(dir.path());
    // A terminal or a language server outlives a crash of the app: it must not keep the
    // lock (the descriptor is closed on exec).
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .unwrap();
    drop(first);
    let again = claim_with(dir.path(), VERSION, &request(&[]), quick());
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        matches!(again, Ok(Claim::Primary(_))),
        "the child kept the lock"
    );
}

#[test]
fn a_user_data_path_too_long_for_a_socket_puts_the_socket_in_the_temp_folder() {
    let dir = tempfile::tempdir().unwrap();
    let long = dir.path().join("x".repeat(90));
    let socket = socket_path(&long, VERSION);
    assert!(socket.as_os_str().len() < 103, "{}", socket.display());
    assert!(socket.starts_with(std::env::temp_dir()));
    assert_ne!(
        socket,
        socket_path(&dir.path().join("y".repeat(90)), VERSION),
        "one per user data folder"
    );
    let (_first, requests) = serving(&long);
    assert!(is_forwarded(&claim(&long, VERSION, &request(&["e.txt"]))));
    assert_eq!(requests.try_recv().ok(), Some(request(&["e.txt"])));
}

#[test]
fn a_short_user_data_path_holds_the_socket_like_the_bundle() {
    let socket = socket_path(
        Path::new("/Users/me/Library/Application Support/notvscode"),
        "0.1.0",
    );
    assert_eq!(
        socket,
        Path::new("/Users/me/Library/Application Support/notvscode/0.1.-main.sock")
    );
}
