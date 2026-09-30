use nv_editor::{
    EditorOptions,
    testing::{editor, editor_with, exec, marked, run},
};

const INSERT_AFTER: &str = "editor.action.insertLineAfter";
const INSERT_BEFORE: &str = "editor.action.insertLineBefore";
const COPY_DOWN: &str = "editor.action.copyLinesDownAction";
const COPY_UP: &str = "editor.action.copyLinesUpAction";
const MOVE_DOWN: &str = "editor.action.moveLinesDownAction";
const MOVE_UP: &str = "editor.action.moveLinesUpAction";
const DELETE: &str = "editor.action.deleteLines";
const INDENT: &str = "editor.action.indentLines";
const OUTDENT: &str = "editor.action.outdentLines";
const COMMENT: &str = "editor.action.commentLine";

#[test]
fn insert_line_below_and_above_keep_indentation() {
    assert_eq!(run("  a|b\nc", INSERT_AFTER), "  ab\n  |\nc");
    assert_eq!(run("a\n  b|c", INSERT_BEFORE), "a\n  |\n  bc");
    assert_eq!(run("a|\nb|", INSERT_AFTER), "a\n|\nb\n|");
    assert_eq!(run("a\r\nb|", INSERT_AFTER), "a\r\nb\r\n|");
}

#[test]
fn copy_lines_down_moves_the_selection_to_the_copy() {
    assert_eq!(run("a|b\nc", COPY_DOWN), "ab\na|b\nc");
    assert_eq!(run("x\na|b", COPY_DOWN), "x\nab\na|b");
    assert_eq!(run("«a\nb|»\nc", COPY_DOWN), "a\nb\n«a\nb|»\nc");
}

#[test]
fn copy_lines_up_keeps_the_selection_on_the_top_copy() {
    assert_eq!(run("x\na|b", COPY_UP), "x\na|b\nab");
    assert_eq!(run("a|b\nc", COPY_UP), "a|b\nab\nc");
}

#[test]
fn a_selection_ending_at_column_zero_excludes_that_line() {
    assert_eq!(run("«a\n|»b", COPY_DOWN), "a\n«a\n|»b");
}

#[test]
fn move_lines_swaps_with_the_neighbour_and_stops_at_edges() {
    assert_eq!(run("a|b\nc\nd", MOVE_DOWN), "c\na|b\nd");
    assert_eq!(run("c\na|b\nd", MOVE_UP), "a|b\nc\nd");
    assert_eq!(run("a\nb|", MOVE_DOWN), "a\nb|");
    assert_eq!(run("a|\nb", MOVE_UP), "a|\nb");
    assert_eq!(run("a\n«b\nc|»\nd", MOVE_UP), "«b\nc|»\na\nd");
    assert_eq!(run("a|\r\nb", MOVE_DOWN), "b\r\na|");
}

#[test]
fn move_lines_is_one_undo_step_and_redo_restores_the_selection() {
    let mut ed = editor("a|b\nc");
    exec(&mut ed, MOVE_DOWN);
    assert_eq!(exec(&mut ed, "undo"), "a|b\nc");
    assert_eq!(exec(&mut ed, "redo"), "c\na|b");
}

#[test]
fn delete_lines_removes_the_line_break_and_keeps_the_column() {
    assert_eq!(run("ab|c\ndefg\nh", DELETE), "de|fg\nh");
    assert_eq!(run("abc\nde|f", DELETE), "ab|c");
    assert_eq!(run("on|ly", DELETE), "|");
    assert_eq!(run("a|\nb\nc|\nd", DELETE), "b|\nd|");
}

#[test]
fn indent_and_outdent_snap_to_tab_stops() {
    assert_eq!(run("a|", INDENT), "    a|");
    assert_eq!(run("  a|", INDENT), "    a|");
    assert_eq!(run("      a|", OUTDENT), "    a|");
    assert_eq!(run("a|", OUTDENT), "a|");
    assert_eq!(run("«a\n\nb|»", INDENT), "«    a\n\n    b|»");
    let tabs = EditorOptions {
        insert_spaces: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a|", None, tabs);
    assert_eq!(exec(&mut ed, INDENT), "\ta|");
}

#[test]
fn comment_line_toggles_at_the_minimum_indent() {
    let rust = |m: &str| editor_with(m, Some("rust"), EditorOptions::default());
    let mut ed = rust("«  a\n\n    b|»");
    assert_eq!(exec(&mut ed, COMMENT), "«  // a\n\n  //   b|»");
    assert_eq!(exec(&mut ed, COMMENT), "«  a\n\n    b|»");
    let mut ed = rust("x|");
    assert_eq!(exec(&mut ed, COMMENT), "// x|");
    let mut ed = rust("//x|");
    assert_eq!(exec(&mut ed, COMMENT), "x|");
    let mut ed = editor_with("x|", Some("python"), EditorOptions::default());
    assert_eq!(exec(&mut ed, COMMENT), "# x|");
}

#[test]
fn comment_line_without_a_comment_token_is_a_no_op() {
    assert_eq!(run("x|", COMMENT), "x|");
    let mut ed = editor_with("x|", Some("markdown"), EditorOptions::default());
    exec(&mut ed, COMMENT);
    assert_eq!(marked(&ed), "x|");
}

#[test]
fn moving_a_column_zero_selection_onto_the_last_row_clamps_to_the_document_end() {
    let mut ed = editor("«a\n|»b");
    assert_eq!(exec(&mut ed, MOVE_DOWN), "b\n«a|»");
    assert_eq!(exec(&mut ed, "cursorRight"), "b\na|");
}
