use nv_scm::{
    diff::{DiffOptions, diff},
    layout::{RowKind, inline, side_by_side},
};

const INNER: DiffOptions = DiffOptions {
    ignore_trim_whitespace: false,
    inner: true,
};

fn kinds(rows: &[nv_scm::layout::Row]) -> Vec<(RowKind, Option<u32>)> {
    rows.iter().map(|r| (r.kind, r.number)).collect()
}

#[test]
fn side_by_side_rows_line_up() {
    let o = "a\nb\nc";
    let m = "a\nB\nx\nc";
    let changes = diff(o, m, INNER);
    let (left, right) = side_by_side(o, m, &changes);
    assert_eq!(left.text, "a\nb\n\nc");
    assert_eq!(right.text, "a\nB\nx\nc");
    use RowKind::*;
    assert_eq!(
        kinds(&left.rows),
        vec![
            (Unchanged, Some(1)),
            (Removed, Some(2)),
            (Padding, None),
            (Unchanged, Some(3)),
        ]
    );
    assert_eq!(
        kinds(&right.rows),
        vec![
            (Unchanged, Some(1)),
            (Inserted, Some(2)),
            (Inserted, Some(3)),
            (Unchanged, Some(4)),
        ]
    );
    assert_eq!(left.changes, vec![1..3]);
    assert_eq!(right.changes, vec![1..3]);
    // "b" became "B\nx": the changed characters in each pane's text.
    assert_eq!(&left.text[left.highlights[0].clone()], "b");
    assert_eq!(
        right
            .highlights
            .iter()
            .map(|r| &right.text[r.clone()])
            .collect::<Vec<_>>(),
        vec!["B\nx"]
    );
    assert_eq!(right.row_for_modified_line(3), 3);
}

#[test]
fn a_deletion_pads_the_modified_side() {
    let (left, right) = side_by_side("a\nb\nc\n", "a\n", &diff("a\nb\nc\n", "a\n", INNER));
    assert_eq!(left.rows.len(), right.rows.len());
    assert_eq!(right.text, "a\n\n\n");
    assert_eq!(right.rows[1].kind, RowKind::Padding);
    assert_eq!(right.rows[3].number, Some(2));
}

#[test]
fn inline_puts_removed_lines_above_inserted_ones() {
    let o = "a\nb\nc";
    let m = "a\nB\nc\nd";
    let pane = inline(o, m, &diff(o, m, INNER));
    assert_eq!(pane.text, "a\nb\nB\nc\nd");
    use RowKind::*;
    assert_eq!(
        kinds(&pane.rows),
        vec![
            (Unchanged, Some(1)),
            (Removed, Some(2)),
            (Inserted, Some(2)),
            (Unchanged, Some(3)),
            (Inserted, Some(4)),
        ]
    );
    assert_eq!(pane.changes, vec![1..3, 4..5]);
    assert_eq!(
        pane.highlights
            .iter()
            .map(|r| &pane.text[r.clone()])
            .collect::<Vec<_>>(),
        vec!["b", "B"]
    );
}

#[test]
fn empty_and_identical_texts() {
    let (l, r) = side_by_side("", "", &[]);
    assert_eq!((l.rows.len(), r.rows.len()), (1, 1));
    let pane = inline("same\n", "same\n", &[]);
    assert_eq!(pane.rows.len(), 2);
    assert!(pane.changes.is_empty());
    // Changes that point past the text (a stale diff) never panic.
    let stale = diff("a\nb\nc\nd\n", "x\n", INNER);
    let (l, r) = side_by_side("a\n", "x\n", &stale);
    assert_eq!(l.rows.len(), r.rows.len());
    for pane in [l, r, inline("a\n", "", &stale)] {
        for h in &pane.highlights {
            assert!(pane.text.get(h.clone()).is_some());
        }
    }
}
