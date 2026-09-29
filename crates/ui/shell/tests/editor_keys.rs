//! Editor keys through the shell: the default keymap drives the focused editor, and the
//! palette keeps its own text keys.
mod support;

use gpui::TestAppContext;
use support::{context_true, setup};

#[gpui::test]
fn editor_keys_run_editor_commands(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("x.rs", "fn a() {\n    b();\n}\n");
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "down cmd-right enter");
    assert_eq!(h.text(cx), "fn a() {\n    b();\n    \n}\n");
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.simulate_keystrokes(h.any, "shift-alt-down");
    assert_eq!(h.text(cx), "fn a() {\n    b();\n    b();\n}\n");
    cx.simulate_keystrokes(h.any, "cmd-/");
    assert_eq!(h.text(cx), "fn a() {\n    b();\n    // b();\n}\n");
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    assert_eq!(h.text(cx), "");
}

#[gpui::test]
fn copy_and_paste_through_the_keymap(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("c.txt", "one\ntwo\n");
    h.open(cx, &path);
    // Empty selection: cmd+c copies the whole line, cmd+v pastes it above the cursor line.
    cx.simulate_keystrokes(h.any, "cmd-c down cmd-v");
    assert_eq!(h.text(cx), "one\none\ntwo\n");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("one\n")
    );
}

#[gpui::test]
fn palette_keeps_its_text_keys_and_returns_focus_to_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("p.txt", "abc");
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(!context_true(cx, "editorTextFocus"));
    cx.simulate_input(h.any, "zzz");
    // cmd+a is editor.action.selectAll, but the palette input has focus: it selects the query.
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "q");
    let query = h
        .window
        .update(cx, |wb, _, cx| {
            wb.palette.as_ref().unwrap().read(cx).query(cx)
        })
        .unwrap();
    assert_eq!(query, "q");
    assert_eq!(h.text(cx), "abc");
    cx.simulate_keystrokes(h.any, "escape");
    assert!(context_true(cx, "editorTextFocus"));
    cx.simulate_input(h.any, "x");
    assert_eq!(h.text(cx), "xabc");
}

#[gpui::test]
fn enter_in_a_crlf_file_inserts_crlf(cx: &mut TestAppContext) {
    let h = setup(cx);
    let crlf = h.file("w.py", "a\r\nb\r\n");
    h.open(cx, &crlf);
    cx.simulate_keystrokes(h.any, "cmd-right enter");
    assert_eq!(h.text(cx), "a\r\n\r\nb\r\n");
}
