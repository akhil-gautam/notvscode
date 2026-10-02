use nv_editor::testing::{editor, exec, marked, parse, type_into};

#[test]
fn typing_in_the_left_view_moves_the_right_views_cursor() {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("ab|c").1);
    type_into(&mut left, "XY");
    right.catch_up();
    assert_eq!(marked(&left), "abXY|c");
    assert_eq!(
        marked(&right),
        "abXY|c",
        "a cursor sits after text inserted at it"
    );
}

#[test]
fn a_selection_in_the_other_view_grows_at_both_edges() {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("«ab»c").1);
    type_into(&mut left, "X");
    right.catch_up();
    assert_eq!(
        marked(&right),
        "«abX|»c",
        "its end moved after text inserted at the end"
    );
    left.set_selections(parse("|abXc").1);
    type_into(&mut left, "Y");
    right.catch_up();
    assert_eq!(marked(&right), "«YabX|»c", "its start stayed put");
}

#[test]
fn undo_in_the_other_view_undoes_the_edit() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    type_into(&mut left, "d");
    right.catch_up();
    exec(&mut right, "undo");
    left.catch_up();
    assert_eq!(left.text(), "abc");
    assert_eq!(right.text(), "abc");
    assert_eq!(left.alternative_version(), right.alternative_version());
}

#[test]
fn catch_up_is_a_no_op_for_the_editor_that_edited() {
    let mut left = editor("abc|");
    let right = left.sibling();
    type_into(&mut left, "d");
    let before = marked(&left);
    left.catch_up();
    assert_eq!(marked(&left), before);
    assert!(left.shares_buffer_with(&right));
}

#[test]
fn a_tracking_sibling_logs_changes_made_through_the_other_view() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    right.track_changes();
    type_into(&mut left, "d");
    right.catch_up();
    assert_eq!(right.take_changes().len(), 1);
}

#[test]
fn a_dropped_sibling_does_not_pin_the_change_log() {
    let mut left = editor("abc|");
    let right = left.sibling();
    drop(right);
    for _ in 0..50 {
        type_into(&mut left, "x");
    }
    assert_eq!(left.with_buffer(|b| b.log_len()), 0);
}

#[test]
fn a_sibling_with_its_cursor_past_a_deletion_is_clamped_not_a_panic() {
    let mut left = editor("abcdef|");
    let mut right = left.sibling();
    right.set_selections(parse("abcdef|").1);
    exec(&mut left, "deleteWordLeft");
    right.catch_up();
    assert_eq!(left.text(), "");
    assert_eq!(marked(&right), "|");
}

#[test]
fn a_command_in_a_stale_view_catches_up_before_it_edits() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    right.set_selections(parse("abc|").1);
    type_into(&mut left, "XY");
    // `right` never called catch_up: its cursor still says 3.
    assert_eq!(type_into(&mut right, "Z"), "abcXYZ|");
    left.catch_up();
    assert_eq!(left.text(), "abcXYZ");
}
