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

/// Two views on "abc" with both cursors after "ab"; the left one types "X" there, and the
/// right one is left stale on purpose.
fn stale_pair() -> (nv_editor::Editor, nv_editor::Editor) {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("ab|c").1);
    type_into(&mut left, "X");
    (left, right)
}

#[test]
fn committed_text_in_a_stale_view_goes_where_its_cursor_now_is() {
    let (_, mut right) = stale_pair();
    right.input_text(None, "Y").unwrap();
    assert_eq!(marked(&right), "abXY|c");
}

#[test]
fn a_paste_in_a_stale_view_goes_where_its_cursor_now_is() {
    let (_, mut right) = stale_pair();
    right.paste_text("Y").unwrap();
    assert_eq!(marked(&right), "abXY|c");
}

#[test]
fn a_cut_in_a_stale_view_cuts_what_its_selection_now_covers() {
    let mut left = editor("|abc");
    let mut right = left.sibling();
    right.set_selections(parse("a«b»c").1);
    type_into(&mut left, "Q");
    // `right` still says 1..2, which is "Q" no more: the selection moved to "b" at 2..3.
    let payload = right.cut().unwrap();
    assert_eq!(payload.text, "b");
    assert_eq!(right.text(), "Qac");
}

#[test]
fn replacements_in_a_stale_view_keep_its_cursor_with_its_text() {
    let mut left = editor("|abc");
    let mut right = left.sibling();
    right.set_selections(parse("a|bc").1);
    type_into(&mut left, "Q");
    // The caller computed the range against the current text "Qabc".
    right
        .apply_replacements(&[(3..4, "C".to_string())])
        .unwrap();
    assert_eq!(marked(&right), "Qa|bC");
}

#[test]
fn a_remote_edit_ends_a_composition_in_the_other_view() {
    let mut left = editor("ab|c");
    let mut right = left.sibling();
    right.set_selections(parse("ab|c").1);
    right.input_marked(None, "x", None).unwrap();
    left.catch_up();
    exec(&mut left, "deleteRight");
    assert_eq!(left.text(), "abx");
    right.catch_up();
    // The next composition is its own undo step, not joined to the other view's edit.
    right.input_marked(None, "w", None).unwrap();
    assert_eq!(right.text(), "abxw");
    exec(&mut right, "undo");
    assert_eq!(right.text(), "abx");
}

#[test]
fn a_sibling_made_from_a_stale_view_keeps_its_selections_inside_the_text() {
    let mut left = editor("abc|");
    let mut right = left.sibling();
    right.set_selections(parse("abc|").1);
    exec(&mut left, "deleteAllLeft");
    assert_eq!(left.text(), "");
    // `right` never caught up: its cursor still says 3 in a text of length 0.
    let sibling = right.sibling_here();
    assert_eq!(sibling.selections().primary().head, 0);
}

#[test]
fn a_sibling_made_for_a_split_does_not_end_the_undo_step() {
    let mut left = editor("ab|c");
    type_into(&mut left, "X");
    let mut sibling = left.sibling_here();
    assert_eq!(marked(&sibling), "abX|c");
    // The typing step goes on in the original view after the split.
    type_into(&mut left, "Y");
    exec(&mut left, "undo");
    assert_eq!(left.text(), "abc", "XY were one step");
    sibling.catch_up();
    assert_eq!(sibling.text(), "abc");
}
