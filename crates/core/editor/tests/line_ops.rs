//! Line commands (VS Code 1.143.0): joinLines `C7i` WB 3102942, sortLines `m7i` / `g7i` (base
//! `nXt`, command `N1e` WB 3090732), reverseLines `v7i` WB 3096102, removeDuplicateLines `f7i`
//! WB 3095197, duplicateSelection `u7i` WB 3092928, trimTrailingWhitespace `tyt` WB 3097313
//! (command `tXt` WB 3082110).
use nv_editor::{
    EditorOptions,
    line_ops::collate,
    testing::{editor, editor_with, exec, run},
};
use std::cmp::Ordering::{Equal, Greater, Less};

const J: &str = "editor.action.joinLines";
const ASC: &str = "editor.action.sortLinesAscending";
const DESC: &str = "editor.action.sortLinesDescending";
const REV: &str = "editor.action.reverseLines";
const DEDUP: &str = "editor.action.removeDuplicateLines";
const DUP: &str = "editor.action.duplicateSelection";
const TRIM: &str = "editor.action.trimTrailingWhitespace";

fn text_after(marked: &str, id: &str) -> String {
    let mut ed = editor(marked);
    exec(&mut ed, id);
    ed.text()
}

#[test]
fn join_lines() {
    assert_eq!(run("a|\n  b", J), "a| b");
    assert_eq!(run("a |\nb", J), "a |b");
    assert_eq!(run("a  |\nb", J), "a |b");
    assert_eq!(text_after("a\t|\nb", J), "a b");
    assert_eq!(run("|\nb", J), "|b");
    assert_eq!(run("a|\n\t\tb", J), "a| b");
    assert_eq!(run("a|", J), "a|");
    assert_eq!(run("a|\n\nb", J), "a|\nb");
    assert_eq!(run("«a\nb\nc|»", J), "«a b c|»");
    assert_eq!(run("a|\nb|\nc", J), "a« b|»\nc");
    // Pre-audit T10-04: on the last line the line replaces itself and the cursor goes to its
    // end.
    assert_eq!(run("a|b", J), "ab|");
    // Pre-audit T10-05: the result whose range holds the old primary is the primary.
    assert_eq!(run("a‖\nb\nc|\nd", J), "a‖ b\nc| d");
    let mut ed = editor("a|\nb\nc");
    exec(&mut ed, J);
    assert_eq!(exec(&mut ed, "undo"), "a|\nb\nc");
}

#[test]
fn joins_with_multibyte_text_and_crlf() {
    assert_eq!(run("é|\r\n  ü", J), "é| ü");
    assert_eq!(run("a|\r\nb\r\nc", J), "a| b\r\nc");
    assert_eq!(run("😀|\n x", J), "😀| x");
}

#[test]
fn overlapping_joins_change_nothing() {
    // `executeEdits` throws on overlapping ranges (pre-audit R1): the single-line selection
    // joins lines 1–2 and the cursor lines 2–3.
    assert_eq!(run("«a|»\nb|\nc", J), "«a|»\nb|\nc");
}

#[test]
fn sort_lines() {
    assert_eq!(run("«b\na\nc|»", ASC), "«a\nb\nc|»");
    assert_eq!(run("«b\na\nc|»", DESC), "«c\nb\na|»");
    assert_eq!(run("b|\na\nc", ASC), "«a\nb\nc|»");
    assert_eq!(run("«b\na\n|»c", ASC), "«a\nb\n|»c");
    // The column-0 end row is not sorted.
    assert_eq!(run("«b\na\n|»0", ASC), "«a\nb\n|»0");
    assert_eq!(run("a|\nb", ASC), "a|\nb");
    assert_eq!(run("«b|»", ASC), "«b|»");
    assert_eq!(run("«b\nA\na\nB|»", ASC), "«a\nA\nb\nB|»");
    // Pre-audit T10-07: a cursor at column 1 is a range of no lines, so nothing runs.
    assert_eq!(run("«b\na|»\n|c", ASC), "«b\na|»\n|c");
    // Pre-audit T10-18: the lines are joined with the document's line ending.
    assert_eq!(text_after("«b\r\na|»", ASC), "a\r\nb");
    let mut ed = editor("«b\na|»");
    exec(&mut ed, ASC);
    assert_eq!(exec(&mut ed, "undo"), "«b\na|»");
}

#[test]
fn overlapping_sorts_drop_the_later_selection() {
    // `executeCommands` (pre-audit R1): both selections hold line 2; the primary (the last) is
    // selection 0 in VS Code's order, so the first one loses.
    assert_eq!(run("«c\nb|»«x\na|»", ASC), "c\na«\nbx|»");
}

#[test]
fn collate_orders_like_the_root_collation() {
    assert_eq!(collate("a", "A"), Less);
    assert_eq!(collate("A", "b"), Less);
    assert_eq!(collate("b", "B"), Less);
    assert_eq!(collate("10", "2"), Less);
    assert_eq!(collate("_a", "-a"), Less);
    assert_eq!(collate("-a", "1"), Less);
    assert_eq!(collate("1", "a"), Less);
    assert_eq!(collate("é", "e"), Greater);
    assert_eq!(collate("é", "f"), Less);
    assert_eq!(collate("ß", "ss"), Greater);
    assert_eq!(collate("a", "a"), Equal);
    // Pre-audit T10-08: C0 controls other than TAB, LF, VT, FF and CR are ignorable.
    assert_eq!(collate("a\u{1}b", "ab"), Equal);
    assert_eq!(collate(" a", "a"), Less);
    let sorted = |mut v: Vec<&'static str>| {
        v.sort_by(|a, b| collate(a, b));
        v
    };
    assert_eq!(sorted(vec!["b", "A", "a", "B"]), ["a", "A", "b", "B"]);
    assert_eq!(sorted(vec!["10", "2", "1"]), ["1", "10", "2"]);
    assert_eq!(sorted(vec!["a", "_a", "-a", "1"]), ["_a", "-a", "1", "a"]);
    assert_eq!(sorted(vec!["z", "Ä", "a"]), ["a", "Ä", "z"]);
}

#[test]
fn reverse_lines() {
    assert_eq!(run("a|\nb\nc", REV), "c\nb\na|");
    // Each position moves to its mirrored line and keeps its column.
    assert_eq!(run("«a\nb|»\nc", REV), "b«|\n»a\nc");
    assert_eq!(run("a\nb\n|", REV), "b\na\n|");
    // A multi-line selection's column-0 end row is not reversed and keeps its position.
    assert_eq!(run("«a\nb\n|»c", REV), "b\n«a\n|»c");
    // Pre-audit T10-07: reverse drops a column-1 end only for a multi-line selection.
    assert_eq!(run("«b\na|»\n|c", REV), "a«|\n»b\n|c");
    // Pre-audit T10-18.
    assert_eq!(text_after("«b\r\na|»", REV), "a\r\nb");
}

#[test]
fn reverse_and_dedup_change_nothing_when_their_ranges_overlap() {
    // `executeEdits` throws (pre-audit R1): two cursors on one line give the same range.
    assert_eq!(run("a|b|\nc", REV), "a|b|\nc");
    assert_eq!(run("a|b|\na", DEDUP), "a|b|\na");
}

#[test]
fn remove_duplicate_lines() {
    assert_eq!(run("«a\nb\na\nc|»", DEDUP), "«a\nb\nc|»");
    // Pre-audit T10-12: the stand-in keeps the cursor where the replace leaves it.
    assert_eq!(run("a|\nb\na", DEDUP), "a|\nb");
    assert_eq!(run("|", DEDUP), "|");
    // The end line counts even at column 1, and the selection becomes the kept lines.
    assert_eq!(run("«a\na\n|»b", DEDUP), "«a\nb|»");
    // Pre-audit T10-18.
    assert_eq!(text_after("«a\r\na\r\nb|»", DEDUP), "a\r\nb");
}

#[test]
fn duplicate_selection() {
    assert_eq!(run("ab|\ncd", DUP), "ab\nab|\ncd");
    assert_eq!(run("x«ab|»y", DUP), "xab«ab|»y");
    assert_eq!(run("«a|» «b|»", DUP), "a«a|» b«b|»");
    // Pre-audit T10-13: one copy per cursor (inserts at one point do not conflict), and the
    // copy is always selected forward.
    assert_eq!(run("a|b|", DUP), "ab\nab\na|b|");
    assert_eq!(run("x«|ab»y", DUP), "xab«ab|»y");
    assert_eq!(run("a\n|\nb", DUP), "a\n\n|\nb");
    assert_eq!(run("ab|\r\ncd", DUP), "ab\r\nab|\r\ncd");
}

#[test]
fn trim_trailing_whitespace() {
    // Pre-audit T10-14: from a key or the palette every line is trimmed, the cursor's too, and
    // only the primary selection is kept (tracked).
    assert_eq!(run("a  |\nb \t\nc", TRIM), "a|\nb\nc");
    assert_eq!(run("a |  \nb", TRIM), "a|\nb");
    assert_eq!(run("|a  \nb", TRIM), "|a\nb");
    assert_eq!(run("  \nx|", TRIM), "\nx|");
    assert_eq!(run("a  \r\nb|", TRIM), "a\r\nb|");
    assert_eq!(run("a  |\nb  |", TRIM), "a\nb|");
    let mut ed = editor("a  \nb  |");
    exec(&mut ed, TRIM);
    assert_eq!(exec(&mut ed, "undo"), "a  \nb  |");
}

#[test]
fn trim_in_regex_and_strings_follows_the_option() {
    let src = "let s = \"a  \nb\";|";
    let mut ed = editor_with(src, Some("rust"), EditorOptions::default());
    exec(&mut ed, TRIM);
    assert_eq!(ed.text(), "let s = \"a\nb\";");
    let opts = EditorOptions {
        trim_in_regex_and_strings: false,
        ..EditorOptions::default()
    };
    let mut ed = editor_with(src, Some("rust"), opts);
    exec(&mut ed, TRIM);
    assert_eq!(ed.text(), "let s = \"a  \nb\";");
}
