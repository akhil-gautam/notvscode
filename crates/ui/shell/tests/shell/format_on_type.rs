//! `editor.formatOnType` and `editor.formatOnPaste` over the fake server: a trigger character
//! asks for formatting at the cursor, one cursor and no selection only; the edits are one
//! undo step that leaves the cursor after what was typed; an edit at or above the cursor's
//! line cancels the reply, one below does not; a paste asks for its range.
use crate::support;

use gpui::TestAppContext;
use nv_text::{SelRange, Selections};
use std::time::Duration;
use support::Harness;
use support::fake::{ready, server_log, setup, until};

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn cursors(h: &Harness, cx: &mut TestAppContext, at: &[usize]) {
    let ranges: Vec<SelRange> = at.iter().map(|o| SelRange::cursor(*o)).collect();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| e.set_selections(Selections::from_ranges(ranges, 0)))
            });
        })
        .unwrap();
    cx.run_until_parked();
}

fn cursor(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .head
        })
        .unwrap()
}

fn typed(h: &Harness, cx: &mut TestAppContext, text: &str) {
    for c in text.chars() {
        cx.simulate_input(h.any, &c.to_string());
        cx.run_until_parked();
    }
}

fn log_with(h: &Harness, cx: &mut TestAppContext, prefix: &str) -> Vec<String> {
    server_log(h, cx)
        .into_iter()
        .filter(|l| l.starts_with(prefix))
        .collect()
}

fn append(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let text = text.to_string();
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    let len = ed.rope().len_bytes();
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: len..len,
                        new_text: text,
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

const ON: &str = r#"{"editor.formatOnType": true, "editor.formatOnPaste": true}"#;

fn open(cx: &mut TestAppContext, args: &[&str], text: &str, user: &str) -> Harness {
    let h = setup(cx, args);
    settings(&h, cx, user);
    let p = h.file("a.rs", text);
    h.open(cx, &p);
    ready(&h, cx);
    h
}

#[gpui::test]
fn typing_a_trigger_character_requests_on_type_formatting_only_when_enabled(
    cx: &mut TestAppContext,
) {
    // Off by default: nothing is asked and nothing changes.
    let h = open(cx, &[], "let a ", "{}");
    cursors(&h, cx, &[6]);
    typed(&h, cx, ";");
    assert!(log_with(&h, cx, "onTypeFormatting").is_empty());
    assert_eq!(h.text(cx), "let a ;");
}

#[gpui::test]
fn a_trigger_character_asks_once_at_the_cursor(cx: &mut TestAppContext) {
    let h2 = open(cx, &[], "let a ", ON);
    cursors(&h2, cx, &[6]);
    typed(&h2, cx, "b");
    assert!(log_with(&h2, cx, "onTypeFormatting").is_empty());
    typed(&h2, cx, " ;");
    until(cx, "the formatted text", |cx| h2.text(cx) == "let a b;");
    assert_eq!(
        log_with(&h2, cx, "onTypeFormatting"),
        vec!["onTypeFormatting ; 0:9"]
    );
}

#[gpui::test]
fn the_edits_apply_as_one_undo_step_and_keep_the_cursor(cx: &mut TestAppContext) {
    let h = open(cx, &[], "let a ", ON);
    cursors(&h, cx, &[6]);
    typed(&h, cx, ";");
    until(cx, "the formatted text", |cx| h.text(cx) == "let a;");
    // The cursor is still after the character typed.
    assert_eq!(cursor(&h, cx), 6);
    // One undo takes the formatting back and leaves the typed character.
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "let a ;");
}

#[gpui::test]
fn an_edit_at_or_above_the_cursor_line_drops_the_reply_and_one_below_does_not(
    cx: &mut TestAppContext,
) {
    let delay = ["--delay", "textDocument/onTypeFormatting", "400"];
    // More typing on the same line cancels the request.
    let h = open(cx, &delay, "let a ", ON);
    cursors(&h, cx, &[6]);
    typed(&h, cx, ";");
    until(cx, "the request", |cx| {
        !log_with(&h, cx, "delayed textDocument/onTypeFormatting").is_empty()
    });
    typed(&h, cx, "y");
    std::thread::sleep(Duration::from_millis(600));
    cx.run_until_parked();
    assert_eq!(h.text(cx), "let a ;y");
    // An edit on a later line does not.
    let h2 = open(cx, &delay, "let a \nz", ON);
    cursors(&h2, cx, &[6]);
    typed(&h2, cx, ";");
    until(cx, "the request", |cx| {
        !log_with(&h2, cx, "delayed textDocument/onTypeFormatting").is_empty()
    });
    append(&h2, cx, "!");
    until(cx, "the formatted text", |cx| h2.text(cx) == "let a;\nz!");
}

#[gpui::test]
fn no_request_with_multiple_cursors(cx: &mut TestAppContext) {
    let h = open(cx, &[], "let a \nlet b ", ON);
    cursors(&h, cx, &[6, 13]);
    typed(&h, cx, ";");
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(log_with(&h, cx, "onTypeFormatting").is_empty());
    assert_eq!(h.text(cx), "let a ;\nlet b ;");
}

fn paste(h: &Harness, cx: &mut TestAppContext, text: &str) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
    cx.simulate_keystrokes(h.any, "cmd-v");
    cx.run_until_parked();
}

#[gpui::test]
fn paste_asks_for_nothing_when_format_on_paste_is_off(cx: &mut TestAppContext) {
    let h = open(cx, &[], "keep  \n", "{}");
    cursors(&h, cx, &[7]);
    paste(&h, cx, "a  \nb  \n");
    assert_eq!(h.text(cx), "keep  \na  \nb  \n");
    assert!(log_with(&h, cx, "textDocument/rangeFormatting").is_empty());
}

#[gpui::test]
fn paste_requests_range_formatting_of_the_pasted_range_when_enabled(cx: &mut TestAppContext) {
    // The pasted lines are formatted, the others are left alone.
    let h = open(cx, &[], "keep  \n", ON);
    cursors(&h, cx, &[7]);
    paste(&h, cx, "a  \nb  \n");
    until(cx, "the formatted paste", |cx| {
        h.text(cx) == "keep  \na\nb\n"
    });
    let asked = log_with(&h, cx, "textDocument/rangeFormatting");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].ends_with(r#"{"start":{"line":1,"character":0},"end":{"line":3,"character":0}}"#),
        "{}",
        asked[0]
    );
}

#[gpui::test]
fn a_paste_at_several_cursors_formats_nothing(cx: &mut TestAppContext) {
    let h = open(cx, &[], "a  \nb  \n", ON);
    cursors(&h, cx, &[1, 5]);
    paste(&h, cx, "Q");
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(log_with(&h, cx, "textDocument/rangeFormatting").is_empty());
}
