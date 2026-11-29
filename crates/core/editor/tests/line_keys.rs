//! Emacs and macOS line keys and the transposes (VS Code 1.143.0: `cursorLineStart` /
//! `cursorLineEnd` WB 699143 / 700947, `deleteAllRight` `w7i` WB 3102095,
//! `expandLineSelection` WB 522902, `lineBreakInsert` WB 711788, `transposeLetters` `N8i`
//! WB 2313696, `editor.action.transpose` `k7i` WB 3104931).
use nv_editor::{
    EditorOptions,
    testing::{editor, editor_with, exec, run, type_into},
};

const LETTERS: &str = "editor.action.transposeLetters";
const AROUND: &str = "editor.action.transpose";

#[test]
fn cursor_line_start_and_end_ignore_indentation() {
    assert_eq!(run("  a|b", "cursorLineStart"), "|  ab");
    assert_eq!(run("a|b\ncd", "cursorLineEnd"), "ab|\ncd");
    assert_eq!(run("a|b", "cursorLineStartSelect"), "«|a»b");
    assert_eq!(run("a|b", "cursorLineEndSelect"), "a«b|»");
    assert_eq!(run("a|b\nc|d", "cursorLineStart"), "|ab\n|cd");
    assert_eq!(run("é|e😀", "cursorLineEnd"), "ée😀|");
    // Pre-audit T8-01: the model line, from the head, whatever the selection.
    assert_eq!(run("«a\nb|»c", "cursorLineStart"), "a\n|bc");
    assert_eq!(run("x«a\nb|»c", "cursorLineStartSelect"), "x«a\n|»bc");
    assert_eq!(run("a\r\nb|", "cursorLineStart"), "a\r\n|b");
}

#[test]
fn delete_all_right() {
    let id = "deleteAllRight";
    assert_eq!(run("a|bc\nd", id), "a|\nd");
    assert_eq!(run("abc|\nd", id), "abc|d");
    assert_eq!(run("abc|\r\nd", id), "abc|d");
    assert_eq!(run("abc|", id), "abc|");
    assert_eq!(run("a|b|c", id), "a|");
    assert_eq!(run("a|b\nc|d", id), "a|\nc|");
    assert_eq!(run("x«ab|»c", id), "x|c");
    // Pre-audit T8-06: later cursors follow the removed line breaks (VS Code's
    // `_getEndCursorState` never counts them; the port does), and the range that holds the
    // old primary is the primary.
    assert_eq!(run("ab|\ncd|\nef", id), "ab|cd|ef");
    assert_eq!(run("a‖b\nc|d", id), "a‖\nc|");
    // Touching ranges merge (`intersectRanges` is not null for them).
    assert_eq!(run("«a|»«b|»c", id), "|c");
    let mut ed = editor("a|bc\nd|e");
    exec(&mut ed, id);
    assert_eq!(exec(&mut ed, "undo"), "a|bc\nd|e");
}

#[test]
fn expand_line_selection() {
    let id = "expandLineSelection";
    let mut ed = editor("a|b\ncd\ne");
    assert_eq!(exec(&mut ed, id), "«ab\n|»cd\ne");
    assert_eq!(exec(&mut ed, id), "«ab\ncd\n|»e");
    assert_eq!(exec(&mut ed, id), "«ab\ncd\ne|»");
    assert_eq!(exec(&mut ed, id), "«ab\ncd\ne|»");
    assert_eq!(run("ab\nc|d", id), "ab\n«cd|»");
    assert_eq!(run("a«b\nc|»d\ne", id), "«ab\ncd\n|»e");
    // The result is always forward.
    assert_eq!(run("a«|b\nc»d\ne", id), "«ab\ncd\n|»e");
}

#[test]
fn line_break_insert_keeps_the_cursor_before_the_break() {
    let id = "lineBreakInsert";
    assert_eq!(run("  a|b", id), "  a|\n  b");
    assert_eq!(run("a|b\nc", id), "a|\nb\nc");
    assert_eq!(run("a|b|c", id), "a|\nb|\nc");
    assert_eq!(run("a\r\nb|c", id), "a\r\nb|\r\nc");
    // Pre-audit T8-09: Enter's edit (the bracket rule too), every cursor at its start.
    let mut ed = editor_with("fn f() {|}", Some("rust"), EditorOptions::default());
    exec(&mut ed, id);
    assert_eq!(ed.text(), "fn f() {\n    \n}");
    assert_eq!(ed.selections().primary().head, 8);
    assert_eq!(exec(&mut ed, "undo"), "fn f() {|}");
    // A selection is replaced and the cursor stays at its start (`TCe`).
    assert_eq!(run("a«b|»c", id), "a|\nc");
    // `pushUndoStop()` first: the typing before it is its own step.
    let mut ed = editor("a|");
    type_into(&mut ed, "x");
    exec(&mut ed, id);
    assert_eq!(exec(&mut ed, "undo"), "ax|");
}

#[test]
fn transpose_letters() {
    assert_eq!(run("ab|cd", LETTERS), "acb|d");
    assert_eq!(run("ab|", LETTERS), "ba|");
    assert_eq!(run("a|", LETTERS), "a|");
    assert_eq!(run("|ab", LETTERS), "|ab");
    assert_eq!(run("ab\n|cd", LETTERS), "abc\n|d");
    assert_eq!(run("a|bc|d", LETTERS), "ba|dc|");
    assert_eq!(run("a😀|b", LETTERS), "ab😀|");
    assert_eq!(run("«ab»c", LETTERS), "«ab|»c");
    // Pre-audit T8-11: steps are grapheme clusters.
    assert_eq!(run("e\u{301}x|", LETTERS), "xe\u{301}|");
    assert_eq!(run("ab\r\n|cd", LETTERS), "abc\r\n|d");
    // A line start steps back over the line break as one unit.
    assert_eq!(run("a\n|", LETTERS), "\na|");
    let mut ed = editor("ab|cd");
    exec(&mut ed, LETTERS);
    assert_eq!(exec(&mut ed, "undo"), "ab|cd");
}

#[test]
fn transpose_letters_drops_the_later_overlapping_cursor() {
    // `executeCommands` (pre-audit R1): both swaps cover `b`; the primary (the last range)
    // is selection 0 in VS Code's order, so the other cursor loses.
    assert_eq!(run("a|b|c", LETTERS), "acb|");
    // With the primary first in the text, the later cursor loses instead.
    assert_eq!(run("a‖b|c", LETTERS), "ba|c");
    // A selection without a command keeps its text, tracked through the edits.
    assert_eq!(run("a|b «cd|»", LETTERS), "ba| «cd|»");
}

#[test]
fn transpose_around_the_cursor() {
    assert_eq!(run("ab|cd", AROUND), "acb|d");
    assert_eq!(run("|ab", AROUND), "a|b");
    assert_eq!(run("ab|\ncd", AROUND), "a\nb|cd");
    assert_eq!(run("ab|\r\ncd", AROUND), "a\r\nb|cd");
    assert_eq!(run("ab|", AROUND), "ab|");
    // Pre-audit T8-13: on an empty line the range is just the line break.
    assert_eq!(run("a\n|\nb", AROUND), "a\n\n|b");
    // `max(1, column - 1)` never leaves the cursor's line.
    assert_eq!(run("a\r\n|\nb", AROUND), "a\r\n\n|b");
    assert_eq!(run("a\n|bc", AROUND), "a\nb|c");
    assert_eq!(run("«ab|»c", AROUND), "«ab|»c");
    // Graphemes stay whole (VS Code reverses UTF-16 code units).
    assert_eq!(run("😀|é", AROUND), "é😀|");
    // `executeCommands`: the swaps overlap and the cursor before the primary loses.
    assert_eq!(run("a|b|c", AROUND), "acb|");
    let mut ed = editor("ab|cd");
    exec(&mut ed, AROUND);
    assert_eq!(exec(&mut ed, "undo"), "ab|cd");
}
