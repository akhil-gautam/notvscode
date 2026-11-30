//! Task 18: multi-cursor extras and the selection anchor (`P7A2-T18`).
//! Includes pre-audit overrides T18-06 (reversed/multi-line Bottom/Top) and T18-07 (`Assoc::After`).
use nv_editor::EditorOptions;
use nv_editor::testing::{
    editor as make, editor_with as make_with, exec, marked as render, type_into,
};
use nv_text::{SelRange, Selections};

#[test]
fn add_selection_to_previous_find_match() {
    let mut ed = make("foo foo fo|o");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "foo foo «foo|»");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "foo «foo|» «foo|»");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "«foo|» «foo|» «foo|»");
    // Fourth wraps and finds an already-selected match -> unchanged.
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "«foo|» «foo|» «foo|»");

    // Whole word and case when starting from empty cursor.
    let mut ed = make("foo Foo foobar fo|o");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "«foo|» Foo foobar «foo|»");

    // From a user selection (case-insensitive substring).
    let mut ed = make("Foo foobar «foo|»");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "Foo «foo|»bar «foo|»");

    // Typing afterwards edits every selection.
    let mut ed = make("foo foo fo|o");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    exec(&mut ed, "editor.action.addSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "foo «foo|» «foo|»");
    type_into(&mut ed, "x");
    assert_eq!(render(&ed), "foo x| x|");
}

#[test]
fn move_selection_to_next_and_previous_find_match() {
    let mut ed = make("fo|o foo foo");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "«foo|» foo foo");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "foo «foo|» foo");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "foo foo «foo|»");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "«foo|» foo foo");

    // With two selections: the added one moves, primary stays.
    let mut ed = make("fo|o foo foo");
    exec(&mut ed, "editor.action.addSelectionToNextFindMatch");
    exec(&mut ed, "editor.action.addSelectionToNextFindMatch");
    assert_eq!(render(&ed), "«foo‖» «foo|» foo");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "«foo‖» foo «foo|»");

    // Previous match wraps.
    let mut ed = make("foo «foo|» foo");
    exec(&mut ed, "editor.action.moveSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "«foo|» foo foo");
    exec(&mut ed, "editor.action.moveSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "foo foo «foo|»");

    // Lone occurrence stays selected.
    let mut ed = make("fo|o bar");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "«foo|» bar");
    exec(&mut ed, "editor.action.moveSelectionToNextFindMatch");
    assert_eq!(render(&ed), "«foo|» bar");
    exec(&mut ed, "editor.action.moveSelectionToPreviousFindMatch");
    assert_eq!(render(&ed), "«foo|» bar");
}

#[test]
fn add_cursors_to_line_ends() {
    let mut ed = make("«ab\ncd\nef|»gh");
    exec(&mut ed, "editor.action.insertCursorAtEndOfEachLineSelected");
    assert_eq!(render(&ed), "ab‖\ncd|\nef|gh");

    // Selection ending at column 1 adds no end cursor.
    let mut ed = make("«ab\ncd\n|»ef");
    exec(&mut ed, "editor.action.insertCursorAtEndOfEachLineSelected");
    assert_eq!(render(&ed), "ab‖\ncd|\nef");

    // Empty selection changes nothing.
    let mut ed = make("a|b");
    exec(&mut ed, "editor.action.insertCursorAtEndOfEachLineSelected");
    assert_eq!(render(&ed), "a|b");

    // Two selections, primary last: primary's cursors come first so primary is end of line 2 (first of primary's).
    let mut ed = make("«a\nb|» «c\nd|»");
    // Ensure second selection is primary.
    assert_eq!(ed.selections().primary_index(), 1);
    exec(&mut ed, "editor.action.insertCursorAtEndOfEachLineSelected");
    assert_eq!(render(&ed), "a|\nb| c‖\nd|");
}

#[test]
fn add_cursors_to_bottom_and_top() {
    let mut ed = make("ab|c\nabcd\nxy\nabc");
    exec(&mut ed, "editor.action.addCursorsToBottom");
    assert_eq!(render(&ed), "ab‖c\nab|cd\nxy|\nab|c");

    // With a selection: same columns on every line, clamped.
    let mut ed = make("a«b|»c\nabcd\nx");
    exec(&mut ed, "editor.action.addCursorsToBottom");
    assert_eq!(render(&ed), "a«b‖»c\na«b|»cd\nx|");

    // Top: from start line up to line 1.
    let mut ed = make("abc\nabcd\nab|c");
    exec(&mut ed, "editor.action.addCursorsToTop");
    assert_eq!(render(&ed), "ab|c\nab|cd\nab|c");
    assert_eq!(ed.selections().primary_index(), 2);

    // Only the primary is used.
    let mut ed = make("a|b\nc‖d\nef");
    exec(&mut ed, "editor.action.addCursorsToBottom");
    assert_eq!(render(&ed), "ab\nc‖d\ne|f");

    // T18-06: reversed single-line primary loses its direction (becomes start->end on each line).
    let mut ed = make("a«|bc»d\nabcd");
    exec(&mut ed, "editor.action.addCursorsToBottom");
    assert_eq!(render(&ed), "a«bc‖»d\na«bc|»d");

    // T18-06: multi-line primary whose end column is left of its start column gives reversed
    // one-line selections (`Ci(line, startCol, line, endCol)`).
    let mut ed = make("|abcd\nxyzw\n1234");
    // Select from (row 0, col 3) to (row 1, col 1): start_col = 3, end_col = 1.
    ed.set_selections(Selections::single(SelRange::new(3, 6)));
    exec(&mut ed, "editor.action.addCursorsToBottom");
    let ranges = ed.selections().ranges();
    assert_eq!(ranges.len(), 3);
    // Each row has anchor at col 3, head at col 1 (reversed).
    assert_eq!(ranges[0], SelRange::new(3, 1));
    assert_eq!(ranges[1], SelRange::new(5 + 3, 5 + 1));
    assert_eq!(ranges[2], SelRange::new(10 + 3, 10 + 1));
}

#[test]
fn add_cursors_to_bottom_respects_the_limit() {
    let text = (0..20_000).map(|_| "x").collect::<Vec<_>>().join("\n");
    let marked_text = format!("|{text}");
    let mut ed = make(&marked_text);
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    exec(&mut ed, "editor.action.addCursorsToBottom");
    assert_eq!(ed.selections().len(), 10_000);
    assert_eq!(ed.selections().primary_index(), 0);
    assert_eq!(ed.selections().ranges().last().unwrap().head, 9_999 * 2);

    // Custom limit of 3.
    let opts = EditorOptions {
        multi_cursor_limit: 3,
        ..Default::default()
    };
    let mut ed3 = make_with(&marked_text, None, opts);
    ed3.set_selections(Selections::single(SelRange::cursor(0)));
    exec(&mut ed3, "editor.action.addCursorsToBottom");
    assert_eq!(ed3.selections().len(), 3);

    // Top from last row keeps rows 19_999 down to 10_000, primary on row 19_999.
    let mut ed_top = make(&marked_text);
    let last_offset = ed_top.rope().len_bytes();
    ed_top.set_selections(Selections::single(SelRange::cursor(last_offset)));
    exec(&mut ed_top, "editor.action.addCursorsToTop");
    assert_eq!(ed_top.selections().len(), 10_000);
    assert_eq!(ed_top.selections().primary().head, last_offset);
    assert_eq!(ed_top.selections().ranges()[0].head, 10_000 * 2 + 1);
}

#[test]
fn selection_anchor() {
    let mut ed = make("a|bc d");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    assert_eq!(ed.selection_anchor(), Some(1));
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "editor.action.goToSelectionAnchor");
    assert_eq!(render(&ed), "a|bc d");
    assert_eq!(ed.selection_anchor(), Some(1));

    // Select from anchor to cursor (forward) cancels anchor.
    let mut ed = make("a|bc d");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "editor.action.selectFromAnchorToCursor");
    assert_eq!(render(&ed), "a«bc|» d");
    assert_eq!(ed.selection_anchor(), None);

    // Cursor before anchor selects backward.
    let mut ed = make("ab|c d");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    exec(&mut ed, "cursorLeft");
    exec(&mut ed, "cursorLeft");
    exec(&mut ed, "editor.action.selectFromAnchorToCursor");
    assert_eq!(render(&ed), "«|ab»c d");
    assert_eq!(ed.selection_anchor(), None);

    // Cancel clears anchor and leaves selection; setting twice replaces; no-ops without anchor.
    let mut ed = make("a|bc d");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "cursorRight");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    assert_eq!(ed.selection_anchor(), Some(3));
    exec(&mut ed, "editor.action.cancelSelectionAnchor");
    assert_eq!(ed.selection_anchor(), None);
    assert_eq!(render(&ed), "abc| d");
    exec(&mut ed, "editor.action.goToSelectionAnchor");
    exec(&mut ed, "editor.action.selectFromAnchorToCursor");
    exec(&mut ed, "editor.action.cancelSelectionAnchor");
    assert_eq!(render(&ed), "abc| d");

    // T18-07: anchor follows edits with `Assoc::After` (NeverGrowsWhenTypingAtEdges on empty range).
    let mut ed = make("abc|");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    assert_eq!(ed.selection_anchor(), Some(3));
    type_into(&mut ed, "x");
    assert_eq!(ed.selection_anchor(), Some(4));
    exec(&mut ed, "editor.action.selectFromAnchorToCursor");
    assert_eq!(render(&ed), "abcx|");

    // Inserting `XX` at offset 0 moves anchor 3 to 5.
    let mut ed = make("abc|");
    exec(&mut ed, "editor.action.setSelectionAnchor");
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "XX");
    assert_eq!(ed.selection_anchor(), Some(5));

    // Deleting `1..4` collapses anchor 3 to 1.
    let mut ed = make("abcd|");
    ed.set_selections(Selections::single(SelRange::cursor(3)));
    exec(&mut ed, "editor.action.setSelectionAnchor");
    ed.set_selections(Selections::single(SelRange::new(1, 4)));
    exec(&mut ed, "deleteLeft");
    assert_eq!(ed.selection_anchor(), Some(1));

    // `selection_anchor_message()` (1-based line and UTF-16 column).
    let mut ed = make("ab\ncd|");
    assert_eq!(ed.selection_anchor_message(), None);
    exec(&mut ed, "editor.action.setSelectionAnchor");
    assert_eq!(
        ed.selection_anchor_message().as_deref(),
        Some("Anchor set at 2:3")
    );
    let mut ed_emoji = make("😀|");
    exec(&mut ed_emoji, "editor.action.setSelectionAnchor");
    assert_eq!(
        ed_emoji.selection_anchor_message().as_deref(),
        Some("Anchor set at 1:3")
    );
}
