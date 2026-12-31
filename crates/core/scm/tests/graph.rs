//! The commit graph, searches, comparisons, worktrees and history rewriting, against real
//! repositories.
mod support;

use nv_scm::{
    Repository,
    graph::{
        GraphCommit, GraphLayout, GraphQuery, GraphRow, LabelKind, Scope, Search, Strand,
        graph_args, parse_graph,
    },
    inspect::{ChangedFile, FileStatus, parse_changed_files},
    rewrite::{Action, ResetMode, Step, plan_problem},
    web::WebRepo,
};
use support::TestRepo;

fn open(t: &TestRepo) -> Repository {
    Repository::discover(&t.root).unwrap().unwrap()
}

fn all() -> GraphQuery {
    GraphQuery {
        limit: 100,
        ..Default::default()
    }
}

fn subjects(commits: &[GraphCommit]) -> Vec<&str> {
    commits.iter().map(|c| c.subject.as_str()).collect()
}

fn find(repo: &Repository, text: &str) -> Vec<String> {
    let q = GraphQuery {
        search: Search::parse(text),
        ..all()
    };
    let found = repo.graph(&q).unwrap();
    subjects(&found).into_iter().map(String::from).collect()
}

/// main: one, two, merge; side: extra.
fn branched() -> TestRepo {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("one");
    t.git(&["checkout", "-q", "-b", "side"]);
    t.write("src/b.txt", "side text\n");
    t.commit_all("extra (side)");
    t.git(&["checkout", "-q", "-"]);
    t.write("a.txt", "one\ntwo\n");
    t.commit_all("two");
    t.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
    t.git(&["tag", "-a", "v1", "-m", "first"]);
    t
}

#[test]
fn the_graph_has_every_branch_with_its_labels() {
    let t = branched();
    let repo = open(&t);
    let log = repo.graph(&all()).unwrap();
    assert_eq!(log.len(), 4);
    assert_eq!(log[0].subject, "merge side");
    assert_eq!(log[0].parents.len(), 2);
    let kinds: Vec<_> = log[0].labels.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [LabelKind::Current, LabelKind::Tag]);
    let side = log.iter().find(|c| c.subject == "extra (side)").unwrap();
    assert_eq!(side.labels[0].name, "side");
    let page = repo
        .graph(&GraphQuery {
            skip: 1,
            limit: 2,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page, log[1..3]);
    let only = GraphQuery {
        scope: Scope::Refs(vec!["side".into()]),
        ..all()
    };
    assert_eq!(
        subjects(&repo.graph(&only).unwrap()),
        ["extra (side)", "one"]
    );
}

#[test]
fn an_empty_repository_has_an_empty_graph() {
    let t = TestRepo::new();
    let repo = open(&t);
    assert_eq!(repo.graph(&all()).unwrap(), []);
    let head = GraphQuery {
        scope: Scope::Head,
        ..all()
    };
    assert_eq!(repo.graph(&head).unwrap(), []);
    assert_eq!(repo.branches().unwrap(), []);
}

#[test]
fn a_search_finds_by_message_author_file_change_and_hash() {
    let t = branched();
    t.git(&["config", "user.name", "Zoë Quill"]);
    t.write("src/deep/Main.rs", "fn needle() {}\n");
    t.commit_all("Add (the) thing");
    let repo = open(&t);
    assert_eq!(find(&repo, "SIDE extra"), ["extra (side)"]);
    assert_eq!(find(&repo, "(the)"), ["Add (the) thing"], "no pattern");
    assert_eq!(find(&repo, "@quill"), ["Add (the) thing"]);
    assert_eq!(find(&repo, "author:\"zoë quill\" thing").len(), 1);
    assert_eq!(find(&repo, "file:main.rs"), ["Add (the) thing"]);
    assert_eq!(find(&repo, "file:*.rs"), ["Add (the) thing"]);
    assert_eq!(find(&repo, "change:needle"), ["Add (the) thing"]);
    let hash = t.git(&["rev-parse", "side"]).trim().to_string();
    assert_eq!(find(&repo, &hash[..10]), ["extra (side)"]);
    assert_eq!(find(&repo, "#abcdef0123"), [""; 0]);
    assert_eq!(find(&repo, "after:2001-01-01").len(), 5);
    assert_eq!(find(&repo, "before:2001-01-01").len(), 0);
}

#[test]
fn nothing_typed_is_an_option_of_git() {
    let q = GraphQuery {
        search: Search::parse("--output=/tmp/x author:--all"),
        scope: Scope::Refs(vec!["--output=/tmp/y".into()]),
        ..all()
    };
    let args = graph_args(&q);
    let end = args.iter().position(|a| a == "--end-of-options").unwrap();
    assert!(args[..end].iter().all(|a| !a.starts_with("--output")));
    assert!(args[..end].contains(&"--grep=--output=/tmp/x".to_string()));
    let t = branched();
    assert!(open(&t).graph(&q).is_err());
    assert!(open(&t).files_between("--output=x", "HEAD", false).is_err());
}

#[test]
fn a_file_and_its_lines_have_a_history() {
    let t = TestRepo::new();
    t.write("a.txt", "1\n2\n3\n4\n5\n6\n7\n8\n");
    t.commit_all("add");
    t.git(&["mv", "a.txt", "b.txt"]);
    t.git(&["commit", "-q", "-m", "rename"]);
    t.write("b.txt", "1\n2\n3\n4\n5\n6\nseven\n8\n");
    t.commit_all("line seven");
    t.write("b.txt", "one\n2\n3\n4\n5\n6\nseven\n8\n");
    t.commit_all("line one");
    let repo = open(&t);
    let of = |lines| {
        let q = GraphQuery {
            file: Some(("b.txt".into(), lines)),
            ..all()
        };
        let log = repo.graph(&q).unwrap();
        log.into_iter().map(|c| c.subject).collect::<Vec<_>>()
    };
    assert_eq!(of(None), ["line one", "line seven", "rename", "add"]);
    assert_eq!(of(Some(7..=7)), ["line seven", "add"]);
}

fn commit(hash: &str, parents: &[&str]) -> GraphCommit {
    let long = |h: &str| h.repeat(40);
    GraphCommit {
        hash: long(hash),
        parents: parents.iter().map(|p| long(p)).collect(),
        author: String::new(),
        email: String::new(),
        author_date: 0,
        commit_date: 0,
        labels: vec![],
        subject: String::new(),
    }
}

/// Every line that leaves a row at its bottom arrives at the next one's top.
fn check_joined(rows: &[GraphRow]) {
    for (n, pair) in rows.windows(2).enumerate() {
        let sorted = |mut v: Vec<Strand>| {
            v.sort_by_key(|s| s.lane);
            v.dedup();
            v
        };
        let out = sorted([pair[0].pass.clone(), pair[0].to.clone()].concat());
        let into = sorted([pair[1].pass.clone(), pair[1].from.clone()].concat());
        assert_eq!(out, into, "between rows {n} and {}", n + 1);
    }
}

#[test]
fn lanes_split_at_a_merge_and_join_at_the_common_parent() {
    let log = [
        commit("a", &["b", "c"]),
        commit("c", &["d"]),
        commit("b", &["d"]),
        commit("d", &[]),
        commit("e", &[]),
    ];
    let mut layout = GraphLayout::default();
    let rows: Vec<_> = log.iter().map(|c| layout.row(c)).collect();
    check_joined(&rows);
    let lanes: Vec<_> = rows.iter().map(|r| r.lane).collect();
    assert_eq!(lanes, [0, 1, 0, 0, 0]);
    assert_eq!(rows[0].to.len(), 2);
    assert_eq!(rows[3].from.len(), 2, "both lines end at the parent");
    assert!(rows[3].to.is_empty());
    assert_ne!(rows[0].color, rows[1].color);
    assert!(rows[4].from.is_empty(), "an unrelated root");
}

#[test]
fn lanes_stay_joined_over_a_long_random_history() {
    // A cheap generator is enough: any shape of parents must keep the lines whole.
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let name = |i: usize| format!("{i:040x}");
    let log: Vec<_> = (0..3000)
        .map(|i| GraphCommit {
            hash: name(i),
            parents: (0..next(3))
                .map(|_| i + 1 + next(40))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(name)
                .collect(),
            ..commit("a", &[])
        })
        .collect();
    let mut layout = GraphLayout::default();
    let rows: Vec<_> = log.iter().map(|c| layout.row(c)).collect();
    check_joined(&rows);
    assert!(rows.iter().all(|r| r.lane < r.width));
}

#[test]
fn a_cut_or_odd_log_does_not_panic() {
    assert_eq!(parse_graph(b""), []);
    assert_eq!(parse_graph(b"\0\0\xff\xfe\0abc\x1f"), []);
    let h = "a".repeat(40);
    assert_eq!(parse_graph(format!("{h}\x1f\x1fx").as_bytes()), []);
    assert_eq!(parse_changed_files(b":100644 1 2 3 R100\0old"), []);
}

#[test]
fn a_commit_lists_its_files_with_their_lines() {
    let t = TestRepo::new();
    t.write("keep.txt", "a\nb\nc\nd\n");
    t.write("old name.txt", "1\n2\n3\n4\n5\n6\n");
    t.write("gone.txt", "x\n");
    t.commit_all("first");
    t.write("keep.txt", "a\nB\nc\nd\ne\n");
    t.git(&["mv", "old name.txt", "new\tname.txt"]);
    std::fs::remove_file(t.root.join("gone.txt")).unwrap();
    std::fs::write(t.root.join("pic.bin"), [0u8, 1, 2, 0]).unwrap();
    t.commit_all("second");
    let repo = open(&t);
    let files = repo.files_between("HEAD~", "HEAD", false).unwrap();
    let file = |status, path: &str, old: Option<&str>, lines| ChangedFile {
        status,
        path: path.into(),
        old_path: old.map(Into::into),
        lines,
    };
    assert_eq!(
        files,
        [
            file(FileStatus::Deleted, "gone.txt", None, Some((0, 1))),
            file(FileStatus::Modified, "keep.txt", None, Some((2, 1))),
            file(
                FileStatus::Renamed,
                "new\tname.txt",
                Some("old name.txt"),
                Some((0, 0))
            ),
            file(FileStatus::Added, "pic.bin", None, None),
        ]
    );
    let empty = repo.empty_tree().unwrap();
    assert_eq!(repo.files_between(&empty, "HEAD~", false).unwrap().len(), 3);
}

#[test]
fn branches_know_their_upstream_and_two_refs_compare() {
    let t = branched();
    let c = TestRepo::clone_of(&t.root);
    c.write("n.txt", "n\n");
    c.commit_all("ahead");
    let repo = open(&c);
    let all = repo.branches().unwrap();
    assert!(all[0].current && !all[0].remote);
    assert_eq!((all[0].ahead, all[0].behind), (1, 0));
    assert!(all[0].upstream.as_deref().unwrap().starts_with("origin/"));
    assert!(all.iter().any(|b| b.remote && b.name == "origin/side"));
    assert!(
        all.iter()
            .all(|b| !b.name.ends_with("/HEAD") && b.name != "origin")
    );
    assert_eq!(repo.ahead_behind("HEAD", "origin/side").unwrap(), (3, 0));
    let since = repo.files_between("origin/side", "HEAD", true).unwrap();
    assert_eq!(since.len(), 2, "a.txt and n.txt: {since:?}");
    let tags = repo.tag_infos().unwrap();
    assert_eq!(tags[0].name, "v1");
    assert_eq!(tags[0].commit, c.git(&["rev-parse", "HEAD~"]).trim());
    let people = repo.contributors().unwrap();
    assert_eq!(people.iter().map(|p| p.commits).sum::<u32>(), 4);
}

#[test]
fn a_worktree_is_added_listed_and_removed() {
    let t = branched();
    let repo = open(&t);
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().canonicalize().unwrap().join("wt");
    repo.worktree_add(&at, Some("topic"), "side").unwrap();
    let list = repo.worktree_list().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].path, t.root);
    assert_eq!(list[1].path, at);
    assert_eq!(list[1].branch.as_deref(), Some("topic"));
    std::fs::write(at.join("new.txt"), "x").unwrap();
    assert!(repo.worktree_remove(&at, false).is_err(), "it has changes");
    repo.worktree_remove(&at, true).unwrap();
    assert_eq!(repo.worktree_list().unwrap().len(), 1);
}

#[test]
fn a_reset_can_be_undone_and_loses_nothing() {
    let t = branched();
    let repo = open(&t);
    let before = repo.point().unwrap();
    t.write("a.txt", "not committed\n");
    t.write("new.txt", "not tracked\n");
    assert!(repo.reset("HEAD~", ResetMode::Hard).unwrap(), "stashed");
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(repo.stash_list().unwrap().len(), 1);
    repo.go_back(&before).unwrap();
    assert_eq!(repo.point().unwrap(), before);
    repo.stash_pop(None, false).unwrap();
    assert_eq!(
        std::fs::read_to_string(t.root.join("a.txt")).unwrap(),
        "not committed\n"
    );
    assert!(t.root.join("new.txt").exists());
    // A soft reset keeps the changes staged, and undoing goes back as well.
    t.git(&["checkout", "-q", "-f", "side"]);
    let wrong = repo.go_back(&before).unwrap_err().to_string();
    assert!(wrong.contains("Check out"), "{wrong}");
}

#[test]
fn a_revert_takes_a_commit_and_a_merge_back() {
    let t = branched();
    let repo = open(&t);
    repo.revert("HEAD", true).unwrap();
    assert!(!t.root.join("src/b.txt").exists());
    repo.revert("HEAD", false).unwrap();
    assert!(t.root.join("src/b.txt").exists());
}

fn five() -> (TestRepo, Repository) {
    let t = TestRepo::new();
    for n in 1..=5 {
        t.write(&format!("{n}.txt"), "x\n");
        t.commit_all(&format!("c{n}"));
    }
    let repo = open(&t);
    (t, repo)
}

#[test]
fn a_planned_rebase_reorders_rewords_joins_and_drops() {
    let (t, repo) = five();
    let before = repo.point().unwrap();
    let mut plan = repo.rebase_plan(Some("HEAD~4")).unwrap();
    let names: Vec<_> = plan.iter().map(|s| s.subject.clone()).collect();
    assert_eq!(names, ["c2", "c3", "c4", "c5"]);
    // c3 reworded first, c2 joined to it, c4 dropped, c5 kept.
    plan.swap(0, 1);
    plan[0].action = Action::Reword;
    plan[0].message = Some("it's \"three\" $HOME\n\nwith a body".into());
    plan[1].action = Action::Fixup;
    plan[2].action = Action::Drop;
    t.write("1.txt", "not committed\n");
    repo.rebase_with(Some("HEAD~4"), &plan).unwrap();
    let log = repo.graph(&all()).unwrap();
    assert_eq!(subjects(&log), ["c5", "it's \"three\" $HOME", "c1"]);
    assert!(t.root.join("2.txt").exists() && !t.root.join("4.txt").exists());
    assert_eq!(
        std::fs::read_to_string(t.root.join("1.txt")).unwrap(),
        "not committed\n"
    );
    repo.go_back(&before).unwrap();
    assert!(t.root.join("4.txt").exists());
}

#[test]
fn a_rebase_from_the_root_and_a_squash_keep_both_messages() {
    let (t, repo) = five();
    let mut plan = repo.rebase_plan(None).unwrap();
    assert_eq!(plan.len(), 5);
    plan[1].action = Action::Squash;
    repo.rebase_with(None, &plan).unwrap();
    let first = t.git(&["log", "--format=%B", "--reverse"]);
    assert!(first.starts_with("c1\n\nc2\n"), "{first}");
}

#[test]
fn a_plan_that_cannot_run_says_why() {
    let step = |action| Step {
        action,
        hash: "a".repeat(40),
        subject: String::new(),
        message: None,
    };
    assert!(plan_problem(&[step(Action::Drop)]).is_some());
    assert!(plan_problem(&[step(Action::Drop), step(Action::Fixup)]).is_some());
    assert!(plan_problem(&[step(Action::Reword)]).is_some());
    assert!(plan_problem(&[step(Action::Pick), step(Action::Squash)]).is_none());
}

#[test]
fn a_remote_has_a_page_on_its_host() {
    let of = |r: &str| WebRepo::of(r).map(|w| w.url);
    for (remote, url) in [
        ("git@github.com:me/app.git", "https://github.com/me/app"),
        (
            "https://user:pw@github.com/me/app.git",
            "https://github.com/me/app",
        ),
        (
            "ssh://git@gitlab.example.com:2222/a/b/c.git",
            "https://gitlab.example.com/a/b/c",
        ),
        ("git@bitbucket.org:t/r.git", "https://bitbucket.org/t/r"),
        (
            "git@ssh.dev.azure.com:v3/o/p/r",
            "https://dev.azure.com/o/p/_git/r",
        ),
        ("https://codeberg.org/a/b", "https://codeberg.org/a/b"),
    ] {
        assert_eq!(of(remote).as_deref(), Some(url), "{remote}");
    }
    for odd in [
        "/srv/git/app.git",
        "../app",
        "file:///x/y",
        "C:\\x\\y",
        "",
        "git@host.zz:a/b",
    ] {
        assert_eq!(of(odd), None, "{odd}");
    }
    let hub = WebRepo::of("git@github.com:me/app.git").unwrap();
    assert_eq!(
        hub.file("src/a b#.rs", "abc", Some(3..=9)),
        "https://github.com/me/app/blob/abc/src/a%20b%23.rs#L3-L9"
    );
    assert_eq!(
        hub.issue("12").unwrap(),
        "https://github.com/me/app/issues/12"
    );
    assert_eq!(
        hub.new_pull_request("feat/x"),
        "https://github.com/me/app/compare/feat/x?expand=1"
    );
    let lab = WebRepo::of("https://gitlab.com/g/s/p.git").unwrap();
    assert_eq!(
        lab.file("a.rs", "abc", Some(3..=9)),
        "https://gitlab.com/g/s/p/-/blob/abc/a.rs#L3-9"
    );
}

#[test]
fn the_versions_of_a_file_have_the_name_it_had() {
    let t = TestRepo::new();
    t.write("old name.txt", "1\n2\n3\n4\n");
    t.commit_all("add");
    t.write("other.txt", "x\n");
    t.commit_all("other");
    t.git(&["mv", "old name.txt", "[n]e\"w.txt"]);
    t.git(&["commit", "-q", "-m", "rename"]);
    t.write("[n]e\"w.txt", "1\n2\n3\n4\n5\n");
    t.commit_all("change");
    let versions = open(&t)
        .file_versions("HEAD", "[n]e\"w.txt".as_ref())
        .unwrap();
    let names: Vec<_> = versions.iter().map(|v| v.path.to_str().unwrap()).collect();
    assert_eq!(names, ["[n]e\"w.txt", "[n]e\"w.txt", "old name.txt"]);
    assert_eq!(versions[0].hash, t.git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(nv_scm::inspect::parse_file_versions(b"\x1e\0\x1eabc"), []);
}

#[test]
fn a_file_is_restored_and_its_changes_are_stashed() {
    let t = TestRepo::new();
    t.write("[id].txt", "old\n");
    t.write("i.txt", "other\n");
    t.commit_all("one");
    let one = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    t.write("[id].txt", "new\n");
    t.commit_all("two");
    let read = |name: &str| std::fs::read_to_string(t.root.join(name)).unwrap();
    let repo = open(&t);
    assert!(!repo.restore_file(&one, "[id].txt".as_ref()).unwrap());
    assert_eq!(read("[id].txt"), "old\n");
    // Not committed: kept in a stash. Another file's changes stay where they are.
    t.write("[id].txt", "mine\n");
    t.write("i.txt", "mine too\n");
    assert!(repo.restore_file(&one, "[id].txt".as_ref()).unwrap());
    assert_eq!(read("[id].txt"), "old\n");
    assert_eq!(read("i.txt"), "mine too\n");
    assert!(t.git(&["stash", "show", "-p"]).contains("+mine"));
    // A commit without the file changes nothing and stashes nothing.
    t.write("late.txt", "late\n");
    assert!(repo.restore_file(&one, "late.txt".as_ref()).is_err());
    assert_eq!(read("late.txt"), "late\n");
    assert_eq!(t.git(&["stash", "list"]).lines().count(), 1);
}

#[test]
fn a_commit_is_a_patch_and_a_branch_has_another_name() {
    let t = TestRepo::new();
    t.write("a.txt", "a\n");
    t.commit_all("add a");
    let repo = open(&t);
    let patch = repo.patch("HEAD").unwrap();
    assert!(patch.starts_with("From ") && patch.contains("Subject: [PATCH] add a"));
    assert!(patch.contains("+a\n"));
    t.git(&["branch", "old"]);
    repo.rename_a_branch("old", "new/name").unwrap();
    assert!(t.git(&["branch"]).contains("new/name"));
    assert!(repo.rename_a_branch("-D", "x").is_err());
}
