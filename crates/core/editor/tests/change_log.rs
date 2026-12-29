use nv_editor::testing::{editor, exec, type_into};
use nv_text::Rope;

/// Apply the logged edits to `start` in order.
fn replay(start: &str, log: &[nv_text::ChangeSet]) -> String {
    let mut rope = Rope::from_str(start);
    for cs in log {
        cs.apply(&mut rope)
            .expect("each edit fits the text before it");
    }
    rope.to_string()
}

#[test]
fn no_log_until_tracking_starts() {
    let mut ed = editor("|abc");
    type_into(&mut ed, "x");
    assert!(ed.take_changes().is_empty());
}

#[test]
fn the_log_replays_typing_undo_and_redo_in_order() {
    let mut ed = editor("|abc");
    ed.track_changes();
    type_into(&mut ed, "xy");
    exec(&mut ed, "deleteLeft");
    exec(&mut ed, "undo");
    exec(&mut ed, "redo");
    exec(&mut ed, "cursorEnd");
    type_into(&mut ed, "\nz");
    let log = ed.take_changes();
    assert!(log.len() >= 4, "every edit is logged: {}", log.len());
    assert_eq!(replay("abc", &log), ed.text());
    assert!(ed.take_changes().is_empty(), "taking empties the log");
}

#[test]
fn a_later_batch_starts_where_the_last_one_ended() {
    let mut ed = editor("a|b");
    ed.track_changes();
    type_into(&mut ed, "1");
    let first = ed.take_changes();
    let middle = replay("ab", &first);
    exec(&mut ed, "deleteRight");
    let second = ed.take_changes();
    assert_eq!(replay(&middle, &second), ed.text());
    assert_eq!(ed.text(), "a1");
}

#[test]
fn outside_edits_are_one_undo_step_and_logged() {
    let mut ed = editor("ab|c def");
    ed.track_changes();
    ed.apply_edits(&[
        nv_text::TextEdit {
            range: 4..7,
            new_text: "XYZW".into(),
        },
        nv_text::TextEdit {
            range: 0..1,
            new_text: "".into(),
        },
    ])
    .unwrap();
    assert_eq!(nv_editor::testing::marked(&ed), "b|c XYZW");
    assert_eq!(replay("abc def", &ed.take_changes()), "bc XYZW");
    exec(&mut ed, "undo");
    assert_eq!(ed.text(), "abc def");
    let mut ro = editor("|abc");
    ro.options.read_only = true;
    ro.apply_edits(&[nv_text::TextEdit {
        range: 0..1,
        new_text: "z".into(),
    }])
    .unwrap();
    assert_eq!(ro.text(), "abc", "read-only editors ignore outside edits");
}

/// Edits from outside (a server's) take the document's line endings.
#[test]
fn outside_edits_take_the_documents_line_endings() {
    // A CRLF document: everything an edit adds is CRLF.
    let mut crlf = nv_editor::Editor::new(
        nv_text::Buffer::new("one\r\ntwo\r\n"),
        None,
        nv_editor::EditorOptions::default(),
    );
    crlf.apply_edits(&[nv_text::TextEdit {
        range: 5..5,
        new_text: "x\ny\n".into(),
    }])
    .unwrap();
    assert_eq!(crlf.rope().to_string(), "one\r\nx\r\ny\r\ntwo\r\n");
}

#[test]
fn untrack_changes_stops_the_log_until_tracking_starts_again() {
    let mut ed = editor("ab|cd");
    ed.track_changes();
    type_into(&mut ed, "1");
    assert!(!ed.take_changes().is_empty());
    ed.untrack_changes();
    assert!(ed.take_changes().is_empty());
    type_into(&mut ed, "xyz");
    assert!(ed.take_changes().is_empty(), "no log while untracked");
    ed.track_changes();
    assert!(ed.take_changes().is_empty(), "tracking restarts from now");
    type_into(&mut ed, "!");
    let log = ed.take_changes();
    assert!(!log.is_empty());
    assert_eq!(replay("ab1xyzcd", &log), ed.text());
}
