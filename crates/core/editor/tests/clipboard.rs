use nv_editor::{
    ClipboardPayload,
    testing::{editor, marked},
};

#[test]
fn copy_with_empty_selections_copies_whole_lines() {
    // VS Code `getPlainTextToCopy`: one entry per line, joined with the line ending;
    // `isFromEmptySelection` only for a single empty selection.
    let ed = editor("a|b\ncd|\ne");
    let p = ed.copy();
    assert!(!p.from_empty_selection);
    assert_eq!(p.text, "ab\n\ncd\n");
    assert_eq!(p.segments, vec!["ab\n", "cd\n"]);
    let p = editor("a|b\ncd").copy();
    assert!(p.from_empty_selection);
    assert_eq!(p.text, "ab\n");
    // Two cursors on one line copy it once.
    assert_eq!(editor("a|b|\nc").copy().segments, vec!["ab\n"]);
}

#[test]
fn copy_mixing_empty_and_non_empty_selections_copies_lines_and_text_in_order() {
    let p = editor("«a|»b\ncd|").copy();
    assert_eq!(p.segments, vec!["a", "cd\n"]);
    assert!(!p.from_empty_selection);
}

#[test]
fn copy_joins_selections_with_the_line_ending() {
    let ed = editor("«a|»b\r\n«c|»d");
    let p = ed.copy();
    assert_eq!(p.text, "a\r\nc");
    assert_eq!(p.segments, vec!["a", "c"]);
    assert!(!p.from_empty_selection);
}

#[test]
fn whole_line_paste_inserts_above_the_cursor_line() {
    let mut src = editor("x|y\nz");
    let p = src.cut().unwrap();
    // VS Code's cut deletes line 1 through line 2 column 1 and leaves the cursor there.
    assert_eq!(marked(&src), "|z");
    let mut ed = editor("a\nb|c");
    ed.paste(&p).unwrap();
    assert_eq!(marked(&ed), "a\nxy\nb|c");
    // A non-empty selection is replaced instead, and turns the line mode off for the
    // selections after it.
    let mut ed = editor("«a|»\nb|");
    ed.paste(&p).unwrap();
    assert_eq!(marked(&ed), "xy\n|\nbxy\n|");
}

#[test]
fn cut_of_empty_selections_deletes_their_lines() {
    let mut ed = editor("a\nb|\nc|");
    ed.cut().unwrap();
    assert_eq!(marked(&ed), "a\n|");
    let mut ed = editor("a|b|\nc");
    ed.cut().unwrap();
    assert_eq!(marked(&ed), "|c");
    let mut ed = editor("«a|»b\nc|\nd");
    ed.cut().unwrap();
    assert_eq!(marked(&ed), "|b\n|d");
}

#[test]
fn whole_line_copies_distribute_one_line_per_cursor() {
    // VS Code keeps each entry's line break: the "1ab / 2cd" of the brief is `1ab\n` etc.
    let p = editor("a|b\ncd|").copy();
    let mut ed = editor("1|\n2|");
    ed.paste(&p).unwrap();
    assert_eq!(marked(&ed), "1ab\n|\n2cd\n|");
}

#[test]
fn multi_cursor_copy_pastes_one_segment_per_cursor() {
    let p = editor("«a|» «b|»").copy();
    let mut ed = editor("1|\n2|");
    ed.paste(&p).unwrap();
    assert_eq!(marked(&ed), "1a|\n2b|");
    let mut one = editor("|");
    one.paste(&p).unwrap();
    assert_eq!(marked(&one), "a\nb|");
}

#[test]
fn foreign_text_spreads_across_cursors_when_line_counts_match() {
    let mut ed = editor("|\n|");
    ed.paste_text("x\ny").unwrap();
    assert_eq!(marked(&ed), "x|\ny|");
    let mut ed = editor("a\r\n|");
    ed.paste_text("1\n2").unwrap();
    assert_eq!(marked(&ed), "a\r\n1\r\n2|");
    // `multiCursorPaste: spread` drops one trailing line break before counting lines.
    let mut ed = editor("|\n|");
    ed.paste_text("x\ny\n").unwrap();
    assert_eq!(marked(&ed), "x|\ny|");
}

#[test]
fn paste_is_its_own_undo_step() {
    let mut ed = editor("|");
    ed.run("type", &nv_command::Args(serde_json::json!({"text": "a"})))
        .unwrap();
    ed.paste_text("b").unwrap();
    ed.run("undo", &nv_command::Args::none()).unwrap();
    assert_eq!(marked(&ed), "a|");
}

#[test]
fn payload_round_trips_through_json() {
    let p = ClipboardPayload {
        text: "a\nb".into(),
        segments: vec!["a".into(), "b".into()],
        from_empty_selection: false,
    };
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<ClipboardPayload>(&json).unwrap(), p);
}

#[test]
fn the_pasted_range_is_known_for_one_text_at_one_cursor() {
    let mut ed = editor("ab|cd");
    ed.paste_text("XYZ").unwrap();
    assert_eq!(ed.take_pasted(), Some(2..5));
    // Read once.
    assert_eq!(ed.take_pasted(), None);
    // It replaces the selection.
    let mut ed = editor("a«bc»d");
    ed.paste_text("12345").unwrap();
    assert_eq!(ed.take_pasted(), Some(1..6));
    // A whole line copied from an empty cursor goes in at the line's start.
    let mut ed = editor("a|b\ncd");
    let payload = ed.copy();
    ed.paste(&payload).unwrap();
    assert_eq!(ed.take_pasted(), Some(0..3));
    // Several cursors: nothing to format.
    let mut ed = editor("a|b\nc|d");
    ed.paste_text("Q").unwrap();
    assert_eq!(ed.take_pasted(), None);
}
