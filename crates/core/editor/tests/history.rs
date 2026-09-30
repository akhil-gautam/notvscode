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

#[test]
fn cursor_undo_ends_the_undo_group() {
    let mut ed = editor("|");
    nv_editor::testing::type_into(&mut ed, "a");
    exec(&mut ed, "cursorUndo");
    nv_editor::testing::type_into(&mut ed, "b");
    assert_eq!(exec(&mut ed, "undo"), "a|");
}

#[test]
fn cursor_undo_restores_the_scroll_position_and_cursor_redo_goes_forward() {
    let text: String = (0..100).map(|i| format!("{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_viewport_rows(10);
    ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
        ed.rope().line_to_byte(55),
    )));
    ed.set_scroll_row(50.0);
    exec(&mut ed, "cursorTop");
    assert_eq!(ed.scroll_row(), 0.0);
    exec(&mut ed, "cursorUndo");
    assert_eq!(ed.cursor_position(), (56, 1));
    assert_eq!(ed.scroll_row(), 50.0);
    exec(&mut ed, "cursorRedo");
    assert_eq!(ed.cursor_position(), (1, 1));
    assert_eq!(ed.scroll_row(), 0.0);
    // A new cursor change drops the redo states.
    exec(&mut ed, "cursorUndo");
    exec(&mut ed, "cursorDown");
    exec(&mut ed, "cursorRedo");
    assert_eq!(ed.cursor_position(), (57, 1));
}
