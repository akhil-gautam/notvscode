//! The process-wide Git log: this binary owns the sink. It holds ONE test: a second one here
//! would race on the sink (and on `git.commandsToLog`).
mod support;

use nv_scm::{CommandLogLine, Repository, set_command_log, set_commands_to_log};
use std::sync::{Arc, Mutex};
use support::TestRepo;

#[test]
fn every_git_call_of_the_process_is_logged_including_discover_and_init() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");

    let seen: Arc<Mutex<Vec<CommandLogLine>>> = Arc::default();
    let sink = seen.clone();
    // The settings can arrive before the Output channel exists: the list waits for the sink.
    set_commands_to_log(vec!["rev-parse".into()]);
    set_command_log(Some(Arc::new(move |line| sink.lock().unwrap().push(line))));

    // `discover` runs before any repository exists: it is logged all the same.
    let r = Repository::discover(&repo.root).unwrap().unwrap();
    {
        let lines = seen.lock().unwrap();
        assert_eq!(lines[0].args[0], "rev-parse");
        assert_eq!(lines[0].args[1], "--show-toplevel");
        // The extension's `commandsToLog` entry: stdout follows the line.
        let entries = lines[0].entries();
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert!(
            entries[0].starts_with(
                "> git rev-parse --show-toplevel --absolute-git-dir --git-common-dir ["
            )
        );
        assert!(entries[1].contains(&*repo.root.to_string_lossy()));
        assert!(entries.iter().all(|e| !e.ends_with('\n')));
    }

    // `init` too.
    let dir = tempfile::tempdir().unwrap();
    Repository::init(dir.path()).unwrap();
    assert!(seen.lock().unwrap().iter().any(|l| l.args == ["init"]));

    // A repository's own calls, and a failed call with its stderr as a trimmed entry.
    seen.lock().unwrap().clear();
    r.branch_info().unwrap();
    assert_eq!(seen.lock().unwrap()[0].args[0], "symbolic-ref");
    seen.lock().unwrap().clear();
    r.remove_remote("nope").unwrap_err();
    let failed = seen.lock().unwrap().last().cloned().unwrap();
    let entries = failed.entries();
    assert_eq!(entries.len(), 2);
    assert!(!entries[1].ends_with('\n') && !entries[1].is_empty());

    // Without a sink there is nothing to call.
    set_command_log(None);
    seen.lock().unwrap().clear();
    r.branch_info().unwrap();
    assert!(seen.lock().unwrap().is_empty());
    // Two repositories are equal whatever happened.
    assert_eq!(r, Repository::discover(&repo.root).unwrap().unwrap());
}
