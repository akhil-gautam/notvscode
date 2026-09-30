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

#[test]
fn cursor_undo_after_an_edit_never_restores_stale_offsets() {
    // VS Code's CursorUndoRedoController empties its stacks on every content change, so the
    // states recorded before the deletes are gone and cursorUndo does nothing.
    let mut ed = editor("|abcdef");
    exec(&mut ed, "cursorEnd");
    exec(&mut ed, "cursorLeft");
    for _ in 0..5 {
        exec(&mut ed, "deleteLeft");
    }
    assert_eq!(exec(&mut ed, "cursorUndo"), "|f");
    assert_eq!(exec(&mut ed, "cursorLeft"), "|f");
}

#[test]
fn cursor_undo_after_undo_never_restores_stale_offsets() {
    let mut ed = editor("|");
    nv_editor::testing::type_into(&mut ed, "abc");
    exec(&mut ed, "cursorLeft");
    exec(&mut ed, "undo");
    assert_eq!(exec(&mut ed, "cursorUndo"), "|");
    assert_eq!(exec(&mut ed, "cursorRight"), "|");
}
