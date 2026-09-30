use nv_editor::testing::{editor, exec, run, type_into};

const CMD_D: &str = "editor.action.addSelectionToNextFindMatch";

#[test]
fn select_all_selects_the_document() {
    assert_eq!(run("a|b\nc", "editor.action.selectAll"), "«ab\nc|»");
}

#[test]
fn cmd_d_expands_to_the_word_then_adds_whole_word_case_sensitive_matches() {
    let mut ed = editor("fo|o foobar Foo foo");
    assert_eq!(exec(&mut ed, CMD_D), "«foo|» foobar Foo foo");
    assert_eq!(exec(&mut ed, CMD_D), "«foo|» foobar Foo «foo|»");
    // No more matches: nothing changes.
    assert_eq!(exec(&mut ed, CMD_D), "«foo|» foobar Foo «foo|»");
    assert_eq!(type_into(&mut ed, "x"), "x| foobar Foo x|");
}

#[test]
fn cmd_d_from_a_user_selection_is_case_insensitive_substring_and_wraps() {
    let mut ed = editor("Foo foobar «foo|»");
    assert_eq!(exec(&mut ed, CMD_D), "«Foo‖» foobar «foo|»");
    assert_eq!(exec(&mut ed, CMD_D), "«Foo|» «foo‖»bar «foo|»");
}

#[test]
fn cmd_d_session_ends_on_any_other_command() {
    let mut ed = editor("a|b ab");
    exec(&mut ed, CMD_D);
    exec(&mut ed, "cursorRight");
    // Primary is empty again: expand, do not add.
    assert_eq!(exec(&mut ed, CMD_D), "«ab|» ab");
}

#[test]
fn cmd_d_on_whitespace_does_nothing() {
    assert_eq!(run("a | b", CMD_D), "a | b");
}

#[test]
fn insert_cursor_below_and_above_keep_the_column_and_the_primary() {
    // VS Code `addCursorDown` emits each original state first, so the primary stays put.
    assert_eq!(
        run("abc|\nx\nabcd", "editor.action.insertCursorBelow"),
        "abc‖\nx|\nabcd"
    );
    let mut ed = editor("abc|\nx\nabcd");
    exec(&mut ed, "editor.action.insertCursorBelow");
    assert_eq!(
        exec(&mut ed, "editor.action.insertCursorBelow"),
        "abc‖\nx|\nabc|d"
    );
    assert_eq!(run("ab|", "editor.action.insertCursorAbove"), "ab|");
    assert_eq!(run("x\nab|", "editor.action.insertCursorAbove"), "x|\nab|");
}

#[test]
fn escape_commands_collapse_and_drop_cursors() {
    assert_eq!(run("«a|»b«c|»", "cancelSelection"), "a|bc|");
    assert_eq!(run("a|b|c", "removeSecondaryCursors"), "ab|c");
}
