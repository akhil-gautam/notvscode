use nv_editor::{
    ClickKind,
    testing::{editor, marked},
};

#[test]
fn clicks_select_points_words_and_lines() {
    let mut ed = editor("|foo.bar baz\nnext");
    ed.mouse_down(5, ClickKind::Double, false, false);
    assert_eq!(marked(&ed), "foo.«bar|» baz\nnext");
    ed.mouse_down(1, ClickKind::Triple, false, false);
    assert_eq!(marked(&ed), "«foo.bar baz\n|»next");
    ed.mouse_down(2, ClickKind::Single, false, false);
    assert_eq!(marked(&ed), "fo|o.bar baz\nnext");
    assert_eq!(ClickKind::from_count(2), ClickKind::Double);
    assert_eq!(ClickKind::from_count(5), ClickKind::Triple);
}

#[test]
fn drag_extends_by_the_clicked_unit_in_both_directions() {
    let mut ed = editor("|aa bb cc");
    ed.mouse_down(4, ClickKind::Double, false, false);
    ed.mouse_drag(7);
    assert_eq!(marked(&ed), "aa «bb cc|»");
    ed.mouse_drag(0);
    assert_eq!(marked(&ed), "«|aa bb» cc");
    ed.mouse_up();
    ed.mouse_drag(8);
    assert_eq!(marked(&ed), "«|aa bb» cc");
}

#[test]
fn shift_click_extends_and_alt_click_adds_or_removes_cursors() {
    let mut ed = editor("ab|cdef");
    ed.mouse_down(5, ClickKind::Single, true, false);
    assert_eq!(marked(&ed), "ab«cde|»f");
    ed.mouse_down(0, ClickKind::Single, false, false);
    ed.mouse_down(3, ClickKind::Single, false, true);
    assert_eq!(marked(&ed), "‖abc|def");
    ed.mouse_down(3, ClickKind::Single, false, true);
    assert_eq!(marked(&ed), "|abcdef");
}

#[test]
fn a_click_is_undoable_with_cursor_undo() {
    let mut ed = editor("ab|c");
    ed.mouse_down(0, ClickKind::Single, false, false);
    ed.run("cursorUndo", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "ab|c");
}

#[test]
fn alt_click_removes_the_cursor_whose_selection_contains_the_click_and_keeps_the_primary() {
    let mut ed = editor("«ab|»c|d");
    ed.mouse_down(1, ClickKind::Single, false, true);
    assert_eq!(marked(&ed), "abc|d");
    let mut ed = editor("‖ab|cd|");
    ed.mouse_down(2, ClickKind::Single, false, true);
    assert_eq!(marked(&ed), "‖abcd|");
}

#[test]
fn alt_click_adds_a_cursor_without_changing_the_primary_and_drag_extends_the_new_one() {
    let mut ed = editor("a|bcdef");
    ed.mouse_down(3, ClickKind::Single, false, true);
    assert_eq!(marked(&ed), "a‖bc|def");
    ed.mouse_drag(5);
    assert_eq!(marked(&ed), "a‖bc«de|»f");
}

#[test]
fn shift_click_after_a_double_click_extends_from_the_whole_word() {
    let mut ed = editor("|foo bar baz");
    ed.mouse_down(5, ClickKind::Double, false, false);
    ed.mouse_up();
    assert_eq!(marked(&ed), "foo «bar|» baz");
    ed.mouse_down(1, ClickKind::Single, true, false);
    assert_eq!(marked(&ed), "f«|oo bar» baz");
    ed.mouse_up();
    ed.mouse_down(10, ClickKind::Single, true, false);
    assert_eq!(marked(&ed), "foo «bar ba|»z");
}
