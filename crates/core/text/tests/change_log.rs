use nv_text::{Buffer, SelRange, Selections, UndoGroup};

fn cursor(o: usize) -> Selections {
    Selections::single(SelRange::cursor(o))
}

#[test]
fn edits_undo_and_redo_are_logged_in_order_with_text_after() {
    let mut b = Buffer::new("ab");
    b.edit(&[(1..1, "X")], &cursor(1), UndoGroup::Break)
        .unwrap();
    b.undo().unwrap();
    b.redo().unwrap();
    let log = b.take_changes();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].text_after.to_string(), "aXb");
    assert_eq!(log[1].text_after.to_string(), "ab");
    assert_eq!(log[2].text_after.to_string(), "aXb");
    assert_eq!(log[2].version, b.version());
    assert!(b.take_changes().is_empty(), "draining empties the log");
}

#[test]
fn identity_and_failed_edits_are_not_logged() {
    let mut b = Buffer::new("ab");
    b.edit(&[(1..1, "")], &cursor(1), UndoGroup::Break).unwrap();
    assert!(
        b.edit(&[(9..9, "x")], &cursor(1), UndoGroup::Break)
            .is_err()
    );
    assert!(b.take_changes().is_empty());
}

#[test]
fn amended_selections_are_restored_by_redo() {
    let mut b = Buffer::new("ab");
    b.edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    b.amend_selections_after(Selections::single(SelRange::new(0, 3)));
    b.undo().unwrap();
    let after = b.redo().unwrap();
    assert_eq!(after.primary().range(), 0..3);
}

#[test]
fn merge_joins_mixed_edits_into_the_newest_group() {
    let sel = Selections::single(SelRange::cursor(0));
    let mut b = Buffer::new("x");
    b.edit(&[(1..1, "n")], &sel, UndoGroup::Auto).unwrap();
    b.edit(&[(1..2, "に")], &sel, UndoGroup::Merge).unwrap();
    b.edit(&[(1..4, "日")], &sel, UndoGroup::Merge).unwrap();
    assert_eq!(b.text(), "x日");
    b.undo().unwrap();
    assert_eq!(b.text(), "x");
    assert!(b.undo().is_none());
}

#[test]
fn merge_respects_an_explicit_break() {
    let sel = Selections::single(SelRange::cursor(0));
    let mut b = Buffer::new("");
    b.edit(&[(0..0, "a")], &sel, UndoGroup::Auto).unwrap();
    b.break_undo_group();
    b.edit(&[(0..1, "b")], &sel, UndoGroup::Merge).unwrap();
    b.undo().unwrap();
    assert_eq!(b.text(), "a");
}

#[test]
fn typing_over_a_selection_joins_the_typing_that_follows() {
    let mut b = Buffer::new("foo");
    let t0 = std::time::Instant::now();
    b.edit_at(
        t0,
        &[(0..3, "b")],
        &Selections::single(SelRange::new(0, 3)),
        UndoGroup::Typing,
    )
    .unwrap();
    b.edit_at(t0, &[(1..1, "a")], &cursor(1), UndoGroup::Typing)
        .unwrap();
    b.edit_at(t0, &[(2..2, "r")], &cursor(2), UndoGroup::Typing)
        .unwrap();
    assert_eq!(b.text(), "bar");
    let restored = b.undo().unwrap();
    assert_eq!(b.text(), "foo");
    assert_eq!(
        restored.primary().range(),
        0..3,
        "undo restores the replaced selection"
    );
    assert!(b.undo().is_none(), "one undo step");
}

#[test]
fn declared_kinds_still_break_between_typing_and_deleting() {
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    b.edit_at(t0, &[(0..0, "ab")], &cursor(0), UndoGroup::Typing)
        .unwrap();
    b.edit_at(t0, &[(1..2, "")], &cursor(2), UndoGroup::Deleting)
        .unwrap();
    b.edit_at(t0, &[(1..1, "c")], &cursor(1), UndoGroup::Typing)
        .unwrap();
    assert_eq!(b.text(), "ac");
    b.undo().unwrap();
    assert_eq!(b.text(), "a");
    b.undo().unwrap();
    assert_eq!(b.text(), "ab");
    b.undo().unwrap();
    assert_eq!(b.text(), "");
}
