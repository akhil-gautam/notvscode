use nv_command::Args;
use nv_editor::{
    EditorOptions,
    testing::{bracket_scans, editor, editor_with, exec, run, type_into},
};
use std::time::Duration;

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

fn rust(marked: &str) -> nv_editor::Editor {
    editor_with(marked, Some("rust"), EditorOptions::default())
}

#[test]
fn brackets_and_quotes_auto_close_before_whitespace_or_closers() {
    assert_eq!(type_into(&mut editor("|"), "("), "(|)");
    assert_eq!(type_into(&mut editor("f|;"), "("), "f(|);");
    assert_eq!(type_into(&mut editor("|x"), "("), "(|x");
    assert_eq!(type_into(&mut rust("|"), "\""), "\"|\"");
    assert_eq!(type_into(&mut rust("don|"), "\""), "don\"|");
    assert_eq!(type_into(&mut editor("[|]"), "{"), "[{|}]");
}

#[test]
fn auto_closing_pairs_come_from_the_language_configuration() {
    // Rust has no `'` pair (lifetimes); plain text pairs only brackets.
    assert_eq!(type_into(&mut rust("fn f<|>()"), "'"), "fn f<'|>()");
    assert_eq!(type_into(&mut editor("|"), "\""), "\"|");
    let ts = |m: &str| editor_with(m, Some("typescript"), EditorOptions::default());
    assert_eq!(type_into(&mut ts("|"), "'"), "'|'");
    assert_eq!(type_into(&mut ts("|"), "`"), "`|`");
    // Python's multi-char opens: `f"` closes with `"` although `f` is a word char.
    let py = |m: &str| editor_with(m, Some("python"), EditorOptions::default());
    assert_eq!(type_into(&mut py("x = f|"), "\""), "x = f\"|\"");
    assert_eq!(type_into(&mut py("x = g|"), "\""), "x = g\"|");
}

#[test]
fn quotes_do_not_auto_close_inside_strings_or_comments() {
    assert_eq!(
        type_into(&mut rust("let s = \"a | b\";"), "\""),
        "let s = \"a \"| b\";"
    );
    let ts = |m: &str| editor_with(m, Some("typescript"), EditorOptions::default());
    assert_eq!(type_into(&mut ts("// it |"), "'"), "// it '|");
    assert_eq!(type_into(&mut ts("x = |"), "'"), "x = '|'");
    assert_eq!(type_into(&mut ts("// x |"), "("), "// x (|)");
    // VS Code classifies by the token before the cursor (`findTokenIndexAtOffset(e-2)`):
    // right after a closing quote or `*/` is still inside the string or comment.
    assert_eq!(type_into(&mut rust("x(\"a\"|)"), "\""), "x(\"a\"\"|)");
    assert_eq!(type_into(&mut ts("x = 'a'|"), "'"), "x = 'a''|");
    assert_eq!(type_into(&mut ts("/* a */|"), "'"), "/* a */'|");
    // At a line start the token is the one at the cursor.
    assert_eq!(type_into(&mut ts("x = 1;\n|"), "'"), "x = 1;\n'|'");
}

#[test]
fn auto_close_before_differs_for_brackets_and_quotes() {
    // VS Code's languageDefined defaults: brackets also close before quotes and backticks.
    assert_eq!(type_into(&mut editor("|\""), "("), "(|)\"");
    assert_eq!(type_into(&mut editor("|`"), "["), "[|]`");
    assert_eq!(type_into(&mut rust("|\""), "\""), "\"|\"");
    assert_eq!(type_into(&mut rust("|'"), "\""), "\"|'");
}

#[test]
fn surrounding_pairs_come_from_the_language_configuration() {
    assert_eq!(type_into(&mut rust("«T|»"), "<"), "<«T|»>");
    assert_eq!(type_into(&mut rust("«ab|»"), "'"), "'|");
    assert_eq!(type_into(&mut editor("«ab|»"), "`"), "`«ab|»`");
    // A selection of whitespace only is replaced, not surrounded (nor auto-closed: VS Code
    // auto-closes only at empty selections).
    assert_eq!(type_into(&mut editor("a«  |»b"), "("), "a(|b");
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
fn an_auto_closed_pair_is_its_own_undo_step() {
    // VS Code `_runAutoClosingOpenCharType`: `shouldPushStackElementBefore: true,
    // shouldPushStackElementAfter: false`, so the typing after the pair joins it.
    let mut ed = editor("|");
    type_into(&mut ed, "a");
    type_into(&mut ed, "b");
    assert_eq!(type_into(&mut ed, "("), "ab(|)");
    assert_eq!(exec(&mut ed, "undo"), "ab|");
    let mut ed = editor("|");
    for c in ["a", "(", "x"] {
        type_into(&mut ed, c);
    }
    assert_eq!(exec(&mut ed, "undo"), "a|");
}

#[test]
fn a_bracket_does_not_auto_close_before_an_unmatched_closer() {
    // VS Code `getAutoClosingPairClose`: brackets skip auto-closing when
    // `bracketPairs.hasUnmatchedClosingBracketAfter(position, pair.open)`.
    assert_eq!(type_into(&mut editor("|)"), "("), "(|)");
    assert_eq!(type_into(&mut editor("f(a|))"), "("), "f(a(|))");
    assert_eq!(type_into(&mut editor("|\n}\n"), "{"), "{|\n}\n");
    // Anywhere after the cursor counts, not just the next char.
    assert_eq!(type_into(&mut editor("x |\nfoo)"), "("), "x (|\nfoo)");
    // Matched closers after it, or unmatched ones of another kind, do not stop it.
    assert_eq!(type_into(&mut editor("(|)"), "("), "((|))");
    assert_eq!(type_into(&mut editor("| ]"), "("), "(|) ]");
    // An unmatched closer before the cursor does not either.
    assert_eq!(type_into(&mut editor(") |"), "("), ") (|)");
    // A closer that ends an outer pair is matched, so the inner opener is not balanced by it.
    assert_eq!(type_into(&mut editor("( [ ) |"), "["), "( [ ) [|]");
    // Brackets in strings and comments are not brackets (VS Code tokenizes them).
    let rust = |m: &str| editor_with(m, Some("rust"), EditorOptions::default());
    assert_eq!(type_into(&mut rust("f|; // )"), "("), "f(|); // )");
    assert_eq!(
        type_into(&mut rust("f|; let s = \")\";"), "("),
        "f(|); let s = \")\";"
    );
    assert_eq!(type_into(&mut rust("f|; )"), "("), "f(|; )");
    // Quotes and non-bracket pairs are never checked; JSON's brackets are only {} and [].
    let json = |m: &str| editor_with(m, Some("json"), EditorOptions::default());
    assert_eq!(type_into(&mut json("[|) ]"), "("), "[(|)) ]");
    // TypeScript's `${` opens a curly pair.
    let ts = |m: &str| editor_with(m, Some("typescript"), EditorOptions::default());
    assert_eq!(type_into(&mut ts("x = |;\n${a}"), "{"), "x = {|};\n${a}");
}

#[test]
fn the_unmatched_closer_check_scans_the_text_once_per_keystroke() {
    // 1 MB of plain text, a cursor at each of 100 line ends: one scan, not one per cursor.
    let marked = format!("{}|\n", "x".repeat(10_000)).repeat(100);
    let mut ed = editor(&marked);
    type_into(&mut ed, "(");
    assert_eq!(bracket_scans(&ed), 1);
    assert_eq!(ed.text(), format!("{}()\n", "x".repeat(10_000)).repeat(100));
    // An unmatched closer after the last cursor stops every one of them, still in one scan.
    let mut ed = editor(&format!("{marked})"));
    type_into(&mut ed, "(");
    assert_eq!(bracket_scans(&ed), 1);
    assert_eq!(
        ed.text(),
        format!("{}(\n", "x".repeat(10_000)).repeat(100) + ")"
    );
}

#[test]
fn without_accurate_tokens_brackets_auto_close_before_unmatched_closers() {
    // VS Code `hasUnmatchedClosingBracketAfter`: `if(!this.textModel.tokenization
    // .hasAccurateTokensForLine(this.textModel.getLineCount()))return!1`. A parse that timed
    // out leaves no tree, so no tokens.
    let mut ed = rust(&format!(
        "{}x|\n)",
        "fn f() { let x = [1, 2, 3]; }\n".repeat(4000)
    ));
    ed.syntax().unwrap().set_parse_timeout(Duration::ZERO);
    type_into(&mut ed, "y");
    type_into(&mut ed, "(");
    assert_eq!(bracket_scans(&ed), 0);
    assert!(
        ed.text().ends_with("xy()\n)"),
        "{:?}",
        &ed.text()[ed.text().len() - 8..]
    );
}

#[test]
fn texts_too_long_for_the_bracket_tree_auto_close_before_unmatched_closers() {
    // VS Code builds the bracket pair tree only when `canBuildAST`:
    // `getValueLength()<=5e6` (UTF-16 units).
    let at_limit = format!("|\n{})", "a".repeat(5_000_000 - 2));
    assert!(type_into(&mut editor(&at_limit), "(").starts_with("(|\n"));
    let over = format!("|\n{})", "a".repeat(5_000_000 - 1));
    let mut ed = editor(&over);
    type_into(&mut ed, "(");
    assert_eq!(bracket_scans(&ed), 0);
    assert!(ed.text().starts_with("()\n"));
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
        "  x = {\n    |\n  }"
    );
    assert_eq!(
        type_into(&mut editor("    x = {|}"), "\n"),
        "    x = {\n        |\n    }"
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
    // Pre-audit T9-07: one whitespace char is enough on the right (`_deleteWordRightWhitespace`
    // fires when `i < n`); the left needs two (`n + 1 < i`).
    assert_eq!(run("foo| bar", "deleteWordRight"), "foo|bar");
    assert_eq!(run("foo|\tbar", "deleteWordRight"), "foo|bar");
    assert_eq!(run("foo |bar", "deleteWordLeft"), "|bar");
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
        &ed.rope(),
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

#[test]
fn word_deletes_and_tab_are_their_own_undo_steps() {
    let mut ed = editor("a b c|");
    for _ in 0..3 {
        exec(&mut ed, "deleteWordLeft");
    }
    assert_eq!(exec(&mut ed, "undo"), "a |");
    assert_eq!(exec(&mut ed, "undo"), "a b |");
    let mut ed = editor("|a b c");
    exec(&mut ed, "deleteWordRight");
    exec(&mut ed, "deleteWordRight");
    assert_eq!(exec(&mut ed, "undo"), "| b c");
    let mut ed = editor("|");
    type_into(&mut ed, "a");
    exec(&mut ed, "tab");
    type_into(&mut ed, "b");
    assert_eq!(exec(&mut ed, "undo"), "a   |");
    assert_eq!(exec(&mut ed, "undo"), "a|");
    assert_eq!(exec(&mut ed, "undo"), "|");
}

#[test]
fn delete_all_left_with_a_selection_deletes_from_the_start_of_its_line() {
    assert_eq!(run("ab«cd|»ef", "deleteAllLeft"), "|ef");
    assert_eq!(run("x\nab«cd\ne|»f", "deleteAllLeft"), "x\n|f");
}

#[test]
fn deleting_an_auto_closed_pair_forgets_it() {
    // (Before an unmatched `)` VS Code would not auto-close; this one is matched.)
    let mut ed = editor("(|)");
    assert_eq!(type_into(&mut ed, "("), "((|))");
    assert_eq!(exec(&mut ed, "deleteLeft"), "(|)");
    // The user's own `)` is not overtyped.
    assert_eq!(type_into(&mut ed, ")"), "()|)");
}

#[test]
fn overtyping_a_closer_is_what_redo_restores() {
    let mut ed = editor("|");
    for s in ["(", "a", ")"] {
        type_into(&mut ed, s);
    }
    assert_eq!(exec(&mut ed, "undo"), "|");
    assert_eq!(exec(&mut ed, "redo"), "(a)|");
}

#[test]
fn enter_before_whitespace_and_a_closer_splits_onto_three_lines() {
    // VS Code's close-bracket rule is `^\s*}`: the whitespace stays before the closer.
    assert_eq!(type_into(&mut editor("{|  }"), "\n"), "{\n    |\n  }");
}

#[test]
fn tab_size_is_clamped_when_the_editor_is_created() {
    for (asked, got) in [(0, 1), (8, 8), (1000, 100)] {
        let options = EditorOptions {
            tab_size: asked,
            ..EditorOptions::default()
        };
        let mut ed = editor_with("|x", None, options);
        assert_eq!(ed.options.tab_size, got);
        exec(&mut ed, "tab");
        exec(&mut ed, "deleteLeft");
        assert_eq!(nv_editor::testing::marked(&ed), "|x");
    }
}

/// Tab fills to the next stop in cells (`visibleColumnFromColumn2`): a fullwidth char is two.
#[test]
fn tab_stops_count_fullwidth_chars_as_two_cells() {
    assert_eq!(run("\u{65e5}|x", "tab"), "\u{65e5}  |x");
    assert_eq!(run("\u{65e5}\u{65e5}|x", "tab"), "\u{65e5}\u{65e5}    |x");
    assert_eq!(run("\u{1f600}|x", "tab"), "\u{1f600}  |x");
}
