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

#[test]
fn amend_after_an_identity_edit_does_not_touch_the_previous_group() {
    let mut b = Buffer::new("ab");
    b.edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    b.edit(&[(1..1, "")], &cursor(1), UndoGroup::Break).unwrap();
    b.amend_selections_after(Selections::single(SelRange::new(0, 3)));
    b.undo().unwrap();
    let after = b.redo().unwrap();
    assert_eq!(
        after.primary().range(),
        1..1,
        "redo keeps the mapped cursor"
    );
}

#[test]
fn amend_after_undo_or_redo_is_a_no_op() {
    let mut b = Buffer::new("ab");
    b.edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    b.edit(&[(1..1, "Y")], &cursor(1), UndoGroup::Break)
        .unwrap();
    b.undo().unwrap();
    b.amend_selections_after(Selections::single(SelRange::new(0, 3)));
    let after = b.redo().unwrap();
    assert_eq!(after.primary().range(), 2..2, "undo left the X group alone");
    b.amend_selections_after(Selections::single(SelRange::new(0, 3)));
    b.undo().unwrap();
    let after = b.redo().unwrap();
    assert_eq!(after.primary().range(), 2..2, "redo left the Y group alone");
    b.undo().unwrap();
    b.undo().unwrap();
    let after = b.redo().unwrap();
    assert_eq!(after.primary().range(), 1..1);
}

#[test]
fn amend_after_a_failed_edit_is_a_no_op() {
    let mut b = Buffer::new("ab");
    b.edit(&[(0..0, "X")], &cursor(0), UndoGroup::Break)
        .unwrap();
    assert!(
        b.edit(&[(9..9, "x")], &cursor(1), UndoGroup::Break)
            .is_err()
    );
    b.amend_selections_after(Selections::single(SelRange::new(0, 3)));
    b.undo().unwrap();
    assert_eq!(b.redo().unwrap().primary().range(), 1..1);
}

#[test]
fn history_amend_on_an_empty_history_is_a_no_op() {
    let mut h = nv_text::History::new(nv_text::UNDO_GROUP_INTERVAL);
    h.amend_selections_after(cursor(3));
    assert!(!h.can_undo());
    assert!(h.undo().is_none());
}

#[test]
fn merge_ignores_the_grouping_interval() {
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    b.edit_at(t0, &[(0..0, "n")], &cursor(0), UndoGroup::Auto)
        .unwrap();
    b.edit_at(
        t0 + std::time::Duration::from_secs(10),
        &[(0..1, "に")],
        &cursor(1),
        UndoGroup::Merge,
    )
    .unwrap();
    b.undo().unwrap();
    assert_eq!(b.text(), "");
    assert!(b.undo().is_none(), "one undo step");
}

#[test]
fn merge_joins_a_group_that_inserted_a_line_break() {
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    b.edit_at(t0, &[(0..0, "\n")], &cursor(0), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(1..1, "x")], &cursor(1), UndoGroup::Merge)
        .unwrap();
    b.undo().unwrap();
    assert_eq!(b.text(), "");
}

#[test]
fn a_merge_that_inserts_a_line_break_starts_a_group() {
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursor(0), UndoGroup::Auto)
        .unwrap();
    b.edit_at(t0, &[(1..1, "\n")], &cursor(1), UndoGroup::Merge)
        .unwrap();
    b.edit_at(t0, &[(2..2, "b")], &cursor(2), UndoGroup::Merge)
        .unwrap();
    b.undo().unwrap();
    assert_eq!(
        b.text(),
        "a",
        "the line break and what follows are one step"
    );
    b.undo().unwrap();
    assert_eq!(b.text(), "");
}

#[test]
fn typing_does_not_join_after_the_interval() {
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    b.edit_at(t0, &[(0..0, "a")], &cursor(0), UndoGroup::Typing)
        .unwrap();
    b.edit_at(
        t0 + nv_text::UNDO_GROUP_INTERVAL + std::time::Duration::from_millis(1),
        &[(1..1, "b")],
        &cursor(1),
        UndoGroup::Typing,
    )
    .unwrap();
    b.undo().unwrap();
    assert_eq!(b.text(), "a");
}

#[test]
fn a_grouped_run_logs_one_change_per_edit() {
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    for (i, c) in ["a", "b", "c"].into_iter().enumerate() {
        b.edit_at(t0, &[(i..i, c)], &cursor(i), UndoGroup::Typing)
            .unwrap();
    }
    let log = b.take_changes();
    assert_eq!(log.len(), 3);
    assert_eq!(log[1].text_after.to_string(), "ab");
    assert_eq!(b.history().undo_len(), 1);
}

#[test]
fn a_line_break_starts_a_group_that_the_typing_after_it_joins() {
    // VS Code's Enter: shouldPushStackElementBefore: true, shouldPushStackElementAfter: false.
    let mut b = Buffer::new("");
    let t0 = std::time::Instant::now();
    for (i, s) in ["a", "b", "c", "\n", "d", "e", "f"].iter().enumerate() {
        b.edit_at(t0, &[(i..i, s)], &cursor(i), UndoGroup::Typing)
            .unwrap();
    }
    b.undo().unwrap();
    assert_eq!(
        b.text(),
        "abc",
        "Enter and the typing after it are one step"
    );
    b.undo().unwrap();
    assert_eq!(b.text(), "");
    assert!(b.undo().is_none());
}
