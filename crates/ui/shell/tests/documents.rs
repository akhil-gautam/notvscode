//! The shell with real files: open (path and cmd+o), save, close with the dirty prompt, tabs
//! and the window title.
mod support;

use gpui::TestAppContext;
use support::setup;

#[gpui::test]
fn opening_a_file_shows_it_with_title_and_context(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &path);
    assert_eq!(h.text(cx), "fn main() {}\n");
    assert_eq!(h.title(cx), "main.rs — notvscode");
    assert!(h.context_true(cx, "editorTextFocus"));
    let lang = h.context(cx).get("editorLangId").cloned();
    assert_eq!(lang, Some(nv_keymap::Value::Str("rust".into())));
}

#[gpui::test]
fn typing_saving_and_the_dirty_marker(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "hello\n");
    h.open(cx, &path);
    cx.simulate_input(h.any, "well ");
    assert_eq!(h.text(cx), "well hello\n");
    assert_eq!(h.title(cx), "● a.txt — notvscode");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "well hello\n");
    assert_eq!(h.title(cx), "a.txt — notvscode");
}

#[gpui::test]
fn cmd_o_opens_the_file_panel(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.md", "# A\n");
    let b = h.file("b.json", "{}\n");
    cx.simulate_keystrokes(h.any, "cmd-o");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|opts| {
        assert!(opts.files && !opts.directories && opts.multiple);
        Some(vec![a.clone(), b.clone()])
    });
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 2);
    assert_eq!(h.title(cx), "b.json — notvscode");
    // Opening an open file switches to its tab.
    h.open(cx, &a);
    assert_eq!(h.tabs(cx), 2);
    assert_eq!(h.title(cx), "a.md — notvscode");
}

#[gpui::test]
fn cancelled_open_panel_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-o");
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(h.title(cx), "notvscode");
}

#[gpui::test]
fn closing_clean_and_dirty_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    h.open(cx, &b);
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "a.txt — notvscode");

    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1, "cancel keeps the editor");

    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xa");
    assert_eq!(h.title(cx), "notvscode");
    assert!(!h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn dont_save_discards(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
}

#[gpui::test]
fn open_errors_show_in_the_status_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("nope.rs");
    h.open(cx, &missing);
    assert_eq!(h.tabs(cx), 0);
    let message = h.window.update(cx, |wb, _, _| wb.message.clone()).unwrap();
    assert!(message.unwrap().contains("nope.rs"));
}

#[gpui::test]
fn non_utf8_files_open_read_only(cx: &mut TestAppContext) {
    let h = setup(cx);
    let bin = h.dir.join("latin1.txt");
    std::fs::write(&bin, b"caf\xe9\n").unwrap();
    h.open(cx, &bin);
    cx.simulate_input(h.any, "x");
    assert_eq!(h.text(cx), "caf\u{fffd}\n", "typing is ignored");
    assert!(h.context_true(cx, "editorReadonly"));
    // Saving would write U+FFFD over the original byte: refused, with the reason shown.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read(&bin).unwrap(), b"caf\xe9\n");
    let message = h.window.update(cx, |wb, _, _| wb.message.clone()).unwrap();
    assert!(message.is_some());
}

#[gpui::test]
fn undo_back_to_the_saved_text_is_clean(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    assert_eq!(h.title(cx), "● a.txt — notvscode");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "a");
    assert_eq!(h.title(cx), "a.txt — notvscode", "undo to the opened text");
    cx.simulate_keystrokes(h.any, "cmd-shift-z");
    assert_eq!(h.title(cx), "● a.txt — notvscode");

    // Saved at "xa": typing more then undoing returns to the saved state, clean again;
    // undoing past it is dirty.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(h.title(cx), "a.txt — notvscode");
    cx.simulate_input(h.any, "y");
    assert_eq!(h.title(cx), "● a.txt — notvscode");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "xa");
    assert_eq!(h.title(cx), "a.txt — notvscode", "undo to the saved text");
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), "a");
    assert_eq!(h.title(cx), "● a.txt — notvscode", "undo past the save");
    cx.simulate_keystrokes(h.any, "cmd-shift-z");
    assert_eq!(h.title(cx), "a.txt — notvscode", "redo to the saved text");

    // The close prompt follows: clean after undo closes without asking.
    cx.simulate_input(h.any, "z");
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.simulate_keystrokes(h.any, "cmd-w");
    assert!(!cx.has_pending_prompt());
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 0);
}
