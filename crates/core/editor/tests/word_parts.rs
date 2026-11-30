//! Word-part moves and deletes (VS Code 1.143.0 `ACe` WB 520672: `moveWordPartLeft`,
//! `moveWordPartRight`, `deleteWordPartLeft`, `deleteWordPartRight`; `_moveWordPartLeft` /
//! `_moveWordPartRight` WB 513256 / 514322).
use nv_editor::{
    testing::{editor, exec, run, type_into},
    word_parts::{part_left, part_right},
};

#[test]
fn part_left_and_part_right_stop_at_case_and_separator_boundaries() {
    assert_eq!(part_left("fooBarBaz", 9), 6);
    assert_eq!(part_left("fooBarBaz", 6), 3);
    assert_eq!(part_left("fooBarBaz", 3), 0);
    assert_eq!(part_left("foo_bar", 7), 4);
    assert_eq!(part_left("foo-bar", 7), 4);
    assert_eq!(part_left("a1B", 3), 2);
    assert_eq!(part_left("parseHTTPRequest", 16), 9);
    assert_eq!(part_left("parseHTTPRequest", 9), 5);
    assert_eq!(part_left("ab", 0), 0);
    assert_eq!(part_right("fooBarBaz", 0), 3);
    assert_eq!(part_right("fooBarBaz", 3), 6);
    assert_eq!(part_right("fooBarBaz", 6), 9);
    assert_eq!(part_right("foo_bar", 0), 3);
    assert_eq!(part_right("foo_bar", 3), 7);
    assert_eq!(part_right("XMLHttp", 0), 3);
    // Non-ASCII letters never form a boundary; the result is a byte offset on a char boundary.
    assert_eq!(part_left("héllo_wörld", 13), 7);
    let s = "é😀a_Bc";
    for (col, _) in s.char_indices().chain([(s.len(), ' ')]) {
        assert!(s.is_char_boundary(part_left(s, col)), "left {col}");
        assert!(s.is_char_boundary(part_right(s, col)), "right {col}");
    }
    // Columns past the line or inside a char clamp.
    assert_eq!(part_left("fooBar", 99), 3);
    assert_eq!(part_right("éB", 1), 3);
}

#[test]
fn word_part_moves_take_the_nearest_stop() {
    assert_eq!(run("fooBar|Baz", "cursorWordPartLeft"), "foo|BarBaz");
    assert_eq!(run("foo_bar|", "cursorWordPartLeft"), "foo_|bar");
    assert_eq!(run("foo bar|", "cursorWordPartLeft"), "foo |bar");
    assert_eq!(
        run("fooBar|Baz", "cursorWordPartLeftSelect"),
        "foo«|Bar»Baz"
    );
    assert_eq!(run("|fooBar", "cursorWordPartRight"), "foo|Bar");
    assert_eq!(run("|foo_bar", "cursorWordPartRight"), "foo|_bar");
    assert_eq!(run("foo|Bar", "cursorWordPartRightSelect"), "foo«Bar|»");
    assert_eq!(run("a\n|b", "cursorWordPartLeft"), "a|\nb");
    assert_eq!(run("ab|\nc", "cursorWordPartRight"), "ab\n|c");
    assert_eq!(run("éclairBolt|", "cursorWordPartLeft"), "éclair|Bolt");
    assert_eq!(run("|a", "cursorWordPartLeft"), "|a");
    assert_eq!(run("a|", "cursorWordPartRight"), "a|");
}

#[test]
fn word_part_left_also_stops_at_the_previous_word_end() {
    // Pre-audit T9-05: `moveWordLeft` type 2 (WordEnd) is a candidate.
    assert_eq!(run("foo |", "cursorWordPartLeft"), "foo| ");
    assert_eq!(run("foo   |bar", "cursorWordPartLeft"), "foo|   bar");
    // And `moveWordRight` types 0 and 2 on the right.
    assert_eq!(run("foo|   bar", "cursorWordPartRight"), "foo   |bar");
    assert_eq!(run("a|.bc", "cursorWordPartRight"), "a.|bc");
}

#[test]
fn the_start_left_aliases_move_like_the_word_part_moves() {
    // Pre-audit T9-02: `registerCommandAlias` for the two `…StartLeft…` ids.
    assert_eq!(run("fooBar|", "cursorWordPartStartLeft"), "foo|Bar");
    assert_eq!(run("fooBar|", "cursorWordPartStartLeftSelect"), "foo«|Bar»");
}

#[test]
fn word_part_deletes() {
    assert_eq!(run("fooBar|Baz", "deleteWordPartLeft"), "foo|Baz");
    assert_eq!(run("foo|BarBaz", "deleteWordPartRight"), "foo|Baz");
    assert_eq!(run("foo    |bar", "deleteWordPartLeft"), "foo|bar");
    assert_eq!(run("a\n|b", "deleteWordPartLeft"), "a|b");
    assert_eq!(run("a|\nb", "deleteWordPartRight"), "a|b");
    assert_eq!(run("fo«oB»ar", "deleteWordPartLeft"), "fo|ar");
    // Pre-audit T9-09: nothing to delete at the ends of the text.
    assert_eq!(run("|ab", "deleteWordPartLeft"), "|ab");
    assert_eq!(run("ab|", "deleteWordPartRight"), "ab|");
    // Pre-audit T9-06: `deleteWordLeft` type 2 deletes back to the previous word's end.
    assert_eq!(run("foo |", "deleteWordPartLeft"), "foo|");
    // Pre-audit T9-07: one whitespace char after the cursor is deleted alone.
    assert_eq!(run("foo| bar", "deleteWordPartRight"), "foo|bar");
    let mut ed = editor("fooBar|Baz");
    exec(&mut ed, "deleteWordPartLeft");
    assert_eq!(exec(&mut ed, "undo"), "fooBar|Baz");
}

#[test]
fn deleting_a_word_or_part_left_takes_an_auto_closed_pair() {
    // Pre-audit T9-08: `deleteWordLeft` starts with `isAutoClosingPairDelete`, and its range
    // ends furthest, so it wins in deleteWordPartLeft too.
    for id in ["deleteWordLeft", "deleteWordPartLeft"] {
        let mut ed = editor("a|");
        assert_eq!(type_into(&mut ed, "("), "a(|)");
        assert_eq!(exec(&mut ed, id), "a|", "{id}");
    }
    // A pair the user typed is not auto-closed.
    assert_eq!(run("a(|)", "deleteWordPartLeft"), "a|)");
}

#[test]
fn overlapping_word_part_deletes_drop_the_later_selection() {
    // `executeCommands` (pre-audit R1): the cursor's part delete reaches into the selection;
    // the primary is selection 0 in VS Code's order and the other one loses.
    assert_eq!(run("foo_«ba|»r|Baz", "deleteWordPartLeft"), "foo_|Baz");
    assert_eq!(run("foo_«ba‖»r|Baz", "deleteWordPartLeft"), "foo_|rBaz");
    // Touching deletes both apply.
    assert_eq!(run("fooBar|Baz|", "deleteWordPartLeft"), "foo|");
}

#[test]
fn the_word_candidates_follow_move_word_types_0_and_2() {
    use nv_editor::{DEFAULT_WORD_SEPARATORS as SEPS, word_parts::next_word_start, words};
    // `moveWordRight` type 0: the next word start after the cursor's word.
    assert_eq!(next_word_start("foo bar", 0, SEPS), 4);
    assert_eq!(next_word_start("foo bar", 3, SEPS), 4);
    assert_eq!(next_word_start("foo bar", 4, SEPS), 7);
    // `moveWordLeft` type 2: the previous word's end, skipping the word the cursor is in.
    assert_eq!(words::word_end_left("foo bar", 7, SEPS), 3);
    assert_eq!(words::word_end_left("foo bar", 5, SEPS), 3);
    assert_eq!(words::word_end_left("foo bar", 4, SEPS), 3);
    assert_eq!(words::word_end_left("foo bar", 3, SEPS), 0);
    assert_eq!(words::delete_word_end_left_target("foo  bar", 5, SEPS), 3);
}
