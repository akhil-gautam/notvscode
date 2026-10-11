//! A scoped Git log sees the git calls of its own thread only. This binary never sets the
//! process-wide sink.
mod support;

use nv_scm::{CommandLogLine, Repository, with_scoped_log};
use std::sync::{Arc, Mutex};
use support::TestRepo;

type Seen = Arc<Mutex<Vec<CommandLogLine>>>;

fn scoped_calls(repo: &Repository, calls: usize) -> Seen {
    let seen: Seen = Arc::default();
    let sink = seen.clone();
    with_scoped_log(
        Arc::new(move |line| sink.lock().unwrap().push(line)),
        vec![],
        || {
            for _ in 0..calls {
                repo.branch_info().unwrap();
            }
        },
    );
    seen
}

#[test]
fn concurrent_scopes_do_not_see_each_others_git_lines() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let repo = Repository::discover(&repo.root).unwrap().unwrap();

    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| scoped_calls(&repo, 3));
        let b = s.spawn(|| scoped_calls(&repo, 5));
        (a.join().unwrap(), b.join().unwrap())
    });
    // `branch_info` runs `symbolic-ref` and `for-each-ref` (and `--version` once, unlogged).
    let count = |seen: &Seen| seen.lock().unwrap().len();
    assert_eq!(count(&a), 3 * 2, "{:?}", a.lock().unwrap());
    assert_eq!(count(&b), 5 * 2, "{:?}", b.lock().unwrap());

    // Outside the scope nothing is reported, and a scope inside a scope gives way and returns.
    let outer: Seen = Arc::default();
    let sink = outer.clone();
    with_scoped_log(
        Arc::new(move |l| sink.lock().unwrap().push(l)),
        vec![],
        || {
            let inner = scoped_calls(&repo, 1);
            assert_eq!(count(&inner), 2);
            repo.branch_info().unwrap();
        },
    );
    assert_eq!(count(&outer), 2, "the outer scope was restored");
    repo.branch_info().unwrap();
    assert_eq!(count(&outer), 2, "no scope, no report");
}

/// Each scope has its own `git.commandsToLog`: a window that lists `symbolic-ref` sees its
/// stdout, one that does not, does not.
#[test]
fn a_scope_has_its_own_commands_to_log() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let repo = Repository::discover(&repo.root).unwrap().unwrap();
    let run = |commands: Vec<String>| {
        let seen: Seen = Arc::default();
        let sink = seen.clone();
        with_scoped_log(
            Arc::new(move |l| sink.lock().unwrap().push(l)),
            commands,
            || repo.branch_info().unwrap(),
        );
        let lines = seen.lock().unwrap();
        lines.iter().map(|l| l.stdout.is_some()).collect::<Vec<_>>()
    };
    assert_eq!(run(vec!["symbolic-ref".into()]), [true, false]);
    assert_eq!(run(vec![]), [false, false]);
}
