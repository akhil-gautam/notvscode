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
    // VS Code `lineInsertBefore` runs Enter at the end of the preceding line (WB 669918).
    assert_eq!(run("a\n  b|c", INSERT_BEFORE), "a\n|\n  bc");
    assert_eq!(run("  a\n  b|c", INSERT_BEFORE), "  a\n  |\n  bc");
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
    // VS Code (1.143.0 `C1e._normalizeInsertionPoint`, 1.140 `qWe`) rounds the smallest
    // indent (2) down to a multiple of the indent size (4), so the tokens go to column 0; a
    // non-empty selection does not grow over text inserted at its start (`trackSelection`,
    // NeverGrowsWhenTypingAtEdges).
    assert_eq!(exec(&mut ed, COMMENT), "// «  a\n\n//     b|»");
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
    // VS Code's LineCommentCommand (1.143.0 `C1e`, 1.140 `qWe`) falls back to the block
    // comment: Markdown has `<!-- -->`.
    let mut ed = editor_with("x|", Some("markdown"), EditorOptions::default());
    exec(&mut ed, COMMENT);
    assert_eq!(marked(&ed), "<!-- x| -->");
}

#[test]
fn moving_a_column_zero_selection_onto_the_last_row_clamps_to_the_document_end() {
    let mut ed = editor("«a\n|»b");
    assert_eq!(exec(&mut ed, MOVE_DOWN), "b\n«a|»");
    assert_eq!(exec(&mut ed, "cursorRight"), "b\na|");
}

#[test]
fn indent_skips_empty_lines_only_inside_multi_line_selections() {
    // VS Code ShiftCommand: `!c && !isUnshift && m.length === 0` skips, c = single-line.
    assert_eq!(run("|", INDENT), "    |");
    assert_eq!(run("a\n|\nb", INDENT), "a\n    |\nb");
    assert_eq!(run("|\n|", INDENT), "    |\n    |");
    assert_eq!(run("«a\n\nb|»", INDENT), "«    a\n\n    b|»");
}

#[test]
fn copy_lines_copies_adjacent_cursor_rows_separately() {
    assert_eq!(run("a|\nb|\nc", COPY_DOWN), "a\na|\nb\nb|\nc");
    assert_eq!(run("a|\nb|\nc", COPY_UP), "a|\na\nb|\nb\nc");
    // Two cursors on one row copy it once.
    assert_eq!(run("a|b|\nc", COPY_DOWN), "ab\na|b|\nc");
    assert_eq!(run("x\r\na|b", COPY_DOWN), "x\r\nab\r\na|b");
}

#[test]
fn multi_cursor_move_indent_and_comment() {
    assert_eq!(run("a|\nx\nb|\ny", MOVE_DOWN), "x\na|\ny\nb|");
    assert_eq!(run("x\na|\nb|\nc", MOVE_UP), "a|\nb|\nx\nc");
    assert_eq!(run("a|\nb\nc|", INDENT), "    a|\nb\n    c|");
    assert_eq!(run("    a|\nb\n    c|", OUTDENT), "a|\nb\nc|");
    let rust = |m: &str| editor_with(m, Some("rust"), EditorOptions::default());
    let mut ed = rust("a|\n// b|");
    // Each cursor's line toggles on its own (VS Code runs one LineCommentCommand per
    // selection).
    assert_eq!(exec(&mut ed, COMMENT), "// a|\nb|");
}

#[test]
fn delete_lines_keeps_the_character_column() {
    assert_eq!(run("日本語|\nabcdef", DELETE), "abc|def");
    assert_eq!(run("abc|\n日本語", DELETE), "日本語|");
    // Columns are UTF-16 units, as in VS Code: "a😀b" ends at column 4.
    assert_eq!(run("a😀b|\nxyzw", DELETE), "xyzw|");
}

#[test]
fn delete_lines_makes_the_first_block_primary() {
    // VS Code sets the cursors in block order, and the first state is the primary.
    assert_eq!(run("a|\nb\nc|\nd", DELETE), "b‖\nd|");
}

#[test]
fn insert_line_keeps_the_primary_cursor() {
    assert_eq!(run("a‖b|\nc|", INSERT_AFTER), "ab\n‖\nc\n|");
    // Two cursors on one row come before the primary.
    assert_eq!(run("a|b|\nc‖\nd|", INSERT_AFTER), "ab\n|\nc\n‖\nd\n|");
    assert_eq!(run("a‖\nb|", INSERT_BEFORE), "‖\na\n|\nb");
}

#[test]
fn every_line_command_is_one_undo_step_and_redo_restores_its_selection() {
    let rust = |m: &str| editor_with(m, Some("rust"), EditorOptions::default());
    for (before, command) in [
        ("a|b\nc", COPY_DOWN),
        ("a|b\nc", COPY_UP),
        ("a\nb|c\nd", MOVE_UP),
        ("a|b\nc", DELETE),
        ("a|b\nc", INSERT_AFTER),
        ("a|b\nc", INSERT_BEFORE),
        ("«a\nb|»", INDENT),
        ("    a|\n    b|", OUTDENT),
        ("«a\nb|»", COMMENT),
    ] {
        let mut ed = rust(before);
        let after = exec(&mut ed, command);
        assert_ne!(after, before, "{command} changed nothing");
        assert_eq!(exec(&mut ed, "undo"), before, "undo {command}");
        assert_eq!(exec(&mut ed, "redo"), after, "redo {command}");
    }
}
