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
