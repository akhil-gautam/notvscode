use nv_editor::{
    EditorOptions,
    testing::{editor, editor_with, exec, marked, run, type_into},
};
use nv_text::{SelRange, Selections};

const CMD_D: &str = "editor.action.addSelectionToNextFindMatch";

#[test]
fn select_all_selects_the_document() {
    assert_eq!(run("a|b\nc", "editor.action.selectAll"), "«ab\nc|»");
}

#[test]
fn cmd_d_expands_to_the_word_then_adds_whole_word_case_sensitive_matches() {
    let mut ed = editor("fo|o foobar Foo foo");
    assert_eq!(exec(&mut ed, CMD_D), "«foo|» foobar Foo foo");
    // The added match is not the primary: VS Code's `selections.concat(match)`.
    assert_eq!(exec(&mut ed, CMD_D), "«foo‖» foobar Foo «foo|»");
    // Wrapping finds a match that is already selected: nothing changes.
    assert_eq!(exec(&mut ed, CMD_D), "«foo‖» foobar Foo «foo|»");
    assert_eq!(type_into(&mut ed, "x"), "x‖ foobar Foo x|");
}

#[test]
fn cmd_d_from_a_user_selection_is_case_insensitive_substring_and_wraps() {
    let mut ed = editor("Foo foobar «foo|»");
    assert_eq!(exec(&mut ed, CMD_D), "«Foo|» foobar «foo|»");
    // The search continues after the last match added, not after the primary.
    assert_eq!(exec(&mut ed, CMD_D), "«Foo|» «foo|»bar «foo|»");
}

#[test]
fn cmd_d_searches_the_text_literally() {
    assert_eq!(run("a.b axb «a.b|»", CMD_D), "«a.b|» axb «a.b|»");
    assert_eq!(run("«(|»x (", CMD_D), "«(‖»x «(|»");
    // Case-insensitive matching folds non-ASCII letters and keeps byte offsets right.
    assert_eq!(run("ÄÖ x «äö|»", CMD_D), "«ÄÖ|» x «äö|»");
}

#[test]
fn cmd_d_with_a_two_megabyte_selection_finds_the_next_copy() {
    let big = "ab".repeat(1 << 20);
    let text = format!("{big}\n{big}");
    let mut ed = editor_with("|", None, EditorOptions::default());
    ed.run(
        "type",
        &nv_command::Args(serde_json::json!({ "text": text })),
    )
    .unwrap();
    ed.set_selections(Selections::single(SelRange::new(0, big.len())));
    ed.run(CMD_D, &nv_command::Args::none()).unwrap();
    let ranges: Vec<_> = ed.selections().ranges().iter().map(|r| r.range()).collect();
    assert_eq!(ranges, vec![0..big.len(), big.len() + 1..text.len()]);
    assert_eq!(ed.selections().primary_index(), 0);
}

#[test]
fn cmd_d_with_several_selections_of_different_text_selects_their_words() {
    // VS Code: without a session, selections that do not all hold the same text are each
    // expanded to their word, and no match is added.
    let mut ed = editor("a|b c|d ab");
    assert_eq!(exec(&mut ed, CMD_D), "«ab|» «cd|» ab");
    assert_eq!(exec(&mut ed, CMD_D), "«ab|» «cd|» ab");
    // The same text in every selection starts a session.
    assert_eq!(run("«ab‖» «ab|» x ab", CMD_D), "«ab‖» «ab|» x «ab|»");
}

#[test]
fn cmd_d_session_ends_when_the_selection_changes_elsewhere() {
    let mut ed = editor("a|b ab");
    exec(&mut ed, CMD_D);
    ed.mouse_down(1, nv_editor::ClickKind::Single, false, false);
    assert_eq!(exec(&mut ed, CMD_D), "«ab|» ab");
}

#[test]
fn select_highlights_selects_every_match_and_keeps_the_one_at_the_cursor_primary() {
    let sh = "editor.action.selectHighlights";
    assert_eq!(
        run("foo x fo|o foox foo", sh),
        "«foo|» x «foo‖» foox «foo|»"
    );
    // From a user selection: case-insensitive substrings.
    assert_eq!(run("«Ab|» xab AB", sh), "«Ab‖» x«ab|» «AB|»");
    assert_eq!(run("a | b", sh), "a | b");
    assert_eq!(run("fo|o foo", "editor.action.changeAll"), "«foo‖» «foo|»");
    let options = EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    };
    let mut ro = editor_with("fo|o foo", None, options);
    assert_eq!(exec(&mut ro, "editor.action.changeAll"), "fo|o foo");
    assert_eq!(exec(&mut ro, sh), "«foo‖» «foo|»");
    let _ = marked(&ro);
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
    // VS Code `cancelSelection` keeps only the primary cursor, collapsed to its head.
    assert_eq!(run("«a|»b«c|»", "cancelSelection"), "abc|");
    assert_eq!(run("«a‖»b«c|»", "cancelSelection"), "a|bc");
    assert_eq!(run("a|b|c", "removeSecondaryCursors"), "ab|c");
}
