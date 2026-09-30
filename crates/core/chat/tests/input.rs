use nv_chat::input::{InputBuffer, Unwrapped};

fn buffer(text: &str) -> InputBuffer {
    let mut b = InputBuffer::new();
    b.set_text(text);
    b
}

#[test]
fn typing_and_deleting_by_grapheme_and_word() {
    let mut b = InputBuffer::new();
    b.insert("héllo wörld");
    assert_eq!(b.cursor(), "héllo wörld".len());
    b.backspace();
    assert_eq!(b.text(), "héllo wörl");
    b.delete_word_left();
    assert_eq!(b.text(), "héllo ");
    b.insert("👍🏽");
    b.backspace();
    assert_eq!(
        b.text(),
        "héllo ",
        "an emoji with a skin tone is one grapheme"
    );
    b.doc_start(false);
    b.delete();
    assert_eq!(b.text(), "éllo ");
    b.insert("line one\r\nline two");
    assert_eq!(b.text(), "line one\nline twoéllo ");
}

#[test]
fn words_lines_and_selection() {
    let mut b = buffer("fix the_bug now\nsecond line");
    b.doc_start(false);
    b.word_right(false);
    assert_eq!(b.cursor(), 3);
    b.word_right(true);
    assert_eq!(b.selection(), 3..11);
    b.word_left(false);
    assert_eq!(b.cursor(), 4);
    b.end(false);
    assert_eq!(b.cursor(), 15);
    b.right(false);
    b.end(true);
    assert_eq!(&b.text()[b.selection()], "second line");
    b.left(false);
    assert_eq!(b.cursor(), 16, "left collapses a selection to its start");
    b.select_all();
    b.insert("x");
    assert_eq!(b.text(), "x");
    b.set_text("abc def");
    b.delete_line_left();
    assert_eq!(b.text(), "");
}

#[test]
fn up_and_down_keep_the_column_and_stop_at_the_ends() {
    let text = "long first line\nab\nthird line is long";
    let mut b = buffer(text);
    b.set_selection(12..12);
    assert!(b.vertical(1, &Unwrapped(text), false));
    assert_eq!(b.cursor(), 18, "end of the short line");
    assert!(b.vertical(1, &Unwrapped(text), false));
    assert_eq!(
        b.cursor(),
        19 + 12,
        "the column comes back on the long line"
    );
    assert!(b.vertical(1, &Unwrapped(text), false), "to the end first");
    assert!(
        !b.vertical(1, &Unwrapped(text), false),
        "then there is nowhere to go"
    );
    b.doc_start(false);
    assert!(!b.vertical(-1, &Unwrapped(text), false));
}

#[test]
fn history_recalls_sent_requests_and_the_draft() {
    let mut b = InputBuffer::new();
    b.insert("first");
    assert_eq!(b.take(), "first");
    b.insert("second");
    b.take();
    b.insert("draft");
    assert!(b.history_previous());
    assert_eq!(b.text(), "second");
    assert!(b.history_previous());
    assert_eq!(b.text(), "first");
    assert!(!b.history_previous());
    assert!(b.history_next());
    assert!(b.history_next());
    assert_eq!(b.text(), "draft");
    assert!(!b.history_next());
}

#[test]
fn ranges_from_the_platform_are_clamped() {
    let mut b = buffer("é");
    b.replace(1..99, "x");
    assert_eq!(b.text(), "x");
    b.set_selection(0..50);
    assert_eq!(b.selection(), 0..1);
}

#[test]
fn undo_takes_back_runs_of_typing_and_deleting() {
    let mut b = InputBuffer::new();
    for c in ["h", "i", " ", "y", "o", "u"] {
        b.insert(c);
    }
    b.backspace();
    b.backspace();
    assert_eq!(b.text(), "hi y");
    assert!(b.undo());
    assert_eq!(b.text(), "hi you", "both backspaces are one step");
    assert!(b.undo());
    assert_eq!(b.text(), "", "the typing run is one step");
    assert!(!b.undo());
    assert!(b.redo() && b.redo());
    assert_eq!(b.text(), "hi y");
    assert_eq!(b.cursor(), 4);
    assert!(!b.redo());
}

#[test]
fn moving_or_pasting_starts_a_new_step_and_sending_forgets_them() {
    let mut b = InputBuffer::new();
    b.insert("a");
    b.insert("b");
    b.left(false);
    b.insert("c");
    b.insert("pasted");
    assert_eq!(b.text(), "acpastedb");
    assert!(b.undo());
    assert_eq!(b.text(), "acb");
    assert!(b.undo());
    assert_eq!(b.text(), "ab");
    b.insert("x");
    assert!(!b.redo(), "an edit drops the redo steps");
    b.take();
    assert!(!b.undo(), "a sent message is not undone");
}

#[test]
fn typing_over_select_all_undoes_to_the_text_it_replaced() {
    let mut b = InputBuffer::new();
    for c in ["a", "b", "c"] {
        b.insert(c);
    }
    b.select_all();
    b.insert("x");
    b.insert("y");
    assert_eq!(b.text(), "xy");
    assert!(b.undo());
    assert_eq!(b.text(), "abc", "the overwritten draft comes back");
    assert!(b.undo());
    assert_eq!(b.text(), "");
}

#[test]
fn a_recalled_request_and_a_typed_over_selection_are_steps_of_their_own() {
    let mut b = InputBuffer::new();
    b.insert("old");
    b.take();
    b.insert("a");
    b.insert("b");
    assert!(b.history_previous());
    b.insert("x");
    assert_eq!(b.text(), "oldx");
    assert!(b.undo());
    assert_eq!(
        b.text(),
        "old",
        "the recalled text, before what was typed on it"
    );
    assert!(b.undo());
    assert_eq!(b.text(), "ab", "recalling is a step too");

    let mut b = buffer("hello");
    b.set_selection(0..5);
    b.insert("j");
    b.insert("o");
    assert!(b.undo());
    assert_eq!(b.text(), "hello");
}

#[test]
fn a_new_chat_has_nothing_to_undo_and_undo_is_bounded() {
    let mut b = InputBuffer::new();
    b.insert("draft");
    b.clear();
    assert_eq!(b.text(), "");
    assert!(!b.undo(), "the last chat's draft does not come back");

    let mut b = InputBuffer::new();
    for i in 0..(nv_chat::input::UNDO_LIMIT + 50) {
        b.insert(&format!("{i} "));
    }
    let mut steps = 0;
    while b.undo() {
        steps += 1;
    }
    assert_eq!(steps, nv_chat::input::UNDO_LIMIT);
}
