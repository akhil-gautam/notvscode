use nv_review::{
    FileReview, Opaque, ReviewSet,
    inline::{
        InlineHunk, RowMap, hunk_at, layout, navigate, nearest, next_in_file, previous_in_file,
    },
};
use std::path::{Path, PathBuf};

fn file(path: &str, baseline: Option<&str>, current: Option<&str>) -> FileReview {
    FileReview {
        path: PathBuf::from(path),
        baseline: baseline.map(str::to_string),
        current: current.map(str::to_string),
        opaque: None,
    }
}

#[test]
fn layout_of_a_replacement() {
    let f = file("a.rs", Some("a\nb\nc\n"), Some("a\nB\nc\n"));
    assert_eq!(
        layout(&f, None),
        vec![InlineHunk {
            index: 0,
            added: 1..2,
            removed: vec!["b".into()],
            anchor: 0,
        }]
    );
}

#[test]
fn layout_of_an_insertion_has_no_removed_block() {
    let f = file("a.rs", Some("a\nb\nc\n"), Some("a\nx\ny\nb\nc\n"));
    assert_eq!(
        layout(&f, None),
        vec![InlineHunk {
            index: 0,
            added: 1..3,
            removed: vec![],
            anchor: 0,
        }]
    );
}

#[test]
fn layout_of_a_deletion_is_empty_added() {
    let f = file("a.rs", Some("a\nb\nc\n"), Some("a\nc\n"));
    assert_eq!(
        layout(&f, None),
        vec![InlineHunk {
            index: 0,
            added: 1..1,
            removed: vec!["b".into()],
            anchor: 0,
        }]
    );
}

#[test]
fn a_hunk_at_row_zero_anchors_on_row_zero() {
    let f = file("a.rs", Some("a\nb\n"), Some("A\nb\n"));
    assert_eq!(
        layout(&f, None),
        vec![InlineHunk {
            index: 0,
            added: 0..1,
            removed: vec!["a".into()],
            anchor: 0,
        }]
    );
}

#[test]
fn crlf_lines_are_stripped_of_endings() {
    let f = file("a.rs", Some("a\r\nb\r\nc\r\n"), Some("a\r\nB\r\nc\r\n"));
    let hunks = layout(&f, None);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].removed, vec!["b".to_string()]);
    assert!(!hunks[0].removed[0].contains('\r'));
}

#[test]
fn live_text_shifts_rows() {
    let f = file("a.rs", Some("a\nb\nc\nd\ne\n"), Some("a\nB\nc\nD\ne\n"));
    let live = "top1\ntop2\na\nB\nc\nD\ne\n";
    let hunks = layout(&f, Some(live));
    assert_eq!(
        hunks,
        vec![
            InlineHunk {
                index: 0,
                added: 3..4,
                removed: vec!["b".into()],
                anchor: 2,
            },
            InlineHunk {
                index: 1,
                added: 5..6,
                removed: vec!["d".into()],
                anchor: 4,
            },
        ]
    );
}

#[test]
fn a_hunk_the_user_edited_is_left_out() {
    let f = file("a.rs", Some("a\nb\nc\nd\ne\n"), Some("a\nB\nc\nD\ne\n"));
    let live = "a\nB_user\nc\nD\ne\n";
    let hunks = layout(&f, Some(live));
    assert_eq!(
        hunks,
        vec![InlineHunk {
            index: 1,
            added: 3..4,
            removed: vec!["d".into()],
            anchor: 2,
        }]
    );
}

#[test]
fn a_hunk_with_rewritten_context_is_left_out() {
    let f = file(
        "a.rs",
        Some("a\nb\nc\nd\ne\nf\n"),
        Some("a\nB\nc\nd\nE\nf\n"),
    );
    // User rewrote the context line right before hunk 0 ("a" -> "AA"); hunk 1 stays intact.
    let live = "AA\nB\nc\nd\nE\nf\n";
    let hunks = layout(&f, Some(live));
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].index, 1);
    assert_eq!(hunks[0].added, 4..5);
}

#[test]
fn rowmap_identity_and_none() {
    let id = RowMap::new("a\nb\nc\n", "a\nb\nc\n");
    assert!(id.is_identity());
    assert_eq!(id.map(0), Some(0));
    assert_eq!(id.map(2), Some(2));
    assert_eq!(id.map(3), None);

    let shifted = RowMap::new("a\nb\nc\n", "x\na\nB\nc\n");
    assert!(!shifted.is_identity());
    assert_eq!(shifted.map(0), Some(1));
    assert_eq!(shifted.map(1), None);
    assert_eq!(shifted.map(2), Some(3));
}

#[test]
fn layout_of_opaque_or_deleted_files_is_empty() {
    let opaque = FileReview {
        path: PathBuf::from("img.png"),
        baseline: None,
        current: None,
        opaque: Some(Opaque {
            before: Some(vec![0, 1]),
            after: Some(vec![0, 2]),
        }),
    };
    assert!(layout(&opaque, None).is_empty());

    let deleted = file("gone.rs", Some("a\nb\n"), None);
    assert!(layout(&deleted, None).is_empty());
}

#[test]
fn next_and_previous_in_file() {
    let hunks = vec![
        InlineHunk {
            index: 0,
            added: 1..2,
            removed: vec!["x".into()],
            anchor: 0,
        },
        InlineHunk {
            index: 1,
            added: 5..6,
            removed: vec!["y".into()],
            anchor: 4,
        },
        InlineHunk {
            index: 2,
            added: 9..10,
            removed: vec!["z".into()],
            anchor: 8,
        },
    ];
    assert_eq!(next_in_file(&hunks, 1), Some(1));
    assert_eq!(next_in_file(&hunks, 9), None);
    assert_eq!(previous_in_file(&hunks, 5), Some(0));
    assert_eq!(previous_in_file(&hunks, 1), None);
}

#[test]
fn hunk_at_finds_the_cursor_hunk() {
    let hunks = vec![
        InlineHunk {
            index: 0,
            added: 2..2,
            removed: vec!["del".into()],
            anchor: 1,
        },
        InlineHunk {
            index: 1,
            added: 5..7,
            removed: vec!["old".into()],
            anchor: 4,
        },
    ];
    assert_eq!(hunk_at(&hunks, 1), Some(0));
    assert_eq!(hunk_at(&hunks, 5), Some(1));
    assert_eq!(hunk_at(&hunks, 6), Some(1));
    assert_eq!(hunk_at(&hunks, 3), None);
    assert_eq!(hunk_at(&hunks, 7), None);
}

#[test]
fn nearest_picks_closest_hunk_even_when_above_cursor() {
    // T19-03: nearest picks minimum vertical row distance, above or below.
    let hunks = vec![
        InlineHunk {
            index: 0,
            added: 1..3, // rows 1..=2
            removed: vec!["a".into()],
            anchor: 0,
        },
        InlineHunk {
            index: 1,
            added: 10..11, // row 10
            removed: vec!["b".into()],
            anchor: 9,
        },
    ];
    // Inside hunk 0
    assert_eq!(nearest(&hunks, 2), Some(0));
    // Row 4 is 2 rows below hunk 0 (end=2) and 6 rows above hunk 1 (start=10) -> hunk 0 above!
    assert_eq!(nearest(&hunks, 4), Some(0));
    // Row 8 is 6 rows below hunk 0 and 2 rows above hunk 1 -> hunk 1 below.
    assert_eq!(nearest(&hunks, 8), Some(1));
    // Row 15 is below all hunks -> hunk 1 above!
    assert_eq!(nearest(&hunks, 15), Some(1));
    // Empty -> None
    assert_eq!(nearest(&[], 0), None);
}

#[test]
fn navigate_goes_to_the_next_file_then_wraps() {
    // File a: hunks at row 1 (index 0) and row 5 (index 1).
    let a_base = "0\n1\n2\n3\n4\n5\n6\n";
    let a_cur = "0\nONE\n2\n3\n4\nFIVE\n6\n";
    // File b: hunks at row 2 (index 0) and row 6 (index 1).
    let b_base = "0\n1\n2\n3\n4\n5\n6\n7\n";
    let b_cur = "0\n1\nTWO\n3\n4\n5\nSIX\n7\n";
    // File c: settled (baseline == current).
    let mut set = ReviewSet::default();
    set.record(
        PathBuf::from("a.rs"),
        Some(a_base.into()),
        Some(a_cur.into()),
    );
    set.record(
        PathBuf::from("b.rs"),
        Some(b_base.into()),
        Some(b_cur.into()),
    );
    set.record(
        PathBuf::from("c.rs"),
        Some("same\n".into()),
        Some("same\n".into()),
    );

    let no_live = |_: &Path| None;

    // From (a.rs, row 5) forward -> first hunk of b.rs (index 0).
    assert_eq!(
        navigate(&set, Path::new("a.rs"), 5, &no_live, true),
        Some((PathBuf::from("b.rs"), 0))
    );
    // From (b.rs, row 6) forward -> wraps past settled c.rs to first hunk of a.rs (index 0).
    assert_eq!(
        navigate(&set, Path::new("b.rs"), 6, &no_live, true),
        Some((PathBuf::from("a.rs"), 0))
    );
    // From (a.rs, row 1) forward -> next hunk in a.rs (index 1, at row 5).
    assert_eq!(
        navigate(&set, Path::new("a.rs"), 1, &no_live, true),
        Some((PathBuf::from("a.rs"), 1))
    );
    // T19-05 backward: from (a.rs, row 1) -> LAST hunk of previous pending file b.rs (index 1).
    assert_eq!(
        navigate(&set, Path::new("a.rs"), 1, &no_live, false),
        Some((PathBuf::from("b.rs"), 1))
    );
    // T19-05 backward within file: from (b.rs, row 6) -> previous hunk in b.rs (index 0).
    assert_eq!(
        navigate(&set, Path::new("b.rs"), 6, &no_live, false),
        Some((PathBuf::from("b.rs"), 0))
    );

    // Single file with two hunks: backward from first hunk wraps to LAST hunk (T19-05).
    let mut single = ReviewSet::default();
    single.record(
        PathBuf::from("a.rs"),
        Some(a_base.into()),
        Some(a_cur.into()),
    );
    assert_eq!(
        navigate(&single, Path::new("a.rs"), 1, &no_live, false),
        Some((PathBuf::from("a.rs"), 1))
    );
    assert_eq!(
        navigate(&single, Path::new("a.rs"), 5, &no_live, true),
        Some((PathBuf::from("a.rs"), 0))
    );

    // Single file with one hunk: forward and backward both wrap to that hunk.
    let mut one = ReviewSet::default();
    one.record(
        PathBuf::from("only.rs"),
        Some("a\nb\n".into()),
        Some("a\nB\n".into()),
    );
    assert_eq!(
        navigate(&one, Path::new("only.rs"), 1, &no_live, true),
        Some((PathBuf::from("only.rs"), 0))
    );
    assert_eq!(
        navigate(&one, Path::new("only.rs"), 1, &no_live, false),
        Some((PathBuf::from("only.rs"), 0))
    );
}

#[test]
fn navigate_skips_files_without_live_text_only_when_opaque_and_uses_review_text_when_live_is_none()
{
    let mut set = ReviewSet::default();
    set.record(
        PathBuf::from("a.rs"),
        Some("a\nb\n".into()),
        Some("a\nB\n".into()),
    );
    // File b is not open in any editor (lives returns None) -> still counted with live: None.
    set.record(
        PathBuf::from("b.rs"),
        Some("x\ny\n".into()),
        Some("x\nY\n".into()),
    );
    let lives = |p: &Path| {
        if p == Path::new("a.rs") {
            Some("a\nB\n".to_string())
        } else {
            None
        }
    };
    assert_eq!(
        navigate(&set, Path::new("a.rs"), 1, &lives, true),
        Some((PathBuf::from("b.rs"), 0))
    );
}

#[test]
fn cursor_row_uses_start_forward_and_end_backward() {
    let h = InlineHunk {
        index: 0,
        added: 3..6, // rows 3, 4, 5
        removed: vec![],
        anchor: 2,
    };
    assert_eq!(h.cursor_row(true), 3);
    assert_eq!(h.cursor_row(false), 5);

    let del = InlineHunk {
        index: 1,
        added: 4..4,
        removed: vec!["gone".into()],
        anchor: 3,
    };
    assert_eq!(h.cursor_row(true), 3);
    assert_eq!(h.cursor_row(false), 5);
    assert_eq!(del.cursor_row(true), 3);
    assert_eq!(del.cursor_row(false), 3);
}

#[test]
fn layout_skips_oversized_files_and_review_set_tracks_generation() {
    use nv_review::inline::MAX_INLINE_BYTES;

    let mut set = ReviewSet::default();
    let g0 = set.generation();
    set.record(
        PathBuf::from("a.rs"),
        Some("old\n".into()),
        Some("new\n".into()),
    );
    let g1 = set.generation();
    assert!(g1 > g0, "record must bump generation");

    // No-op sync_current does not bump generation.
    set.sync_current(Path::new("a.rs"), Some("new\n".into()));
    assert_eq!(set.generation(), g1);

    // Mutating keep_file bumps generation.
    set.keep_file(Path::new("a.rs"));
    assert!(set.generation() > g1);

    // Oversized file exceeds MAX_INLINE_BYTES -> layout returns empty without diffing.
    let huge = "x".repeat(MAX_INLINE_BYTES + 1);
    let big = FileReview {
        path: PathBuf::from("big.txt"),
        baseline: Some("a\n".into()),
        current: Some(huge.clone()),
        opaque: None,
    };
    assert!(layout(&big, Some(&huge)).is_empty());
}
