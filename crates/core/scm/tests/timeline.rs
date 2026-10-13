//! A file's git log for the Timeline, against real repositories.
mod support;

use nv_scm::{
    Repository,
    timeline::{LogFileOptions, ShortStat, parse_log},
};
use support::TestRepo;

fn repo_with(files: &[(&str, &str, &str)]) -> (TestRepo, Repository) {
    let t = TestRepo::new();
    for (name, text, msg) in files {
        t.write(name, text);
        t.commit_all(msg);
    }
    let repo = Repository::discover(&t.root).unwrap().unwrap();
    (t, repo)
}

fn opts() -> LogFileOptions {
    LogFileOptions {
        follow: true,
        short_stats: true,
        ..Default::default()
    }
}

#[test]
fn commits_of_a_file_follow_renames() {
    let (t, repo) = repo_with(&[
        ("a.txt", "one\ntwo\nthree\n", "add a"),
        ("b.txt", "x\n", "add b"),
    ]);
    t.git(&["mv", "a.txt", "c.txt"]);
    t.git(&["commit", "-q", "-m", "rename a to c"]);
    let path = t.root.join("c.txt");
    let followed = repo.log_file(&path, &opts()).unwrap();
    let subjects: Vec<_> = followed.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(subjects, ["rename a to c", "add a"]);
    let plain = repo
        .log_file(
            &path,
            &LogFileOptions {
                follow: false,
                ..opts()
            },
        )
        .unwrap();
    assert_eq!(
        plain.len(),
        1,
        "without --follow the history stops at the rename"
    );
}

#[test]
fn parses_message_with_blank_lines_and_unicode_authors() {
    let t = TestRepo::new();
    t.git(&["config", "user.name", "Zoë Ñandú"]);
    t.write("a.txt", "1\n");
    t.git(&["add", "-A"]);
    t.git(&["commit", "-q", "-m", "subject\n\nbody line\n\nmore body"]);
    let repo = Repository::discover(&t.root).unwrap().unwrap();
    let log = repo.log_file(&t.root.join("a.txt"), &opts()).unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].author_name, "Zoë Ñandú");
    assert_eq!(log[0].author_email, "test@example.com");
    assert_eq!(log[0].message, "subject\n\nbody line\n\nmore body");
    assert_eq!(log[0].hash.len(), 40);
    assert!(log[0].parents.is_empty());
    assert!(log[0].commit_date > 0 && log[0].author_date > 0);
}

#[test]
fn short_stat_is_parsed_and_may_be_absent() {
    let (t, repo) = repo_with(&[
        ("a.txt", "a\nb\nc\n", "first"),
        ("a.txt", "a\nB\nc\nd\n", "second"),
    ]);
    let log = repo.log_file(&t.root.join("a.txt"), &opts()).unwrap();
    assert_eq!(
        log[0].short_stat,
        Some(ShortStat {
            files: 1,
            insertions: 2,
            deletions: 1
        })
    );
    assert_eq!(
        log[1].short_stat,
        Some(ShortStat {
            files: 1,
            insertions: 3,
            deletions: 0
        })
    );
    // A mode change has no line counts: the stat is files only, or none at all.
    t.git(&["update-index", "--chmod=+x", "a.txt"]);
    t.git(&["commit", "-q", "-m", "mode"]);
    let log = repo.log_file(&t.root.join("a.txt"), &opts()).unwrap();
    assert_eq!(log[0].message, "mode");
    let stat = log[0].short_stat.unwrap_or_default();
    assert_eq!((stat.insertions, stat.deletions), (0, 0));
    let none = repo
        .log_file(
            &t.root.join("a.txt"),
            &LogFileOptions {
                short_stats: false,
                ..opts()
            },
        )
        .unwrap();
    assert!(none.iter().all(|e| e.short_stat.is_none()));
}

#[test]
fn hash_starts_the_log_at_the_cursor_and_max_entries_limits_it() {
    let (t, repo) = repo_with(&[
        ("a.txt", "1\n", "one"),
        ("a.txt", "2\n", "two"),
        ("a.txt", "3\n", "three"),
    ]);
    let path = t.root.join("a.txt");
    let all = repo.log_file(&path, &opts()).unwrap();
    assert_eq!(all.len(), 3);
    let from_second = repo
        .log_file(
            &path,
            &LogFileOptions {
                hash: Some(all[1].hash.clone()),
                ..opts()
            },
        )
        .unwrap();
    assert_eq!(
        from_second
            .iter()
            .map(|e| e.message.as_str())
            .collect::<Vec<_>>(),
        ["two", "one"]
    );
    let two = repo
        .log_file(
            &path,
            &LogFileOptions {
                max_entries: Some(2),
                ..opts()
            },
        )
        .unwrap();
    assert_eq!(two.len(), 2);
}

#[test]
fn an_empty_repository_gives_an_empty_list() {
    let t = TestRepo::new();
    t.write("a.txt", "x\n");
    let repo = Repository::discover(&t.root).unwrap().unwrap();
    assert!(
        repo.log_file(&t.root.join("a.txt"), &opts())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_empty_tree_and_a_file_at_a_commit() {
    let (t, repo) = repo_with(&[("a.txt", "one\n", "one"), ("a.txt", "two\n", "two")]);
    assert_eq!(
        repo.empty_tree().unwrap(),
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    );
    let log = repo.log_file(&t.root.join("a.txt"), &opts()).unwrap();
    let old = repo.show_at(&log[1].hash, &t.root.join("a.txt")).unwrap();
    assert_eq!(old.as_deref(), Some(&b"one\n"[..]));
    assert_eq!(
        repo.show_at(&log[1].hash, &t.root.join("nope.txt"))
            .unwrap(),
        None
    );
    // The empty tree holds no file.
    assert_eq!(
        repo.show_at(&repo.empty_tree().unwrap(), &t.root.join("a.txt"))
            .unwrap(),
        None
    );
}

#[test]
fn garbage_input_never_panics() {
    for input in [
        &b""[..],
        b"\0\0\0",
        b"not a log",
        b"0123456789012345678901234567890123456789\nonly a name",
        b"0123456789012345678901234567890123456789\na\nb\nx\ny\n\n\nmsg\0\n 1 file changed",
        b"\n 3 files changed, 1 insertion(+)\n",
        &[0xff, 0xfe, 0x00, 0x0a],
    ] {
        let _ = parse_log(input);
    }
    let stat = parse_log(
        b"0123456789012345678901234567890123456789\na\nb\n5\n6\n\n\nmsg\n\0\n 2 files changed, 1 insertion(+), 4 deletions(-)\n",
    );
    assert_eq!(stat.len(), 1);
    assert_eq!(stat[0].message, "msg");
    assert_eq!(
        stat[0].short_stat,
        Some(ShortStat {
            files: 2,
            insertions: 1,
            deletions: 4
        })
    );
}

#[test]
fn a_commit_is_read_by_its_hash_alone_with_the_totals_of_the_whole_commit() {
    let (t, repo) = repo_with(&[("a.txt", "one\ntwo\nthree\n", "add a")]);
    // The count below needs rename detection: pin it in the repository's own config, whatever
    // the user's or the global config says.
    t.git(&["config", "diff.renames", "true"]);
    // One commit that renames a file and adds another: a pathspec on either file would cut
    // the totals, and one on the new name would not find the commit before the rename.
    t.git(&["mv", "a.txt", "c.txt"]);
    t.write("d.txt", "x\ny\n");
    t.git(&["add", "-A"]);
    t.git(&["commit", "-q", "-m", "rename and add"]);
    let hash = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    let first = t
        .git(&["rev-list", "--max-parents=0", "HEAD"])
        .trim()
        .to_string();
    let entry = repo
        .commit_by_hash(&hash)
        .unwrap()
        .expect("the commit is known");
    assert_eq!(entry.hash, hash);
    assert_eq!(entry.message, "rename and add");
    // The rename is no change of lines; the new file adds two.
    assert_eq!(entry.short_stat.map(|s| s.insertions), Some(2));
    // A commit from before the rename resolves too (a path log of `c.txt` skips it).
    let old = repo
        .commit_by_hash(&first)
        .unwrap()
        .expect("the old commit");
    assert_eq!(old.message, "add a");
    // A hash git does not know is not a commit (an error or none), and never read as a path.
    if let Ok(entry) = repo.commit_by_hash(&"0".repeat(40)) {
        assert!(entry.is_none());
    }
}

#[test]
fn the_commit_arguments_end_with_a_separator_after_the_hash() {
    let args: Vec<String> = nv_scm::timeline::commit_args("abc")
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(&args[args.len() - 2..], ["abc", "--"]);
    // The extension's `getCommit`: `show -s --decorate=full --shortstat`.
    for want in ["show", "-s", "--decorate=full", "--shortstat"] {
        assert!(args.contains(&want.to_string()), "{want}: {args:?}");
    }
    assert!(!args.contains(&"log".to_string()));
}

#[test]
fn a_merge_commit_has_its_line_totals() {
    let (t, repo) = repo_with(&[("f", "a\nb\nc\n", "base")]);
    t.git(&["checkout", "-q", "-b", "side"]);
    t.write("f", "a\nb\nc\nside\n");
    t.commit_all("side");
    t.git(&["checkout", "-q", "main"]);
    t.write("f", "main\na\nb\nc\n");
    t.commit_all("main change");
    t.git(&["merge", "-q", "side", "-m", "the merge"]);
    let hash = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    let entry = repo.commit_by_hash(&hash).unwrap().expect("the merge");
    assert_eq!(entry.message, "the merge");
    assert_eq!(entry.parents.len(), 2);
    // `log -n1 --shortstat` prints no totals for a merge; `show` does.
    let stat = entry.short_stat.expect("a merge has totals");
    assert_eq!((stat.files, stat.insertions), (1, 1));
}
