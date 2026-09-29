use nv_editor::{
    ClipboardPayload,
    testing::{editor, marked},
};

#[test]
fn copy_with_empty_selections_copies_whole_lines() {
    let ed = editor("a|b\ncd|\ne");
    let p = ed.copy();
    assert!(p.whole_line);
    assert_eq!(p.text, "ab\ncd\n");
    assert_eq!(p.segments, vec!["ab\n", "cd\n"]);
}

#[test]
fn copy_joins_selections_with_the_line_ending() {
    let ed = editor("«a|»b\r\n«c|»d");
    let p = ed.copy();
    assert_eq!(p.text, "a\r\nc");
    assert_eq!(p.segments, vec!["a", "c"]);
    assert!(!p.whole_line);
}

#[test]
fn whole_line_paste_inserts_above_the_cursor_line() {
    let mut src = editor("x|y\nz");
    let p = src.cut().unwrap();
    assert_eq!(marked(&src), "z|");
    let mut ed = editor("a\nb|c");
    ed.paste(&p).unwrap();
    assert_eq!(marked(&ed), "a\nxy\nb|c");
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
        whole_line: false,
    };
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<ClipboardPayload>(&json).unwrap(), p);
}
