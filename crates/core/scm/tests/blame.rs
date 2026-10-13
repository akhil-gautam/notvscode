#![allow(clippy::single_range_in_vec_init)]
mod support;

use nv_scm::Repository;
use nv_scm::blame::{BlameHunk, BlameIndex, format_template, parse_incremental};
use support::TestRepo;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn block(hash: &str, original: u32, line: u32, count: u32, first: bool, subject: &str) -> String {
    let mut s = format!("{hash} {original} {line} {count}\n");
    if first {
        s += &format!(
            "author Ann\nauthor-mail <ann@example.com>\nauthor-time 1700000000\nauthor-tz +0000\n\
             committer Ann\ncommitter-mail <ann@example.com>\ncommitter-time 1700000000\n\
             committer-tz +0000\nsummary {subject}\nboundary\n"
        );
    }
    s + "filename a.txt\n"
}

#[test]
fn parses_the_incremental_format_into_hunks_with_ranges() {
    let out = block(A, 1, 1, 2, true, "first") + &block(B, 1, 3, 1, true, "second");
    let hunks = parse_incremental(&out);
    assert_eq!(hunks.len(), 2);
    assert_eq!(hunks[0].hash, A);
    assert_eq!(hunks[0].author_name, "Ann");
    assert_eq!(hunks[0].author_email, "ann@example.com");
    assert_eq!(hunks[0].author_time, 1_700_000_000);
    assert_eq!(hunks[0].summary, "first");
    // Rows are 0-based, end exclusive: final lines 1-2 are rows 0..2.
    assert_eq!(hunks[0].ranges, vec![0..2]);
    assert_eq!(hunks[1].ranges, vec![2..3]);
}

#[test]
fn repeated_commits_merge_their_ranges() {
    let out = block(A, 1, 1, 1, true, "first")
        + &block(B, 1, 2, 1, true, "second")
        + &block(A, 3, 3, 2, false, "");
    let hunks = parse_incremental(&out);
    assert_eq!(hunks.len(), 2);
    assert_eq!(hunks[0].ranges, vec![0..1, 2..4]);
    assert_eq!(hunks[0].summary, "first");
}

#[test]
fn truncated_or_garbage_input_never_panics() {
    let full = block(A, 1, 1, 2, true, "first");
    for cut in 0..full.len() {
        let _ = parse_incremental(&full[..cut]);
    }
    for junk in [
        "",
        "\n\n",
        "zzzz",
        &"a".repeat(40),
        &format!("{A} x y z\nfilename f"),
        "\u{0}\u{1}",
    ] {
        let _ = parse_incremental(junk);
    }
    // Cut inside the closing `filename` line, the block is never complete.
    assert!(parse_incremental(&full[..full.len() - "name a.txt\n".len()]).is_empty());
}

fn hunk() -> BlameHunk {
    BlameHunk {
        hash: A.into(),
        author_name: "Ann".into(),
        author_email: "ann@example.com".into(),
        author_time: 1_700_000_000,
        summary: "Fix the thing".into(),
        ranges: vec![0..1],
    }
}

#[test]
fn templates_substitute_every_variable() {
    let h = hunk();
    let now = 1_700_000_000 + 5 * 60;
    let t = |s: &str, short| format_template(s, &h, short, now);
    assert_eq!(t("${hashShort}", 7), "aaaaaaa");
    assert_eq!(t("${hashShort}", 12), "aaaaaaaaaaaa");
    assert_eq!(t("${hash}", 7), A);
    assert_eq!(
        t("${subject}, ${authorName} <${authorEmail}>", 7),
        "Fix the thing, Ann <ann@example.com>"
    );
    // An unknown variable and a lone `${` stay as written.
    assert_eq!(t("${x} ${authorName} ${", 7), "${x} Ann ${");
    assert!(!t("${authorDate}", 7).is_empty());
}

#[test]
fn author_date_ago_uses_the_existing_from_now() {
    let h = hunk();
    assert_eq!(
        format_template("${authorDateAgo}", &h, 7, 1_700_000_000 + 5 * 60),
        "5 minutes ago"
    );
    assert_eq!(
        format_template("${authorDateAgo}", &h, 7, 1_700_000_010),
        "now"
    );
}

#[test]
fn a_long_subject_is_cut_to_fifty_characters() {
    let mut h = hunk();
    h.summary = "x".repeat(60);
    assert_eq!(
        format_template("${subject}", &h, 7, 0),
        format!("{}…", "x".repeat(50))
    );
    h.summary = "y".repeat(50);
    assert_eq!(format_template("${subject}", &h, 7, 0), "y".repeat(50));
}

#[test]
fn the_index_finds_a_rows_hunk_by_bisection() {
    let mut a = hunk();
    a.ranges = vec![0..2, 5..6];
    let mut b = hunk();
    b.hash = B.into();
    b.ranges = vec![2..5];
    let index = BlameIndex::new(&[a, b]);
    let at: Vec<Option<usize>> = (0..8).map(|r| index.hunk_at(r)).collect();
    assert_eq!(
        at,
        vec![
            Some(0),
            Some(0),
            Some(1),
            Some(1),
            Some(1),
            Some(0),
            None,
            None
        ]
    );
    assert!(BlameIndex::default().hunk_at(0).is_none());
}

fn open(repo: &TestRepo) -> Repository {
    Repository::discover(&repo.root).unwrap().unwrap()
}

#[test]
fn blame_of_a_two_commit_file_attributes_lines() {
    let repo = TestRepo::new();
    let path = repo.write("a.txt", "one\ntwo\n");
    repo.commit_all("first commit");
    repo.write("a.txt", "one\ntwo\nthree\n");
    repo.git(&[
        "-c",
        "user.name=Bob",
        "commit",
        "-q",
        "-a",
        "-m",
        "second commit",
        "--author=Bob <bob@example.com>",
    ]);
    let hunks = open(&repo).blame(&path, None, false).unwrap().unwrap();
    assert_eq!(hunks.len(), 2);
    let first = hunks.iter().find(|h| h.summary == "first commit").unwrap();
    let second = hunks.iter().find(|h| h.summary == "second commit").unwrap();
    assert_eq!(first.author_name, "Test");
    assert_eq!(first.ranges, vec![0..2]);
    assert_eq!(second.author_name, "Bob");
    assert_eq!(second.ranges, vec![2..3]);
    // At an older revision the file had two lines.
    let old = open(&repo)
        .blame(&path, Some("HEAD~1"), false)
        .unwrap()
        .unwrap();
    assert_eq!(old.len(), 1);
}

#[test]
fn an_untracked_file_is_none() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let path = repo.write("b.txt", "new\n");
    assert!(open(&repo).blame(&path, None, false).unwrap().is_none());
}

#[test]
fn ignore_whitespace_passes_w() {
    let repo = TestRepo::new();
    let path = repo.write("a.txt", "one\ntwo\n");
    repo.commit_all("first");
    repo.write("a.txt", "one\n  two\n");
    repo.commit_all("indent");
    let r = open(&repo);
    let plain = r.blame(&path, None, false).unwrap().unwrap();
    assert!(plain.iter().any(|h| h.summary == "indent"));
    let ignoring = r.blame(&path, None, true).unwrap().unwrap();
    assert!(
        ignoring.iter().all(|h| h.summary == "first"),
        "{ignoring:?}"
    );
}

#[test]
fn the_subject_is_cut_at_fifty_utf16_units() {
    // Each astral character is two units: 25 fit.
    let mut h = hunk();
    h.summary = "\u{1F41B}".repeat(30);
    assert_eq!(
        format_template("${subject}", &h, 7, 0),
        format!("{}…", "\u{1F41B}".repeat(25))
    );
    h.summary = format!("{}{}", "x".repeat(49), "\u{1F41B}");
    assert_eq!(
        format_template("${subject}", &h, 7, 0),
        format!("{}…", "x".repeat(49))
    );
}
