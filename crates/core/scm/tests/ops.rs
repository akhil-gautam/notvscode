mod support;

use nv_scm::{RefKind, Repository, Rev, ScmError, Status, sanitize_branch_name};
use support::TestRepo;

fn open(repo: &TestRepo) -> Repository {
    Repository::discover(&repo.root).unwrap().unwrap()
}

#[test]
fn stage_unstage_and_commit() {
    let repo = TestRepo::new();
    let r = open(&repo);
    let a = repo.write("a.txt", "one\n");
    // Before the first commit, unstaging takes the file out of the index.
    r.stage(std::slice::from_ref(&a)).unwrap();
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexAdded);
    r.unstage(std::slice::from_ref(&a)).unwrap();
    let s = r.state().unwrap();
    assert!(s.index.is_empty());
    assert_eq!(s.working_tree[0].status, Status::Untracked);
    r.stage(std::slice::from_ref(&a)).unwrap();
    r.commit("first\n\nbody", false, true).unwrap();
    assert_eq!(repo.git(&["log", "-1", "--format=%B"]), "first\n\nbody\n\n");
    // After it, unstaging resets to HEAD.
    repo.write("a.txt", "two\n");
    r.stage(std::slice::from_ref(&a)).unwrap();
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexModified);
    r.unstage(std::slice::from_ref(&a)).unwrap();
    assert_eq!(r.state().unwrap().working_tree[0].status, Status::Modified);
    // Commit all takes tracked changes without staging.
    r.commit("second", true, true).unwrap();
    assert!(r.state().unwrap().working_tree.is_empty());
    assert_eq!(
        r.show(Rev::Head, &a).unwrap().as_deref(),
        Some(&b"two\n"[..])
    );
    // A file whose name looks like an option is still a path.
    let dash = repo.write("-n.txt", "dash\n");
    r.stage(std::slice::from_ref(&dash)).unwrap();
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexAdded);
    r.commit("third", false, true).unwrap();
    // An empty commit needs asking for.
    let err = r.commit("nothing", false, true).unwrap_err();
    assert!(err.to_string().starts_with("Git: "), "{err}");
    r.commit_empty("nothing", true).unwrap();
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "nothing\n");
    // A path outside the repository is an error, not a silent success.
    let err = r.stage(&["/definitely/elsewhere.txt".into()]).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "Git: '/definitely/elsewhere.txt' is outside repository at '{}'",
            repo.root.display()
        )
    );
}

#[test]
fn discard_restores_tracked_files_and_deletes_untracked_ones() {
    let repo = TestRepo::new();
    let r = open(&repo);
    let a = repo.write("a.txt", "one\n");
    let b = repo.write("b.txt", "bee\n");
    repo.commit_all("first");
    std::fs::write(&a, "changed\n").unwrap();
    std::fs::remove_file(&b).unwrap();
    let u = repo.write("sub/u.txt", "new\n");
    let s = r.state().unwrap();
    assert_eq!(s.working_tree.len(), 3);
    r.clean(&s.working_tree).unwrap();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "one\n");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "bee\n");
    assert!(!u.exists());
    assert!(r.state().unwrap().working_tree.is_empty());
}

#[test]
fn show_reads_the_index_and_head() {
    let repo = TestRepo::new();
    let r = open(&repo);
    let a = repo.write("a.txt", "committed\n");
    assert_eq!(r.show(Rev::Head, &a).unwrap(), None, "no commit yet");
    repo.commit_all("first");
    repo.write("a.txt", "staged\n");
    r.stage(std::slice::from_ref(&a)).unwrap();
    repo.write("a.txt", "working\n");
    assert_eq!(
        r.show(Rev::Index, &a).unwrap().as_deref(),
        Some(&b"staged\n"[..])
    );
    assert_eq!(
        r.show(Rev::Head, &a).unwrap().as_deref(),
        Some(&b"committed\n"[..])
    );
    let new = repo.write("new.txt", "x");
    assert_eq!(r.show(Rev::Index, &new).unwrap(), None);
    assert_eq!(r.show(Rev::Head, &repo.root).unwrap(), None);
}

#[test]
fn refs_carry_commit_details() {
    // VS Code's `includeCommitDetails`: author, date and subject, only for a commit with a
    // parent; an annotated tag's are its commit's.
    let repo = TestRepo::new();
    let r = open(&repo);
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    repo.git(&["branch", "root"]);
    repo.write("a.txt", "two\n");
    repo.commit_all("second");
    repo.git(&["tag", "-a", "v2", "-m", "the tag's own message"]);
    let refs = r.refs().unwrap();
    let find = |name: &str| refs.iter().find(|x| x.name == name).unwrap();
    let main = find("main").details.clone().expect("main has details");
    assert_eq!(
        (main.author.as_str(), main.subject.as_str()),
        ("Test", "second")
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!((now - main.date).abs() < 600, "{} vs {now}", main.date);
    assert_eq!(find("v2").details.as_ref(), Some(&main));
    assert_eq!(find("root").details, None, "a root commit has no details");
}

#[test]
fn branches_carry_how_far_they_are_from_their_upstream() {
    // VS Code's `%(upstream:track)`: ahead and behind counts for a branch with an upstream
    // (both 0 when it is gone), none without one.
    use nv_scm::Track;
    let repo = TestRepo::new();
    let r = open(&repo);
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    repo.git(&["branch", "base"]);
    repo.git(&["branch", "plain"]);
    repo.git(&["branch", "doomed"]);
    repo.git(&["branch", "orphaned"]);
    repo.write("a.txt", "two\n");
    repo.commit_all("second");
    repo.git(&["checkout", "-q", "base"]);
    repo.write("b.txt", "b\n");
    repo.commit_all("on base");
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["branch", "-q", "--set-upstream-to=base", "main"]);
    repo.git(&["branch", "-q", "--set-upstream-to=doomed", "orphaned"]);
    repo.git(&["branch", "-q", "-D", "doomed"]);
    let refs = r.refs().unwrap();
    let track = |name: &str| refs.iter().find(|x| x.name == name).unwrap().upstream;
    assert_eq!(
        track("main"),
        Some(Track {
            ahead: 1,
            behind: 1
        })
    );
    assert_eq!(
        track("orphaned"),
        Some(Track {
            ahead: 0,
            behind: 0
        })
    );
    assert_eq!(track("plain"), None);
    assert_eq!(track("base"), None);
}

#[test]
fn relative_dates_are_vs_codes_from_now() {
    use nv_scm::from_now;
    let cases = [
        (0, "now"),
        (29, "now"),
        (30, "30 seconds ago"),
        (60, "1 minute ago"),
        (119, "1 minute ago"),
        (3600, "1 hour ago"),
        (7199, "1 hour ago"),
        (86_400, "1 day ago"),
        (2 * 86_400 + 5, "2 days ago"),
        (7 * 86_400, "1 week ago"),
        (29 * 86_400, "4 weeks ago"),
        (30 * 86_400, "1 month ago"),
        (364 * 86_400, "12 months ago"),
        (365 * 86_400, "1 year ago"),
        (800 * 86_400, "2 years ago"),
        (-20, "now"),
        (-120, "in 2 mins"),
        (-3 * 3600, "in 3 hrs"),
    ];
    for (ago, text) in cases {
        assert_eq!(from_now(1_000_000_000 - ago, 1_000_000_000), text, "{ago}s");
    }
}

#[test]
fn branches_checkout_and_errors() {
    let repo = TestRepo::new();
    let r = open(&repo);
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    repo.git(&["tag", "-a", "v1", "-m", "tag"]);
    r.create_branch("feature", None).unwrap();
    assert_eq!(r.head().unwrap().name.as_deref(), Some("feature"));
    let refs = r.refs().unwrap();
    let mut names: Vec<_> = refs.iter().map(|x| (x.kind, x.name.as_str())).collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            (RefKind::Head, "feature"),
            (RefKind::Head, "main"),
            (RefKind::Tag, "v1"),
        ]
    );
    let head = r.head().unwrap().commit.unwrap();
    assert!(
        refs.iter().all(|x| x.commit == head),
        "tags peel to commits"
    );
    assert_eq!(refs[0].short_commit(), &head[..7]);
    r.checkout("main").unwrap();
    assert_eq!(r.head().unwrap().name.as_deref(), Some("main"));
    let err = r.checkout("nope").unwrap_err();
    assert_eq!(err.to_string(), "Git: fatal: invalid reference: nope");
    // A branch deleted while the picker was open: its name is never read as a path, so a
    // file of that name keeps its changes.
    let topic = repo.write("topic", "one\n");
    repo.commit_all("topic file");
    std::fs::write(&topic, "edited\n").unwrap();
    assert!(r.checkout("topic").is_err());
    assert_eq!(std::fs::read_to_string(&topic).unwrap(), "edited\n");
    let err = r.create_branch("feature", None).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Git: fatal: a branch named 'feature' already exists"
    );
}

#[test]
fn branch_names_are_made_valid_like_vs_code() {
    assert_eq!(sanitize_branch_name("  my feature ", "-"), "my-feature");
    assert_eq!(sanitize_branch_name("--x", "-"), "x");
    assert_eq!(sanitize_branch_name("a..b~c^d:e", "-"), "a-b-c-d-e");
    assert_eq!(sanitize_branch_name("topic.lock", "-"), "topic-");
    assert_eq!(sanitize_branch_name("dir/.hidden/", "-"), "dir-hidden-");
    assert_eq!(sanitize_branch_name("   ", "-"), "");
    assert_eq!(sanitize_branch_name("--", "-"), "");
    assert_eq!(sanitize_branch_name("ünïcode", "-"), "ünïcode");
}

#[test]
fn remote_branches_check_out_as_tracking_branches() {
    let origin = TestRepo::new();
    origin.write("a.txt", "one\n");
    origin.commit_all("first");
    origin.git(&["branch", "-q", "topic"]);
    let clone_dir = tempfile::tempdir().unwrap();
    let clone = clone_dir.path().join("clone");
    let status = std::process::Command::new("git")
        .args(["clone", "-q"])
        .arg(&origin.root)
        .arg(&clone)
        .status()
        .unwrap();
    assert!(status.success());
    let r = Repository::discover(&clone).unwrap().unwrap();
    let refs = r.refs().unwrap();
    assert!(
        refs.iter()
            .any(|x| x.kind == RefKind::RemoteHead && x.name == "origin/topic")
    );
    assert!(!refs.iter().any(|x| x.name == "origin/HEAD"));
    assert!(r.tracking_branches("origin/topic").unwrap().is_empty());
    r.checkout_tracking("origin/topic").unwrap();
    assert_eq!(r.head().unwrap().name.as_deref(), Some("topic"));
    assert_eq!(r.tracking_branches("origin/topic").unwrap(), vec!["topic"]);
    let commit = r.head().unwrap().commit.unwrap();
    r.checkout_detached(&commit).unwrap();
    assert_eq!(r.head().unwrap().name, None);
}

#[test]
fn glob_characters_in_file_names_are_literal() {
    // `[id].txt` as a pathspec also matches `i.txt` and `d.txt`: every path is literal
    // (GIT_LITERAL_PATHSPECS), so discard, stage and unstage touch only the named file.
    let repo = TestRepo::new();
    let r = open(&repo);
    let glob = repo.write("[id].txt", "glob\n");
    let i = repo.write("i.txt", "i\n");
    let star = repo.write("*.md", "star\n");
    let md = repo.write("notes.md", "notes\n");
    repo.commit_all("first");
    for p in [&glob, &i, &star, &md] {
        std::fs::write(p, "edited\n").unwrap();
    }
    let s = r.state().unwrap();
    let resource = |p: &std::path::Path| {
        s.working_tree
            .iter()
            .find(|x| x.path == p)
            .cloned()
            .unwrap()
    };
    r.clean(&[resource(&glob), resource(&star)]).unwrap();
    assert_eq!(std::fs::read_to_string(&glob).unwrap(), "glob\n");
    assert_eq!(std::fs::read_to_string(&star).unwrap(), "star\n");
    assert_eq!(
        std::fs::read_to_string(&i).unwrap(),
        "edited\n",
        "i.txt keeps its edit"
    );
    assert_eq!(
        std::fs::read_to_string(&md).unwrap(),
        "edited\n",
        "notes.md keeps its edit"
    );
    // Stage and unstage.
    std::fs::write(&glob, "edited\n").unwrap();
    r.stage(std::slice::from_ref(&glob)).unwrap();
    let names = |v: &[nv_scm::Resource]| {
        let mut n: Vec<String> = v
            .iter()
            .map(|x| x.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        n.sort();
        n
    };
    let s = r.state().unwrap();
    assert_eq!(names(&s.index), ["[id].txt"]);
    assert_eq!(names(&s.working_tree), ["i.txt", "notes.md"]);
    r.stage(&[i.clone(), md.clone()]).unwrap();
    r.unstage(std::slice::from_ref(&glob)).unwrap();
    let s = r.state().unwrap();
    assert_eq!(names(&s.index), ["i.txt", "notes.md"]);
    assert_eq!(names(&s.working_tree), ["[id].txt"]);
    // An untracked glob-named file is the only one `git clean` deletes.
    let untracked_glob = repo.write("[ab].log", "u\n");
    let a_log = repo.write("a.log", "keep\n");
    let s = r.state().unwrap();
    let u = s
        .working_tree
        .iter()
        .find(|x| x.path == untracked_glob)
        .cloned()
        .unwrap();
    r.clean(&[u]).unwrap();
    assert!(!untracked_glob.exists());
    assert!(a_log.exists(), "a.log is not deleted");
}

#[test]
fn failures_are_errors_not_empty_results() {
    let repo = TestRepo::new();
    let r = open(&repo);
    let a = repo.write("a.txt", "one\n");
    // Not in HEAD or the index yet: no text, not an error.
    assert_eq!(r.show(Rev::Head, &a).unwrap(), None);
    assert_eq!(r.show(Rev::Index, &a).unwrap(), None);
    repo.commit_all("first");
    let b = repo.write("b.txt", "new\n");
    assert_eq!(r.show(Rev::Head, &b).unwrap(), None);
    assert_eq!(r.show(Rev::Index, &b).unwrap(), None);
    // Another spelling of a path in the repository (macOS's /var for /private/var) is the
    // same file.
    if let Ok(short) = repo.root.strip_prefix("/private") {
        let alias = std::path::Path::new("/").join(short).join("b.txt");
        r.stage(&[alias]).unwrap();
        assert_eq!(r.state().unwrap().index[0].status, Status::IndexAdded);
    }
    // A corrupt index is an error, not "the file is new".
    std::fs::write(repo.root.join(".git/index"), b"garbage").unwrap();
    let err = r.show(Rev::Index, &a).unwrap_err();
    assert!(err.to_string().starts_with("Git: "), "{err}");
    assert!(r.state().is_err());
    // So is a HEAD git cannot read.
    std::fs::write(repo.root.join(".git/HEAD"), b"garbage").unwrap();
    assert!(r.head().is_err());
}

#[test]
fn git_messages_are_vs_codes() {
    let failed = |stdout: &str, stderr: &str| {
        ScmError::Git {
            args: vec!["commit".into()],
            code: Some(128),
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
        .to_string()
    };
    assert_eq!(
        failed(
            "",
            "Author identity unknown\n\n*** Please tell me who you are.\n\nRun\n\n  git config --global user.email"
        ),
        "Make sure you configure your \"user.name\" and \"user.email\" in git."
    );
    assert_eq!(
        failed("", "error: pathspec 'x' did not match\nhint: more"),
        "Git: pathspec 'x' did not match"
    );
    // With output on stdout, the last line counts.
    assert_eq!(
        failed("On branch main\nnothing to commit, working tree clean", ""),
        "Git: nothing to commit, working tree clean"
    );
    assert_eq!(failed("", ""), "Git error");
}

/// X2-I4: a `post-commit` hook that leaves a process running (it keeps git's output open)
/// does not hold the commit, or the status after it, until that process ends.
#[test]
fn a_hook_that_leaves_a_process_running_does_not_freeze_the_view() {
    use std::os::unix::fs::PermissionsExt;
    let repo = TestRepo::new();
    let hooks = tempfile::tempdir().unwrap();
    let hook = hooks.path().join("post-commit");
    std::fs::write(&hook, "#!/bin/sh\nsleep 20 &\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    repo.git(&["config", "core.hooksPath", hooks.path().to_str().unwrap()]);
    let r = open(&repo);
    let a = repo.write("a.txt", "one\n");
    r.stage(std::slice::from_ref(&a)).unwrap();
    let started = std::time::Instant::now();
    r.commit("first", false, true).unwrap();
    let state = r.state().unwrap();
    assert!(state.index.is_empty() && state.working_tree.is_empty());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}
