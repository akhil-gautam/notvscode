use nv_text::{Affinity, ChangeSet, SelRange, Selections};

fn r(a: usize, h: usize) -> SelRange {
    SelRange::new(a, h)
}

#[test]
fn range_accessors() {
    let s = r(5, 2);
    assert_eq!(s.start(), 2);
    assert_eq!(s.end(), 5);
    assert!(s.is_reversed());
    assert!(!s.is_empty());
    assert_eq!(s.range(), 2..5);
    let c = SelRange::cursor(3);
    assert!(c.is_empty());
    assert_eq!(c.affinity, Affinity::After);
    assert_eq!(c.goal_x, None);
    assert_eq!(c.with_goal_x(Some(12.5)).goal_x, Some(12.5));
}

#[test]
fn from_ranges_sorts_and_keeps_primary() {
    let s = Selections::from_ranges(vec![r(10, 12), r(0, 2), r(5, 5)], 0);
    let starts: Vec<_> = s.ranges().iter().map(|x| x.start()).collect();
    assert_eq!(starts, [0, 5, 10]);
    assert_eq!(
        s.primary().start(),
        10,
        "primary followed its range after sorting"
    );
    assert_eq!(s.primary_index(), 2);
}

#[test]
fn overlapping_ranges_merge() {
    let s = Selections::from_ranges(vec![r(0, 4), r(2, 6)], 1);
    assert_eq!(s.len(), 1);
    assert_eq!(s.ranges()[0].range(), 0..6);
    assert_eq!(s.primary_index(), 0);
}

#[test]
fn touching_nonempty_ranges_do_not_merge() {
    let s = Selections::from_ranges(vec![r(0, 4), r(4, 8)], 0);
    assert_eq!(s.len(), 2);
}

#[test]
fn cursor_on_selection_edge_is_absorbed_and_duplicate_cursors_merge() {
    let s = Selections::from_ranges(vec![r(0, 4), SelRange::cursor(4)], 1);
    assert_eq!(s.len(), 1);
    assert_eq!(s.ranges()[0].range(), 0..4);
    let s = Selections::from_ranges(
        vec![
            SelRange::cursor(3),
            SelRange::cursor(3),
            SelRange::cursor(7),
        ],
        2,
    );
    assert_eq!(s.len(), 2);
    assert_eq!(s.primary().start(), 7);
}

#[test]
fn push_makes_new_range_primary() {
    let mut s = Selections::single(SelRange::cursor(0));
    s.push(SelRange::cursor(9));
    assert_eq!(s.len(), 2);
    assert_eq!(s.primary().start(), 9);
}

#[test]
fn map_moves_cursors_after_typed_text() {
    // three cursors at 0, 2, 4 in "ababab"; each types "X" → "XabXabXab", cursors after each X
    let s = Selections::from_ranges(
        vec![
            SelRange::cursor(0),
            SelRange::cursor(2),
            SelRange::cursor(4),
        ],
        0,
    );
    let cs = ChangeSet::from_edits(6, &[(0..0, "X"), (2..2, "X"), (4..4, "X")]);
    let m = s.map(&cs);
    let heads: Vec<_> = m.ranges().iter().map(|x| x.head).collect();
    assert_eq!(heads, [1, 4, 7]);
}

#[test]
fn map_keeps_selection_around_replaced_text_and_collapses_deleted() {
    // "hello world", select 0..5, replace 0..5 with "HELLO" → selection stays 0..5
    let s = Selections::single(r(0, 5));
    let cs = ChangeSet::from_edits(11, &[(0..5, "HELLO")]);
    assert_eq!(s.map(&cs).ranges()[0].range(), 0..5);
    // delete 2..8 with a cursor at 5 → cursor at 2
    let s = Selections::single(SelRange::cursor(5));
    let cs = ChangeSet::from_edits(11, &[(2..8, "")]);
    assert_eq!(s.map(&cs).ranges()[0].head, 2);
}

#[test]
fn retain_primary_only() {
    let s = Selections::from_ranges(vec![r(0, 1), r(4, 6), r(8, 9)], 1);
    let p = s.retain_primary_only();
    assert_eq!(p.len(), 1);
    assert_eq!(p.primary().range(), 4..6);
}

#[test]
fn cursor_at_start_of_reversed_selection_keeps_direction() {
    let s = Selections::from_ranges(vec![SelRange::cursor(2), r(8, 2)], 0);
    assert_eq!(s.len(), 1);
    let x = s.ranges()[0];
    assert_eq!((x.anchor, x.head), (8, 2));
    assert!(x.is_reversed());
}

#[test]
fn cursor_at_end_of_reversed_selection_keeps_direction() {
    let s = Selections::from_ranges(vec![r(8, 2), SelRange::cursor(8)], 0);
    assert_eq!(s.len(), 1);
    let x = s.ranges()[0];
    assert_eq!((x.anchor, x.head), (8, 2));
    assert!(x.is_reversed());
}

#[test]
fn cursor_at_start_of_forward_selection_stays_forward() {
    let s = Selections::from_ranges(vec![SelRange::cursor(2), r(2, 8)], 0);
    assert_eq!(s.len(), 1);
    let x = s.ranges()[0];
    assert_eq!((x.anchor, x.head), (2, 8));
    assert!(!x.is_reversed());
}

#[test]
fn absorbed_cursor_keeps_nonempty_range_affinity() {
    let mut sel = r(8, 2);
    sel.affinity = Affinity::Before;
    let s = Selections::from_ranges(vec![SelRange::cursor(2), sel], 0);
    assert_eq!(s.ranges()[0].affinity, Affinity::Before);
}

#[test]
fn out_of_range_primary_is_clamped() {
    let s = Selections::from_ranges(vec![SelRange::cursor(0)], 99);
    assert_eq!(s.primary_index(), 0);
    assert_eq!(s.primary().start(), 0);
}
