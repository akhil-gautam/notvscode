//! Editor keys through the shell: the default keymap drives the focused editor, and the
//! palette keeps its own text keys.
use crate::support;

use gpui::TestAppContext;
use support::setup;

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
    assert!(!h.context_true(cx, "editorTextFocus"));
    cx.simulate_input(h.any, "zzz");
    // cmd+a is editor.action.selectAll, but the palette input has focus: it selects the query.
    cx.simulate_keystrokes(h.any, "cmd-a");
    cx.simulate_input(h.any, "q");
    let query = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().unwrap().picker.read(cx).query(cx)
        })
        .unwrap();
    assert_eq!(query, "q");
    assert_eq!(h.text(cx), "abc");
    cx.simulate_keystrokes(h.any, "escape");
    assert!(h.context_true(cx, "editorTextFocus"));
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

fn query(h: &support::Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().unwrap().picker.read(cx).query(cx)
        })
        .unwrap()
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|i| i.text())
}

#[gpui::test]
fn the_palette_input_copies_cuts_and_pastes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("p.txt", "abc");
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "hello");
    // The input holds the `>` prefix too.
    cx.simulate_keystrokes(h.any, "cmd-a cmd-c");
    assert_eq!(clipboard(cx).as_deref(), Some(">hello"));
    cx.simulate_keystrokes(h.any, "cmd-x");
    assert_eq!(query(&h, cx), "");
    cx.simulate_keystrokes(h.any, "cmd-v cmd-v");
    assert_eq!(query(&h, cx), ">hello>hello");
    assert_eq!(h.text(cx), "abc", "the editor is untouched");
}

#[gpui::test]
fn a_chord_of_editor_commands_waits_only_in_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    // Bind an editor chord without a `when` on a prefix no workbench chord uses (`cmd+k`
    // starts the editor group chords, which wait anywhere like VS Code).
    cx.update(|cx| {
        cx.global_mut::<nv_shell::KeymapGlobal>().keymap.load_layer(
            nv_keymap::Layer::User,
            r#"[{ "key": "ctrl+alt+k ctrl+alt+c", "command": "editor.action.commentLine" }]"#,
            &|_| true,
        )
    });
    let path = h.file("p.rs", "abc");
    h.open(cx, &path);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "hi");
    // Like a completed editor chord, the prefix is not claimed outside the editor: cmd+c
    // after it copies the palette's query instead of being swallowed as the second key.
    cx.simulate_keystrokes(h.any, "cmd-a ctrl-alt-k");
    let pending = cx.update(|cx| cx.global::<nv_shell::KeymapGlobal>().pending.len());
    assert_eq!(pending, 0);
    cx.simulate_keystrokes(h.any, "cmd-c");
    assert_eq!(clipboard(cx).as_deref(), Some(">hi"));
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_keystrokes(h.any, "ctrl-alt-k ctrl-alt-c");
    assert_eq!(h.text(cx), "// abc", "in the editor the chord runs");
}

#[gpui::test]
fn keys_go_to_the_ime_while_composing(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let h = setup(cx);
    let path = h.file("p.txt", "ab");
    h.open(cx, &path);
    h.window
        .update(cx, |wb, window, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.replace_and_mark_text_in_range(None, "k", None, window, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(h.text(cx), "kab");
    // backspace is deleteLeft, but the composition owns the key.
    cx.simulate_keystrokes(h.any, "backspace");
    assert_eq!(h.text(cx), "kab");
    let marked = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).marked_range()
        })
        .unwrap();
    assert_eq!(marked, Some(0..1));
}

#[gpui::test]
fn an_unbound_printable_key_is_typed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("p.txt", "");
    h.open(cx, &path);
    // Keystrokes with no binding reach the editor's input handler as their text.
    cx.simulate_keystrokes(h.any, "shift-q é");
    assert_eq!(h.text(cx), "Qé");
}
