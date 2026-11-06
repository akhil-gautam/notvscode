//! `retryRun` (GE 549466) in the git runner: a command that failed on a lock is run again,
//! up to 10 more times after r²·50 ms. This binary owns the process-wide log sink, so it
//! holds ONE test.
mod support;

use nv_scm::{CommandLogLine, Repository, ScmError, set_command_log};
use std::sync::{Arc, Mutex};
use support::TestRepo;

#[test]
fn a_command_that_fails_on_a_lock_is_run_again_and_only_then() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let r = Repository::discover(&repo.root).unwrap().unwrap();
    let seen: Arc<Mutex<Vec<CommandLogLine>>> = Arc::default();
    let sink = seen.clone();
    set_command_log(Some(Arc::new(move |line| sink.lock().unwrap().push(line))));
    let runs = |name: &str| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|l| l.args.first().is_some_and(|a| a == name))
            .count()
    };

    // Another git process holds the index: stage waits for it (RepositoryIsLocked is always
    // retried) instead of failing.
    let lock = repo.root.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    let released = {
        let lock = lock.clone();
        // The other process: it lets go after 150 ms.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            std::fs::remove_file(lock).unwrap();
        })
    };
    let a = repo.write("a.txt", "two\n");
    r.stage(std::slice::from_ref(&a)).unwrap();
    released.join().unwrap();
    assert!(runs("add") >= 2, "tried again: {}", runs("add"));
    assert_eq!(r.state().unwrap().index.len(), 1, "staged");

    // "cannot lock ref" on an operation without `retry` (a branch) fails at once.
    r.create_branch("x", None).unwrap();
    seen.lock().unwrap().clear();
    let err = r.create_branch("x/y", None).unwrap_err();
    assert!(
        matches!(&err, ScmError::Git { stderr, .. } if stderr.contains("cannot lock ref")),
        "{err:?}"
    );
    assert_eq!(runs("checkout") + runs("branch"), 1, "run once");
    set_command_log(None);
}
