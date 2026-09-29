use nv_text::{Assoc, Buffer, LineEnding, Marker, SelRange, Selections, TextEdit, UndoGroup};
use std::time::{Duration, Instant};

fn cursors(offs: &[usize]) -> Selections {
    Selections::from_ranges(offs.iter().map(|&o| SelRange::cursor(o)).collect(), 0)
}

#[test]
fn new_buffer_detects_line_ending() {
    assert_eq!(Buffer::new("a\nb").line_ending(), LineEnding::Lf);
    assert_eq!(Buffer::new("a\r\nb\nc").line_ending(), LineEnding::CrLf);
    assert_eq!(Buffer::new("abc").line_ending(), LineEnding::Lf);
    assert_eq!(LineEnding::CrLf.as_str(), "\r\n");
}

#[test]
fn edit_bumps_version_and_maps_selections() {
    let mut b = Buffer::new("ab");
    let v0 = b.version();
    let (v1, sel) = b
        .edit(&[(1..1, "X")], &cursors(&[1]), UndoGroup::Break)
        .unwrap();
    assert!(v1 > v0);
    assert_eq!(b.text(), "aXb");
    assert_eq!(sel.primary().head, 2);
    assert!(
        b.edit(&[(9..9, "X")], &cursors(&[0]), UndoGroup::Break)
            .is_err(),
        "bad offset is an error, not a panic"
    );
}

#[test]
fn undo_on_empty_history_is_noop() {
    let mut b = Buffer::new("abc");
    assert_eq!(b.undo(), None);
    assert_eq!(b.redo(), None);
    assert_eq!(b.text(), "abc");
}

#[test]
fn undo_restores_text_and_selections_before() {
    let mut b = Buffer::new("hello");
    let before = Selections::single(SelRange::new(0, 5));
    b.edit(&[(0..5, "HELLO")], &before, UndoGroup::Break)
        .unwrap();
    assert_eq!(b.text(), "HELLO");
    let restored = b.undo().unwrap();
    assert_eq!(b.text(), "hello");
    assert_eq!(restored, before);
    let after = b.redo().unwrap();
    assert_eq!(b.text(), "HELLO");
    assert_eq!(after.primary().range(), 0..5);
}

#[test]
fn new_edit_clears_redo() {
    let mut b = Buffer::new("a");
    b.edit(&[(1..1, "b")], &cursors(&[1]), UndoGroup::Break)
        .unwrap();
    b.undo();
    b.edit(&[(1..1, "c")], &cursors(&[1]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.redo(), None);
    assert_eq!(b.text(), "ac");
}

#[test]
fn multi_cursor_typing_is_one_undo_step() {
    let mut b = Buffer::new("ababab");
    let sel = cursors(&[0, 2, 4]);
    let t0 = Instant::now();
    let (_, sel) = b
        .edit_at(
            t0,
            &[(0..0, "X"), (2..2, "X"), (4..4, "X")],
            &sel,
            UndoGroup::Auto,
        )
        .unwrap();
    let edits: Vec<_> = sel.ranges().iter().map(|r| (r.head..r.head, "Y")).collect();
    b.edit_at(
        t0 + Duration::from_millis(50),
        &edits,
        &sel,
        UndoGroup::Auto,
    )
    .unwrap();
    assert_eq!(b.text(), "XYabXYabXYab");
    b.undo();
    assert_eq!(
        b.text(),
        "ababab",
        "both typing rounds grouped into one step"
    );
}

#[test]
fn typing_groups_within_interval_but_not_after() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(
        t0 + Duration::from_millis(100),
        &[(1..1, "b")],
        &cursors(&[1]),
        UndoGroup::Auto,
    )
    .unwrap();
    b.edit_at(
        t0 + Duration::from_millis(900),
        &[(2..2, "c")],
        &cursors(&[2]),
        UndoGroup::Auto,
    )
    .unwrap();
    assert_eq!(b.text(), "abc");
    b.undo();
    assert_eq!(b.text(), "ab");
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn newline_and_kind_change_are_undo_stops() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(1..1, "\n")], &cursors(&[1]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(2..2, "b")], &cursors(&[2]), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(2..3, "")], &cursors(&[3]), UndoGroup::Auto)
        .unwrap(); // backspace: delete kind
    b.edit_at(t0, &[(1..2, "")], &cursors(&[2]), UndoGroup::Auto)
        .unwrap(); // backspace again: groups with previous delete
    assert_eq!(b.text(), "a");
    b.undo();
    assert_eq!(b.text(), "a\nb", "two backspaces are one group");
    b.undo();
    assert_eq!(b.text(), "a\n", "typing after newline is its own group");
    b.undo();
    assert_eq!(b.text(), "a", "newline is its own group");
    b.undo();
    assert_eq!(b.text(), "");
}

#[test]
fn break_undo_group_forces_new_step() {
    let mut b = Buffer::new("");
    let t0 = Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    b.break_undo_group();
    b.edit_at(t0, &[(1..1, "b")], &cursors(&[1]), UndoGroup::Auto)
        .unwrap();
    b.undo();
    assert_eq!(b.text(), "a");
}

#[test]
fn markers_remap_through_edits() {
    let mut b = Buffer::new("hello world");
    let id = b.markers_mut().insert(Marker {
        range: 6..11,
        start_bias: Assoc::After,
        end_bias: Assoc::Before,
        kind: 1,
    });
    b.edit(&[(0..0, ">> ")], &cursors(&[0]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.markers().get(id).unwrap().range, 9..14);
    b.edit(&[(9..14, "")], &cursors(&[9]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.markers().get(id).unwrap().range, 9..9);
    assert!(b.markers_mut().remove(id).is_some());
    assert_eq!(b.markers().len(), 0);
}

#[test]
fn apply_edits_sorts_edits_and_breaks_group() {
    let mut b = Buffer::new("abc");
    let t0 = Instant::now();
    b.edit_at(t0, &[(3..3, "d")], &cursors(&[3]), UndoGroup::Auto)
        .unwrap();
    let edits = vec![
        TextEdit {
            range: 2..3,
            new_text: "C".into(),
        },
        TextEdit {
            range: 0..1,
            new_text: "A".into(),
        },
    ];
    let (_, sel) = b.apply_edits(&edits, &cursors(&[4])).unwrap();
    assert_eq!(b.text(), "AbCd");
    assert_eq!(sel.primary().head, 4);
    b.undo();
    assert_eq!(b.text(), "abcd", "external edit is its own undo step");
}

#[test]
fn replacing_newline_with_cr_edits_and_undoes_cleanly() {
    let mut b = Buffer::new("a\nb");
    b.edit(&[(1..2, "\r")], &cursors(&[0]), UndoGroup::Break)
        .unwrap();
    assert_eq!(b.text(), "a\rb");
    b.undo().unwrap();
    assert_eq!(b.text(), "a\nb");
    b.redo().unwrap();
    assert_eq!(b.text(), "a\rb");
}

#[test]
fn failed_edit_leaves_buffer_unchanged() {
    let mut b = Buffer::new("aé");
    b.edit(&[(0..0, "X")], &cursors(&[0]), UndoGroup::Break)
        .unwrap();
    let id = b.markers_mut().insert(Marker {
        range: 1..2,
        start_bias: Assoc::After,
        end_bias: Assoc::Before,
        kind: 1,
    });
    let (text, version, undo_len) = (b.text(), b.version(), b.history().undo_len());
    let marker = b.markers().get(id).unwrap().range.clone();
    for bad in [(1..3, ""), (9..9, "X"), (3..3, "X")] {
        assert!(
            b.edit(&[(bad.0.clone(), bad.1)], &cursors(&[0]), UndoGroup::Break)
                .is_err(),
            "{bad:?}"
        );
        assert_eq!(b.text(), text);
        assert_eq!(b.version(), version);
        assert_eq!(b.history().undo_len(), undo_len);
        assert_eq!(b.markers().get(id).unwrap().range, marker);
    }
    b.undo().unwrap();
    assert_eq!(
        b.text(),
        "aé",
        "undo after failed edits restores the prior text"
    );
}

#[test]
fn unsorted_or_overlapping_edits_are_rejected() {
    let mut b = Buffer::new("abc");
    assert!(
        b.edit(
            &[(2..2, "X"), (0..0, "Y")],
            &cursors(&[0]),
            UndoGroup::Break
        )
        .is_err()
    );
    assert!(
        b.edit(
            &[(0..2, "X"), (1..3, "Y")],
            &cursors(&[0]),
            UndoGroup::Break
        )
        .is_err()
    );
    assert_eq!(b.text(), "abc");
    assert_eq!(b.version(), 0);
    assert!(!b.history().can_undo());
}

#[test]
fn identity_edit_is_not_recorded() {
    let mut b = Buffer::new("ab");
    b.edit(&[(2..2, "c")], &cursors(&[2]), UndoGroup::Break)
        .unwrap();
    b.undo().unwrap();
    let (version, undo_len, redo_len) =
        (b.version(), b.history().undo_len(), b.history().redo_len());
    assert_eq!(redo_len, 1);
    let empty: [(std::ops::Range<usize>, &str); 0] = [];
    let (v, sel) = b.edit(&empty, &cursors(&[1]), UndoGroup::Auto).unwrap();
    assert_eq!((v, sel), (version, cursors(&[1])));
    b.edit(&[(0..0, "")], &cursors(&[0]), UndoGroup::Auto)
        .unwrap();
    assert_eq!(b.version(), version);
    assert_eq!(b.history().undo_len(), undo_len);
    assert_eq!(
        b.history().redo_len(),
        redo_len,
        "pending redo survives identity edits"
    );
    assert!(b.redo().is_some());
}
