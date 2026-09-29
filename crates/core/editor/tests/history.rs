use nv_editor::testing::{editor, exec};

#[test]
fn cursor_undo_restores_previous_cursor_states() {
    let mut ed = editor("|abc");
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "cursorRight");
    assert_eq!(exec(&mut ed, "cursorUndo"), "a|bc");
    assert_eq!(exec(&mut ed, "cursorUndo"), "|abc");
    assert_eq!(exec(&mut ed, "cursorUndo"), "|abc");
}
