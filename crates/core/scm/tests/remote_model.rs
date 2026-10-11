mod support;

use nv_scm::{CommandLogLine, Repository, parse_git_version};
use std::sync::{Arc, Mutex};
use support::{TestRepo, git, isolate};

fn open(repo: &TestRepo) -> Repository {
    Repository::discover(&repo.root).unwrap().unwrap()
}

/// A local bare repository to use as a remote, and a clone of it with one commit on `main`
/// pushed. Returns (bare path, clone).
fn remote_and_clone() -> (tempfile::TempDir, TestRepo) {
    isolate();
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    repo.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
    repo.git(&["push", "-q", "-u", "origin", "main"]);
    (bare, repo)
}

#[test]
fn remotes_parse_name_urls_and_read_only() {
    let (bare, repo) = remote_and_clone();
    repo.git(&["remote", "add", "mirror", "/somewhere/else.git"]);
    repo.git(&["remote", "set-url", "--push", "mirror", "no_push"]);
    let remotes = open(&repo).remotes().unwrap();
    assert_eq!(remotes.len(), 2);
    let origin = remotes.iter().find(|r| r.name == "origin").unwrap();
    let url = bare.path().to_str().unwrap();
    assert_eq!(origin.fetch_url.as_deref(), Some(url));
    assert_eq!(origin.push_url.as_deref(), Some(url));
    assert!(!origin.is_read_only);
    let mirror = remotes.iter().find(|r| r.name == "mirror").unwrap();
    assert_eq!(mirror.fetch_url.as_deref(), Some("/somewhere/else.git"));
    assert_eq!(mirror.push_url.as_deref(), Some("no_push"));
    assert!(mirror.is_read_only);
}

#[test]
fn remotes_can_be_added_and_removed() {
    let repo = TestRepo::new();
    let r = open(&repo);
    assert!(r.remotes().unwrap().is_empty());
    r.add_remote("up", "/x/y.git").unwrap();
    // A name that looks like an option is still a name.
    r.add_remote("-weird", "/x/z.git").unwrap();
    let names: Vec<String> = r.remotes().unwrap().into_iter().map(|r| r.name).collect();
    assert!(names.contains(&"up".to_string()), "{names:?}");
    assert!(names.contains(&"-weird".to_string()), "{names:?}");
    r.remove_remote("-weird").unwrap();
    r.remove_remote("up").unwrap();
    assert!(!r.remotes().unwrap().iter().any(|r| r.name == "up"));
    assert!(r.remove_remote("up").is_err());
}

#[test]
fn a_branch_without_an_upstream_has_none() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let info = open(&repo).branch_info().unwrap();
    assert_eq!(info.name.as_deref(), Some("main"));
    assert_eq!(info.commit, repo.git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(info.upstream, None);
    // Before the first commit there is a name and no commit.
    let fresh = TestRepo::new();
    let info = open(&fresh).branch_info().unwrap();
    assert_eq!(info.name.as_deref(), Some("main"));
    assert_eq!(info.commit, "");
}

#[test]
fn a_branch_ahead_two_behind_one_is_reported() {
    let (bare, repo) = remote_and_clone();
    // Another clone pushes one commit.
    let other = tempfile::tempdir().unwrap();
    let dest = other.path().join("c");
    git(
        other.path(),
        &["clone", "-q", bare.path().to_str().unwrap(), "c"],
    );
    git(&dest, &["config", "user.name", "O"]);
    git(&dest, &["config", "user.email", "o@example.com"]);
    git(&dest, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dest.join("o.txt"), "o\n").unwrap();
    git(&dest, &["add", "-A"]);
    git(&dest, &["commit", "-q", "-m", "other"]);
    git(&dest, &["push", "-q", "origin", "main"]);
    // Two local commits, then a fetch to learn about the other one.
    repo.write("l1.txt", "1\n");
    repo.commit_all("l1");
    repo.write("l2.txt", "2\n");
    repo.commit_all("l2");
    repo.git(&["fetch", "-q", "origin"]);
    let info = open(&repo).branch_info().unwrap();
    let up = info.upstream.expect("an upstream");
    assert_eq!((up.remote.as_str(), up.name.as_str()), ("origin", "main"));
    assert_eq!((up.ahead, up.behind, up.gone), (Some(2), Some(1), false));
    assert_eq!(info.commit, repo.git(&["rev-parse", "HEAD"]).trim());
}

#[test]
fn an_upstream_with_nothing_to_report_is_zero_zero() {
    let (_bare, repo) = remote_and_clone();
    let up = open(&repo).branch_info().unwrap().upstream.unwrap();
    assert_eq!((up.ahead, up.behind, up.gone), (Some(0), Some(0), false));
}

#[test]
fn a_gone_upstream_is_flagged() {
    let (bare, repo) = remote_and_clone();
    repo.git(&["checkout", "-q", "-b", "topic"]);
    repo.write("t.txt", "t\n");
    repo.commit_all("topic");
    repo.git(&["push", "-q", "-u", "origin", "topic"]);
    git(bare.path(), &["branch", "-q", "-D", "topic"]);
    repo.git(&["fetch", "-q", "--prune", "origin"]);
    let info = open(&repo).branch_info().unwrap();
    assert_eq!(info.name.as_deref(), Some("topic"));
    let up = info
        .upstream
        .expect("the configured upstream is still named");
    assert!(up.gone);
    assert_eq!((up.remote.as_str(), up.name.as_str()), ("origin", "topic"));
    assert_eq!((up.ahead, up.behind), (None, None));
}

#[test]
fn a_detached_head_has_no_name() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    repo.git(&["checkout", "-q", "--detach"]);
    let info = open(&repo).branch_info().unwrap();
    assert_eq!(info.name, None);
    assert_eq!(info.commit, repo.git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(info.upstream, None);
}

#[test]
fn git_version_parses_apple_and_plain_output() {
    assert_eq!(
        parse_git_version("git version 2.39.3 (Apple Git-146)"),
        Some((2, 39, 3))
    );
    assert_eq!(parse_git_version("git version 2.45.0"), Some((2, 45, 0)));
    assert_eq!(parse_git_version("git version 2.45\n"), Some((2, 45, 0)));
    assert_eq!(
        parse_git_version("git version 2.46.0.windows.1"),
        Some((2, 46, 0))
    );
    assert_eq!(parse_git_version("nonsense"), None);
    assert_eq!(parse_git_version(""), None);
    isolate();
    let (major, _, _) = nv_scm::git_version().expect("git is installed");
    assert!(major >= 2);
}

#[test]
fn a_command_log_sees_every_git_call_of_a_repository() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let seen: Arc<Mutex<Vec<CommandLogLine>>> = Arc::default();
    let sink = seen.clone();
    let r = open(&repo)
        .with_log(Arc::new(move |line| sink.lock().unwrap().push(line)))
        .with_logged_commands(vec!["rev-parse".into()]);
    r.branch_info().unwrap();
    let lines = seen.lock().unwrap().clone();
    assert_eq!(lines[0].args[0], "symbolic-ref");
    assert!(lines.iter().any(|l| l.args[0] == "for-each-ref"));
    assert!(lines.iter().all(|l| l.text().starts_with("> git ")));
    // A failed call is logged too, with its stderr.
    r.remove_remote("nope").unwrap_err();
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.args[0], "remote");
    assert!(!last.stderr.is_empty());
    // A repository with a log still equals one without.
    assert_eq!(r, open(&repo));
}
