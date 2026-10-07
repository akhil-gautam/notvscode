use nv_editor::testing::{editor, marked};

#[test]
fn prompts_follow_vs_code() {
    let ed = editor("|a\n\tbc\nd");
    let g = ed.parse_goto_line("");
    assert_eq!(g.target, None);
    assert_eq!(g.label, "Type a line number to go to (from 1 to 3).");
    let g = ed.parse_goto_line("2");
    assert_eq!(g.target, Some(2));
    assert_eq!(
        g.label,
        "Press 'Enter' to go to line 2 or enter colon : to add a column number."
    );
    // The column is visual (the tab is 4 wide): line 2 has columns 1–7.
    let g = ed.parse_goto_line("2:");
    assert_eq!(
        g.label,
        "Press 'Enter' to go to line 2 or enter a column number (from 1 to 7)."
    );
    let g = ed.parse_goto_line("2:6");
    assert_eq!(g.target, Some(4));
    assert_eq!(g.label, "Press 'Enter' to go to line 2 at column 6.");
}

#[test]
fn lines_and_columns_clamp_and_negative_counts_from_the_end() {
    let ed = editor("|a\nbb\nccc");
    assert_eq!(ed.parse_goto_line("99").target, Some(5));
    assert_eq!(ed.parse_goto_line("0").target, Some(0));
    assert_eq!(ed.parse_goto_line("-1").target, Some(5));
    // Negative columns count from one past the end, as in VS Code.
    assert_eq!(ed.parse_goto_line("3,-1").target, Some(7));
    assert_eq!(ed.parse_goto_line("3#99").target, Some(8));
    assert_eq!(ed.parse_goto_line(" 2x ").target, Some(2));
}

#[test]
fn double_colon_goes_to_a_character_offset() {
    let ed = editor("|ab\ncd");
    let g = ed.parse_goto_line(":");
    assert!(g.offset_mode);
    assert_eq!(g.label, "Type a character position to go to (from 1 to 5).");
    let g = ed.parse_goto_line(":5");
    assert_eq!(g.target, Some(4));
    assert_eq!(g.label, "Press 'Enter' to go to line 2 at column 2.");
    assert_eq!(ed.parse_goto_line(":-1").target, Some(5));
}

#[test]
fn going_to_a_line_moves_the_cursor_and_centres_it() {
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let mut ed = editor(&format!("|{text}"));
    ed.set_viewport_rows(21);
    let target = ed.parse_goto_line("100").target.unwrap();
    ed.go_to_offset(target);
    assert!(marked(&ed).contains("\n|line 99\n"));
    assert_eq!(ed.scroll_row(), 89.0);
}

mod with_folds {
    use nv_editor::Editor;
    use nv_editor::EditorOptions;
    use nv_editor::testing::editor_with;

    const TREE: &str = "a\n    b\n        c\n        d\n    e\n        f\n        g\nh\n    i\n        j\n        k";

    fn folded() -> Editor {
        let mut ed = editor_with(&format!("|{TREE}"), None, EditorOptions::default());
        ed.refresh_folding();
        ed.fold_set_collapsed(&[0], true);
        assert!(ed.display_row_count() < 11);
        ed
    }

    #[test]
    fn goto_line_and_column_counts_buffer_rows_with_folds_above_the_target() {
        let ed = folded();
        // Buffer line 10 is `        j`; the six rows hidden by the fold above must not count.
        let target = ed.parse_goto_line("10:5").target.unwrap();
        let line_start = ed.rope().line_to_byte(9);
        assert_eq!(target, line_start + 4);
        assert_eq!(ed.parse_goto_line("10").target, Some(line_start));
    }

    #[test]
    fn a_target_inside_a_fold_lands_on_the_header_end_when_applied() {
        let mut ed = folded();
        let inside = ed.parse_goto_line("3:2").target.unwrap();
        assert_eq!(ed.rope().byte_to_line(inside), 2);
        ed.go_to_offset(inside);
        // The fold hides it: the cursor sits on the header row.
        let row = ed.display_point(ed.selections().primary().head).row;
        assert_eq!(row, 0);
    }
}

/// Go to Line measures columns in cells (`visibleColumnFromColumn`): a fullwidth or astral
/// char is two, so the offer, the maximum and the target agree on a CJK line.
#[test]
fn columns_are_cells_on_a_cjk_line() {
    let ed = editor("|\u{65e5}\u{672c}\u{8a9e}\nx");
    // Three fullwidth chars are six cells: the columns run 1 to 7.
    let g = ed.parse_goto_line("1:");
    assert_eq!(
        g.label,
        "Press 'Enter' to go to line 1 or enter a column number (from 1 to 7)."
    );
    // Column 3 is the start of the second char, column 7 the line end, past it clamps.
    assert_eq!(ed.parse_goto_line("1:3").target, Some(3));
    assert_eq!(ed.parse_goto_line("1:7").target, Some(9));
    assert_eq!(ed.parse_goto_line("1:99").target, Some(9));
    // -1 is column 6, inside the third char (cells 5 and 6): the offset is its start.
    assert_eq!(ed.parse_goto_line("1,-1").target, Some(6));
    assert_eq!(
        ed.parse_goto_line("1:7").label,
        "Press 'Enter' to go to line 1 at column 7."
    );
    // An astral char is two cells as well.
    let ed = editor("|a\u{1f600}b");
    assert_eq!(
        ed.parse_goto_line("1:").label,
        "Press 'Enter' to go to line 1 or enter a column number (from 1 to 5)."
    );
    assert_eq!(ed.parse_goto_line("1:4").target, Some(5));
}

/// The `::` form reports its position in cells as well.
#[test]
fn an_offset_is_labelled_with_its_cell_column() {
    let ed = editor("|\u{65e5}\u{672c}");
    let g = ed.parse_goto_line(":3");
    assert_eq!(g.label, "Press 'Enter' to go to line 1 at column 5.");
}
