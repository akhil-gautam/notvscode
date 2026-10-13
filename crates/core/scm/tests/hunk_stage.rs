mod support;

use nv_scm::hunk_stage::{
    LineChange, Sel, apply_line_changes, change_range, invert, line_changes, selected_changes,
    unselected_changes, widen,
};
use nv_scm::{Repository, Rev, Status};
use proptest::prelude::*;
use support::TestRepo;

fn c(os: u32, oe: u32, ms: u32, me: u32) -> LineChange {
    LineChange {
        original_start: os,
        original_end: oe,
        modified_start: ms,
        modified_end: me,
    }
}

#[test]
fn line_changes_find_modifications_insertions_and_deletions() {
    // A modified line, then an inserted one after the last, as ILineChange.
    assert_eq!(
        line_changes("a\nb\nc\n", "a\nB\nc\nd\n"),
        vec![c(2, 2, 2, 2), c(3, 0, 4, 4)]
    );
    // A deleted line: the modified side is empty, at the line it follows.
    assert_eq!(line_changes("a\nb\nc\n", "a\nc\n"), vec![c(2, 2, 1, 0)]);
    assert!(line_changes("a\n", "a\n").is_empty());
}

#[test]
fn apply_line_changes_with_all_changes_gives_the_modified_text() {
    let (o, m) = ("a\nb\nc\nd\ne\n", "a\nB\nc\nd\nE\nf\n");
    assert_eq!(apply_line_changes(o, m, &line_changes(o, m)), m);
}

#[test]
fn apply_line_changes_with_none_gives_the_original() {
    let (o, m) = ("a\nb\nc\n", "a\nB\nc\nd\n");
    assert_eq!(apply_line_changes(o, m, &[]), o);
}

#[test]
fn apply_a_subset_of_changes() {
    let o = "1\n2\n3\n4\n5\n6\n7\n";
    let m = "1\nB\n3\n4\nE\n6\n7\nG\n";
    let all = line_changes(o, m);
    assert_eq!(all.len(), 3);
    assert_eq!(
        apply_line_changes(o, m, &all[1..2]),
        "1\n2\n3\n4\nE\n6\n7\n"
    );
    assert_eq!(
        apply_line_changes(o, m, &[all[0], all[2]]),
        "1\nB\n3\n4\n5\n6\n7\nG\n"
    );
}

#[test]
fn crlf_and_missing_final_newline_are_preserved() {
    let (o, m) = ("a\r\nb\r\nc", "a\r\nB\r\nc");
    assert_eq!(apply_line_changes(o, m, &line_changes(o, m)), m);
    let (o, m) = ("a\nb", "a\nb\nc");
    assert_eq!(apply_line_changes(o, m, &line_changes(o, m)), m);
    let (o, m) = ("a\nb\nc", "a\nb");
    assert_eq!(apply_line_changes(o, m, &line_changes(o, m)), m);
    let (o, m) = ("a\nb\n", "a\nb");
    assert_eq!(apply_line_changes(o, m, &line_changes(o, m)), m);
}

fn text() -> impl Strategy<Value = String> {
    (prop::collection::vec("[abc]{0,2}", 0..9), any::<bool>())
        .prop_map(|(lines, eol)| lines.join("\n") + if eol { "\n" } else { "" })
}

proptest! {
    #[test]
    fn any_pair_of_texts_gives_consistent_changes(o in text(), m in text()) {
        let changes = line_changes(&o, &m);
        prop_assert_eq!(apply_line_changes(&o, &m, &changes), m.clone());
        prop_assert_eq!(apply_line_changes(&o, &m, &[]), o.clone());
        // Inverting every change and applying them the other way round gives `o` back.
        let back: Vec<LineChange> = changes.iter().copied().map(invert).collect();
        prop_assert_eq!(apply_line_changes(&m, &o, &back), o);
    }

    /// Selecting any line never panics, and selecting every line stages the whole text.
    #[test]
    fn any_selection_of_lines_is_handled(o in text(), m in text(), row in 0u32..12) {
        let changes = line_changes(&o, &m);
        let one = selected_changes(&m, &changes, &[((row, 0), (row, 1))]);
        let _ = apply_line_changes(&o, &m, &one);
        let last = m.split('\n').count() as u32;
        let all = selected_changes(&m, &changes, &[((0, 0), (last, 0))]);
        prop_assert_eq!(apply_line_changes(&o, &m, &all), m.clone());
        let _ = unselected_changes(&m, &changes, &[((row, 0), (row, 1))]);
    }
}

fn line(l: u32) -> Sel {
    ((l, 0), (l, 0))
}

#[test]
fn selected_changes_cut_a_change_down_to_the_selected_lines() {
    // Lines 2-4 of the modified text were rewritten (3 lines for 3 lines).
    let m = "a\nB\nC\nD\ne\n";
    let changes = [c(2, 4, 2, 4)];
    // Selecting only line 3 (row 2) takes that one line of the change, and the matching
    // original line, since both sides have as many lines.
    assert_eq!(
        selected_changes(m, &changes, &[line(2)]),
        vec![c(3, 3, 3, 3)]
    );
    // Selecting outside the change takes nothing.
    assert!(selected_changes(m, &changes, &[line(0)]).is_empty());
    assert!(selected_changes(m, &changes, &[line(4)]).is_empty());
    // With unequal counts the whole original block is replaced by the selected lines only.
    let changes = [c(2, 2, 2, 4)];
    assert_eq!(
        selected_changes(m, &changes, &[line(2)]),
        vec![c(2, 2, 3, 3)]
    );
}

#[test]
fn a_pure_insertion_after_other_lines_can_be_selected() {
    // Line 5 was added after line 4: the original side is empty (end 0) after a start of 4,
    // a negative length that must not overflow.
    let m = "a\nb\nc\nd\ne\n";
    let changes = [c(4, 0, 5, 5)];
    assert_eq!(
        selected_changes(m, &changes, &[line(4)]),
        vec![c(4, 0, 5, 5)]
    );
}

#[test]
fn a_deletion_is_staged_whole_when_a_selection_touches_either_side() {
    // "b" was deleted between a and c: the change is at the line break after row 0.
    let m = "a\nc\nd\n";
    let del = [c(2, 2, 1, 0)];
    assert_eq!(selected_changes(m, &del, &[line(0)]), del.to_vec());
    assert_eq!(selected_changes(m, &del, &[line(1)]), del.to_vec());
    assert!(selected_changes(m, &del, &[line(2)]).is_empty());
}

#[test]
fn widening_merges_adjacent_lines_and_shrinks_overlaps_like_the_bundle() {
    let m = "aaaa\nbbbb\ncccc\ndddd\n";
    // Rows 0 and 1 touch: one range over both lines.
    assert_eq!(
        widen(m, &[((0, 2), (0, 3)), ((1, 1), (1, 1))]),
        vec![((0, 0), (1, 4))]
    );
    // Rows 0 and 2 do not.
    assert_eq!(
        widen(m, &[((0, 1), (0, 1)), ((2, 1), (2, 1))]),
        vec![((0, 0), (0, 4)), ((2, 0), (2, 4))]
    );
    assert_eq!(change_range(m, &c(1, 1, 1, 2)), ((0, 0), (1, 4)));
}

#[test]
fn revert_keeps_the_changes_no_selection_touches() {
    let m = "a\nB\nc\nd\nE\n";
    let changes = [c(2, 2, 2, 2), c(5, 5, 5, 5)];
    // A cursor on the second change: the first one stays, to be applied.
    assert_eq!(
        unselected_changes(m, &changes, &[((4, 1), (4, 1))]),
        Some(vec![changes[0]])
    );
    // A cursor on neither: nothing is selected.
    assert_eq!(unselected_changes(m, &changes, &[((2, 0), (2, 0))]), None);
    // Both touched: nothing is kept, everything is reverted.
    assert_eq!(
        unselected_changes(m, &changes, &[((1, 0), (4, 1))]),
        Some(vec![])
    );
}

fn open(repo: &TestRepo) -> Repository {
    Repository::discover(&repo.root).unwrap().unwrap()
}

#[test]
fn stage_content_updates_the_index_without_touching_the_working_tree() {
    let repo = TestRepo::new();
    let path = repo.write("run.sh", "one\ntwo\n");
    repo.git(&["update-index", "--add", "--chmod=+x", "run.sh"]);
    repo.git(&["commit", "-q", "-m", "first"]);
    repo.write("run.sh", "one\nTWO\n");
    let r = open(&repo);
    r.stage_content(&path, b"one\nTWO\n").unwrap();
    assert_eq!(
        r.show(Rev::Index, &path).unwrap().as_deref(),
        Some(&b"one\nTWO\n"[..])
    );
    // The working file is as it was, and the executable bit stayed.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\nTWO\n");
    assert!(
        repo.git(&["ls-files", "--stage", "run.sh"])
            .starts_with("100755")
    );
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexModified);
    // Staging text that differs from the working file leaves the working one modified.
    r.stage_content(&path, b"one\nthree\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\nTWO\n");
    assert_eq!(
        r.show(Rev::Index, &path).unwrap().as_deref(),
        Some(&b"one\nthree\n"[..])
    );
}

#[test]
fn stage_a_new_file_uses_100644() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.commit_all("first");
    let path = repo.write("new.txt", "fresh\n");
    let r = open(&repo);
    r.stage_content(&path, b"fresh\n").unwrap();
    assert!(
        repo.git(&["ls-files", "--stage", "new.txt"])
            .starts_with("100644")
    );
    assert_eq!(r.state().unwrap().index[0].status, Status::IndexAdded);
}

#[test]
fn staging_before_the_first_commit_adds_the_file() {
    let repo = TestRepo::new();
    let path = repo.write("a.txt", "one\n");
    let r = open(&repo);
    r.stage_content(&path, b"one\n").unwrap();
    assert!(
        repo.git(&["ls-files", "--stage", "a.txt"])
            .starts_with("100644")
    );
}

#[test]
fn a_path_outside_the_repository_is_an_error() {
    let repo = TestRepo::new();
    let r = open(&repo);
    assert!(
        r.stage_content(std::path::Path::new("/nonexistent/x"), b"x")
            .is_err()
    );
}
