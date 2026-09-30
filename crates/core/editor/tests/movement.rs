use nv_editor::testing::{editor, exec, run};

#[test]
fn horizontal_moves_collapse_selections_first() {
    assert_eq!(run("a«bc|»d", "cursorLeft"), "a|bcd");
    assert_eq!(run("a«bc|»d", "cursorRight"), "abc|d");
    assert_eq!(run("a«|bc»d", "cursorRight"), "abc|d");
}

#[test]
fn horizontal_moves_cross_lines_and_graphemes() {
    assert_eq!(run("ab\n|cd", "cursorLeft"), "ab|\ncd");
    assert_eq!(run("ab|\ncd", "cursorRight"), "ab\n|cd");
    assert_eq!(run("ab|\r\ncd", "cursorRight"), "ab\r\n|cd");
    assert_eq!(run("e\u{301}|x", "cursorLeft"), "|e\u{301}x");
    assert_eq!(run("|👍🏽x", "cursorRight"), "👍🏽|x");
    assert_eq!(run("|", "cursorLeft"), "|");
}

#[test]
fn select_twins_keep_the_anchor() {
    assert_eq!(run("a|bc", "cursorRightSelect"), "a«b|»c");
    assert_eq!(run("ab|c", "cursorLeftSelect"), "a«|b»c");
    assert_eq!(run("a«b|»c", "cursorLeftSelect"), "a|bc");
    assert_eq!(run("ab|\ncd", "cursorDownSelect"), "ab«\ncd|»");
}

#[test]
fn vertical_moves_keep_the_goal_column() {
    let mut ed = editor("abcdef|\nx\nabcdefgh");
    assert_eq!(exec(&mut ed, "cursorDown"), "abcdef\nx|\nabcdefgh");
    assert_eq!(exec(&mut ed, "cursorDown"), "abcdef\nx\nabcdef|gh");
    assert_eq!(exec(&mut ed, "cursorUp"), "abcdef\nx|\nabcdefgh");
    assert_eq!(exec(&mut ed, "cursorUp"), "abcdef|\nx\nabcdefgh");
}

#[test]
fn horizontal_move_resets_the_goal_column() {
    let mut ed = editor("abcdef|\nx\nabcdefgh");
    exec(&mut ed, "cursorDown");
    exec(&mut ed, "cursorLeft");
    assert_eq!(exec(&mut ed, "cursorDown"), "abcdef\nx\n|abcdefgh");
}

#[test]
fn vertical_goal_is_a_visual_column_across_tabs() {
    // "\tx|" is visual column 5 with tab size 4.
    assert_eq!(run("\tx|\nabcdefgh", "cursorDown"), "\tx\nabcde|fgh");
    // Column 2 lands inside the tab on the next row and snaps left.
    assert_eq!(run("ab|\n\tx", "cursorDown"), "ab\n|\tx");
}

#[test]
fn vertical_moves_past_the_edges_go_to_document_ends() {
    assert_eq!(run("ab|c", "cursorDown"), "abc|");
    assert_eq!(run("ab|c", "cursorUp"), "|abc");
    assert_eq!(run("x\nab|c", "cursorUpSelect"), "x«|\nab»c");
    assert_eq!(run("a|b", "cursorUpSelect"), "«|a»b");
}

#[test]
fn plain_vertical_move_starts_from_the_selection_edge() {
    assert_eq!(run("a«|bc»\nxyz\n", "cursorDown"), "abc\nxyz|\n");
    assert_eq!(run("x\na«bc|»", "cursorUp"), "x|\nabc");
}

#[test]
fn word_moves_follow_vs_code_word_rules() {
    let mut ed = editor("foo.bar baz|");
    assert_eq!(exec(&mut ed, "cursorWordLeft"), "foo.bar |baz");
    assert_eq!(exec(&mut ed, "cursorWordLeft"), "foo.|bar baz");
    assert_eq!(exec(&mut ed, "cursorWordLeft"), "|foo.bar baz");
    assert_eq!(exec(&mut ed, "cursorWordEndRight"), "foo|.bar baz");
    assert_eq!(exec(&mut ed, "cursorWordEndRight"), "foo.bar| baz");
    assert_eq!(exec(&mut ed, "cursorWordRight"), "foo.bar baz|");
    assert_eq!(run("a  ==  |b", "cursorWordLeft"), "a  |==  b");
}

#[test]
fn word_moves_cross_line_boundaries() {
    assert_eq!(run("ab\n|cd", "cursorWordLeft"), "|ab\ncd");
    assert_eq!(run("ab|\ncd", "cursorWordRight"), "ab\ncd|");
    assert_eq!(run("ab|\ncd", "cursorWordEndRightSelect"), "ab«\ncd|»");
}

#[test]
fn home_is_smart_and_end_goes_to_line_end() {
    let mut ed = editor("    let x|;");
    assert_eq!(exec(&mut ed, "cursorHome"), "    |let x;");
    assert_eq!(exec(&mut ed, "cursorHome"), "|    let x;");
    assert_eq!(exec(&mut ed, "cursorHome"), "    |let x;");
    assert_eq!(exec(&mut ed, "cursorEnd"), "    let x;|");
    assert_eq!(run("  a|b\r\nc", "cursorEndSelect"), "  a«b|»\r\nc");
    assert_eq!(run("   |", "cursorHome"), "|   ");
}

#[test]
fn top_and_bottom_cover_the_document() {
    assert_eq!(run("a\nb|\nc", "cursorTop"), "|a\nb\nc");
    assert_eq!(run("a\nb|\nc", "cursorBottom"), "a\nb\nc|");
    assert_eq!(run("a\nb|\nc", "cursorTopSelect"), "«|a\nb»\nc");
    assert_eq!(run("a\nb|\nc", "cursorBottomSelect"), "a\nb«\nc|»");
}

#[test]
fn page_moves_by_visible_rows_minus_two_with_a_minimal_reveal() {
    // VS Code: pageSize = max(1, floor(height / lineHeight) - 2); the cursor moves that many
    // rows and the viewport only scrolls enough to reveal it.
    let text: String = (0..100).map(|i| format!("{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_viewport_rows(10);
    ed.run("cursorPageDown", &nv_command::Args::none()).unwrap();
    assert_eq!(ed.cursor_position(), (9, 1));
    assert_eq!(ed.scroll_row(), 0.0);
    ed.run("cursorPageDown", &nv_command::Args::none()).unwrap();
    assert_eq!(ed.cursor_position(), (17, 1));
    assert_eq!(ed.scroll_row(), 7.0);
    ed.run("cursorPageUpSelect", &nv_command::Args::none())
        .unwrap();
    assert_eq!(ed.cursor_position(), (9, 1));
    assert_eq!(ed.scroll_row(), 7.0);
    ed.set_viewport_rows(2);
    ed.run("cursorPageUp", &nv_command::Args::none()).unwrap();
    assert_eq!(ed.cursor_position(), (8, 1), "a page is at least one row");
}

#[test]
fn multiple_cursors_move_together_and_merge() {
    assert_eq!(run("a|b|c", "cursorLeft"), "|a|bc");
    assert_eq!(run("|a|bc", "cursorLeft"), "|abc");
    assert_eq!(run("ab|\ncd|", "cursorHome"), "|ab\n|cd");
}

#[test]
fn movement_reveals_the_primary_cursor() {
    let text: String = (0..100).map(|i| format!("{i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_viewport_rows(10);
    ed.run("cursorBottom", &nv_command::Args::none()).unwrap();
    assert_eq!(ed.scroll_row(), 91.0);
}

#[test]
fn word_left_skips_a_one_char_separator_only_after_a_regular_char() {
    // VS Code WordStartFast: the separator is skipped when the char *before* it is regular.
    assert_eq!(run("foo(a, |b)", "cursorWordLeft"), "foo(|a, b)");
    assert_eq!(run("    .|map", "cursorWordLeft"), "    |.map");
    assert_eq!(run("x = -|1", "cursorWordLeft"), "x = |-1");
    assert_eq!(run("a.|b", "cursorWordLeft"), "|a.b");
}

#[test]
fn word_left_does_not_skip_separators_with_multiple_cursors() {
    assert_eq!(run("a.|b a.|b", "cursorWordLeft"), "a|.b a|.b");
}

#[test]
fn only_space_and_tab_are_word_whitespace() {
    // NBSP and U+3000 are regular chars for VS Code's WordCharacterClassifier.
    assert_eq!(run("a\u{a0}b|", "cursorWordLeft"), "|a\u{a0}b");
    assert_eq!(run("|a\u{3000}b", "cursorWordEndRight"), "a\u{3000}b|");
    assert_eq!(run("a\t|b", "cursorWordLeft"), "|a\tb");
}

#[test]
fn vertical_moves_keep_the_goal_column_at_the_document_edges() {
    let mut ed = editor("abc|\nxyz");
    assert_eq!(exec(&mut ed, "cursorUp"), "|abc\nxyz");
    assert_eq!(exec(&mut ed, "cursorDown"), "abc\nxyz|");
    let mut ed = editor("abc\nx|yz");
    assert_eq!(exec(&mut ed, "cursorDown"), "abc\nxyz|");
    assert_eq!(exec(&mut ed, "cursorUp"), "a|bc\nxyz");
    // Already at the edge: the goal column is dropped.
    let mut ed = editor("ab|c\nxyz");
    exec(&mut ed, "cursorUp");
    exec(&mut ed, "cursorUp");
    assert_eq!(exec(&mut ed, "cursorDown"), "abc\n|xyz");
}

#[test]
fn vertical_moves_land_on_the_nearest_boundary_ties_left() {
    // Goal column 3 inside a 4-wide tab: the boundary after the tab is nearer.
    assert_eq!(run("abc|\n\tx", "cursorDown"), "abc\n\t|x");
    assert_eq!(run("a|\n\tx", "cursorDown"), "a\n|\tx");
    assert_eq!(run("ab|\n\tx", "cursorDown"), "ab\n|\tx");
}
