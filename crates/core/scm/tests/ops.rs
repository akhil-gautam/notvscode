mod support;

use nv_scm::{RefKind, Repository, Rev, Status, sanitize_branch_name};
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
    r.commit("first\n\nbody", false).unwrap();
    assert_eq!(repo.git(&["log", "-1", "--format=%B"]), "first\n\nbody\n\n");
    // After it, unstaging resets to HEAD.
    repo.write("a.txt", "two\n");
    r.stage(std::slice::from_ref(&a)).unwrap();
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexModified);
    r.unstage(std::slice::from_ref(&a)).unwrap();
    assert_eq!(r.state().unwrap().working_tree[0].status, Status::Modified);
    // Commit all takes tracked changes without staging.
    r.commit("second", true).unwrap();
    assert!(r.state().unwrap().working_tree.is_empty());
    assert_eq!(
        r.show(Rev::Head, &a).unwrap().as_deref(),
        Some(&b"two\n"[..])
    );
    // A file whose name looks like an option is still a path.
    let dash = repo.write("-n.txt", "dash\n");
    r.stage(std::slice::from_ref(&dash)).unwrap();
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexAdded);
    r.commit("third", false).unwrap();
    // An empty commit needs asking for.
    let err = r.commit("nothing", false).unwrap_err();
    assert!(err.to_string().starts_with("Git: "), "{err}");
    r.commit_empty("nothing").unwrap();
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "nothing\n");
    // Paths outside the repository are ignored.
    r.stage(&["/definitely/elsewhere.txt".into()]).unwrap();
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
    assert_eq!(
        err.to_string(),
        "Git: pathspec 'nope' did not match any file(s) known to git"
    );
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
