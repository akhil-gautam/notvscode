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
