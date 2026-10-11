//! A remote that wants credentials: git never prompts, nobody is asked, nothing is stored.
//! The only network is a listener on 127.0.0.1 inside the test.
mod support;

use nv_process::CancelToken;
use nv_scm::{FetchOptions, GitErrorCode, Progress, Repository, ScmError};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use support::TestRepo;

fn fetch(repo: &Repository) -> Result<(), ScmError> {
    let opts = FetchOptions {
        remote: Some("origin".into()),
        ..FetchOptions::default()
    };
    repo.fetch(
        &opts,
        &mut Progress {
            cancel: CancelToken::new(),
            on_line: &mut |_| {},
        },
    )
}

#[test]
fn a_remote_that_wants_a_password_fails_as_authentication_failed_and_stores_nothing() {
    let repo = TestRepo::new();
    let dir = tempfile::tempdir().unwrap();
    // The askpass of the app: it answers every prompt with nothing.
    nv_git::askpass::set(nv_git::askpass::Askpass::install(dir.path()).unwrap());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopping.load(Ordering::SeqCst) {
                return;
            }
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });

    let helper_log = dir.path().join("HELPERLOG");
    repo.git(&[
        "config",
        "credential.helper",
        &format!("!f() {{ echo \"$1\" >> '{}'; }}; f", helper_log.display()),
    ]);
    // No proxy between the test and its own listener.
    repo.git(&["config", "http.proxy", ""]);
    let url = format!("http://127.0.0.1:{port}/r.git");
    repo.git(&["remote", "add", "origin", &url]);
    let repo = Repository::discover(&repo.root).unwrap().unwrap();

    let started = Instant::now();
    let err = fetch(&repo).unwrap_err();
    let took = started.elapsed();
    stop.store(true, Ordering::SeqCst);
    let _ = std::net::TcpStream::connect(("127.0.0.1", port));
    server.join().unwrap();

    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(
        err.code(),
        Some(GitErrorCode::AuthenticationFailed),
        "{err:?}"
    );
    let log = std::fs::read_to_string(&helper_log).unwrap_or_default();
    assert!(
        log.lines().any(|l| l == "get"),
        "the helper was asked: {log:?}"
    );
    assert!(
        !log.lines().any(|l| l == "store"),
        "nothing was stored: {log:?}"
    );
}

#[test]
fn ssh_that_wants_a_passphrase_fails_without_prompting() {
    if std::process::Command::new("ssh")
        .arg("-V")
        .output()
        .is_err()
    {
        return;
    }
    let repo = TestRepo::new();
    let key = tempfile::tempdir().unwrap();
    // `-F /dev/null`: no ssh config of the user's (ssh reads the account's home, not $HOME).
    repo.git(&[
        "config",
        "core.sshCommand",
        &format!(
            "ssh -F /dev/null -o BatchMode=no -o StrictHostKeyChecking=ask -i {} -p 1",
            key.path().join("id").display()
        ),
    ]);
    repo.git(&["remote", "add", "origin", "ssh://git@127.0.0.1:1/x.git"]);
    let repo = Repository::discover(&repo.root).unwrap().unwrap();
    let started = Instant::now();
    let err = fetch(&repo).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        matches!(
            err.code(),
            Some(GitErrorCode::RemoteConnectionError | GitErrorCode::CantAccessRemote)
        ),
        "{err:?}"
    );
}
