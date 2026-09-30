use nv_command::Args;
use nv_editor::{
    EditorOptions,
    testing::{editor, editor_with, exec, run, type_into},
};

#[test]
fn typing_replaces_every_selection() {
    assert_eq!(type_into(&mut editor("a|c"), "b"), "ab|c");
    assert_eq!(type_into(&mut editor("«ab|»c"), "x"), "x|c");
    assert_eq!(type_into(&mut editor("a|\nb|"), "z"), "az|\nbz|");
    assert_eq!(type_into(&mut editor("|"), "héllo"), "héllo|");
}

#[test]
fn type_without_text_is_bad_args() {
    let mut ed = editor("|");
    assert!(ed.run("type", &Args::none()).is_err());
}

#[test]
fn brackets_and_quotes_auto_close_before_whitespace_or_closers() {
    assert_eq!(type_into(&mut editor("|"), "("), "(|)");
    assert_eq!(type_into(&mut editor("f|;"), "("), "f(|);");
    assert_eq!(type_into(&mut editor("|x"), "("), "(|x");
    assert_eq!(type_into(&mut editor("|"), "\""), "\"|\"");
    assert_eq!(type_into(&mut editor("don|"), "'"), "don'|");
    assert_eq!(type_into(&mut editor("[|]"), "{"), "[{|}]");
}

#[test]
fn typing_a_closer_overtypes_an_auto_inserted_one() {
    let mut ed = editor("|");
    type_into(&mut ed, "(");
    type_into(&mut ed, "a");
    assert_eq!(type_into(&mut ed, ")"), "(a)|");
    // A closer the user typed themselves is not overtyped.
    assert_eq!(type_into(&mut editor("(|)"), ")"), "()|)");
}

#[test]
fn moving_away_forgets_auto_closed_pairs() {
    let mut ed = editor("|");
    type_into(&mut ed, "(");
    exec(&mut ed, "cursorLeft");
    exec(&mut ed, "cursorRight");
    assert_eq!(type_into(&mut ed, ")"), "()|)");
}

#[test]
fn opening_bracket_surrounds_a_selection() {
    assert_eq!(type_into(&mut editor("«ab|»"), "("), "(«ab|»)");
    assert_eq!(type_into(&mut editor("«|ab»"), "\""), "\"«|ab»\"");
}

#[test]
fn auto_closing_can_be_turned_off() {
    let options = EditorOptions {
        auto_closing_brackets: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("|", None, options);
    assert_eq!(type_into(&mut ed, "("), "(|");
}

#[test]
fn enter_keeps_indentation_and_indents_after_openers() {
    assert_eq!(type_into(&mut editor("    foo|"), "\n"), "    foo\n    |");
    assert_eq!(type_into(&mut editor("fn a() {|"), "\n"), "fn a() {\n    |");
    assert_eq!(
        type_into(&mut editor("  x = {|}"), "\n"),
        "  x = {\n      |\n  }"
    );
    assert_eq!(type_into(&mut editor("a|b|"), "\n"), "a\n|b\n|");
}

#[test]
fn enter_uses_the_buffer_line_ending() {
    assert_eq!(type_into(&mut editor("a\r\nb|"), "\n"), "a\r\nb\r\n|");
}

#[test]
fn delete_left_handles_pairs_tab_stops_graphemes_and_joins() {
    let mut ed = editor("|");
    type_into(&mut ed, "(");
    assert_eq!(exec(&mut ed, "deleteLeft"), "|");
    assert_eq!(run("      |x", "deleteLeft"), "    |x");
    assert_eq!(run("    |x", "deleteLeft"), "|x");
    assert_eq!(run("a e\u{301}|", "deleteLeft"), "a |");
    assert_eq!(run("a\r\n|b", "deleteLeft"), "a|b");
    assert_eq!(run("«abc|»d", "deleteLeft"), "|d");
    assert_eq!(run("|ab", "deleteLeft"), "|ab");
}

#[test]
fn delete_right_mirrors_delete_left() {
    assert_eq!(run("a|bc", "deleteRight"), "a|c");
    assert_eq!(run("a|\nb", "deleteRight"), "a|b");
    assert_eq!(run("ab|", "deleteRight"), "ab|");
    assert_eq!(run("|👍🏽x", "deleteRight"), "|x");
}

#[test]
fn word_deletes_follow_vs_code_rules() {
    assert_eq!(run("foo bar|", "deleteWordLeft"), "foo |");
    assert_eq!(run("foo   |bar", "deleteWordLeft"), "foo|bar");
    assert_eq!(run("foo.|", "deleteWordLeft"), "foo|");
    assert_eq!(run("a\n|b", "deleteWordLeft"), "a|b");
    assert_eq!(run("|foo bar", "deleteWordRight"), "| bar");
    assert_eq!(run("foo|   bar", "deleteWordRight"), "foo|bar");
    assert_eq!(run("a|\nb", "deleteWordRight"), "a|b");
}

#[test]
fn delete_all_left_deletes_to_line_start() {
    assert_eq!(run("ab\ncd|ef", "deleteAllLeft"), "ab\n|ef");
    assert_eq!(run("ab\n|cd", "deleteAllLeft"), "ab|cd");
}

#[test]
fn overlapping_deletes_from_many_cursors_merge() {
    assert_eq!(run("ab|c|", "deleteLeft"), "a|");
    assert_eq!(run("a|b|c", "deleteWordLeft"), "|c");
}

#[test]
fn tab_inserts_to_the_next_tab_stop_or_indents_lines() {
    assert_eq!(run("|x", "tab"), "    |x");
    assert_eq!(run("ab|x", "tab"), "ab  |x");
    // A selection starting at column 0 keeps covering the new indentation.
    assert_eq!(run("«a\nb|»", "tab"), "«    a\n    b|»");
    assert_eq!(run("x«a\nb|»", "tab"), "    x«a\n    b|»");
    let options = EditorOptions {
        insert_spaces: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a|", None, options);
    assert_eq!(exec(&mut ed, "tab"), "a\t|");
}

#[test]
fn outdent_removes_one_level() {
    assert_eq!(run("      |x", "outdent"), "    |x");
    assert_eq!(run("\t|x", "outdent"), "|x");
}

#[test]
fn consecutive_typing_is_one_undo_step() {
    let mut ed = editor("|");
    for c in ["a", "b", "c"] {
        type_into(&mut ed, c);
    }
    assert_eq!(exec(&mut ed, "undo"), "|");
    assert_eq!(exec(&mut ed, "redo"), "abc|");
}

#[test]
fn typing_over_a_selection_is_one_undo_step() {
    let mut ed = editor("x «foo|» y");
    for c in ["b", "a", "r"] {
        type_into(&mut ed, c);
    }
    assert_eq!(exec(&mut ed, "undo"), "x «foo|» y");
    assert_eq!(exec(&mut ed, "redo"), "x bar| y");
}

#[test]
fn a_cursor_move_breaks_the_undo_group() {
    let mut ed = editor("|");
    type_into(&mut ed, "a");
    exec(&mut ed, "cursorLeft");
    exec(&mut ed, "cursorRight");
    type_into(&mut ed, "b");
    assert_eq!(exec(&mut ed, "undo"), "a|");
}

#[test]
fn read_only_editors_ignore_edits() {
    let options = EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    };
    let mut ed = editor_with("a|", None, options);
    assert_eq!(type_into(&mut ed, "b"), "a|");
    assert_eq!(exec(&mut ed, "deleteLeft"), "a|");
    assert_eq!(exec(&mut ed, "cursorLeft"), "|a");
}

#[test]
fn edits_keep_syntax_in_sync() {
    let mut ed = editor_with("fn main() {}|", Some("rust"), EditorOptions::default());
    type_into(&mut ed, "\n");
    type_into(&mut ed, "fn b() {}");
    let fresh = nv_syntax::SyntaxState::new(
        nv_syntax::LanguageRegistry::builtin()
            .by_id("rust")
            .unwrap(),
        ed.rope(),
    );
    let mut fresh = fresh;
    let len = ed.rope().len_bytes();
    assert_eq!(ed.highlights(0..len), fresh.highlights(0..len));
}

#[test]
fn undo_and_redo_restore_selections() {
    let mut ed = editor("«ab|»c");
    type_into(&mut ed, "x");
    assert_eq!(exec(&mut ed, "undo"), "«ab|»c");
    assert_eq!(exec(&mut ed, "redo"), "x|c");
    assert_eq!(exec(&mut ed, "redo"), "x|c");
}

#[test]
fn enter_is_an_undo_stop_before_the_line_break_only() {
    let mut ed = editor("|");
    for s in ["a", "b", "c", "\n", "d", "e", "f"] {
        type_into(&mut ed, s);
    }
    assert_eq!(exec(&mut ed, "undo"), "abc|");
    assert_eq!(exec(&mut ed, "undo"), "|");
}
