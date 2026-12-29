//! Format Document, Format Selection and format on save over the fake server (its
//! formatter trims trailing whitespace).
use crate::support;

use gpui::TestAppContext;
use support::Harness;
use support::fake::{marked, ready, server_log, set_text, setup, until};

fn cursor_at(h: &Harness, cx: &mut TestAppContext, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn logged(h: &Harness, cx: &mut TestAppContext, prefix: &str) -> Option<String> {
    server_log(h, cx)
        .into_iter()
        .find(|l| l.starts_with(prefix))
}

#[gpui::test]
fn format_document_applies_the_edits_as_one_undo_step_and_keeps_the_cursor(
    cx: &mut TestAppContext,
) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn a() {  \n    x;\t\n}\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 15);
    keys(&h, cx, "shift-alt-f");
    until(cx, "the formatting", |cx| {
        marked(&h, cx) == "fn a() {\n    |x;\n}\n"
    });
    let request = logged(&h, cx, "textDocument/formatting").unwrap();
    assert!(
        request.contains(r#""insertSpaces":true"#) && request.contains(r#""tabSize":4"#),
        "the editor's indentation: {request}"
    );
    keys(&h, cx, "cmd-z");
    assert_eq!(marked(&h, cx), "fn a() {  \n    |x;\t\n}\n");
}

#[gpui::test]
fn a_whole_document_replacement_is_applied_minimally(cx: &mut TestAppContext) {
    let h = setup(cx, &["--format-whole"]);
    let p = h.file("a.rs", "a  \nbb\ncc  \n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 5);
    keys(&h, cx, "shift-alt-f");
    until(cx, "the formatting", |cx| marked(&h, cx) == "a\nb|b\ncc\n");
}

#[gpui::test]
fn format_selection_formats_the_cursor_line(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "a  \nb  \nc  \n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4);
    keys(&h, cx, "cmd-k cmd-f");
    until(cx, "the formatting", |cx| {
        marked(&h, cx) == "a  \n|b\nc  \n"
    });
    let request = logged(&h, cx, "textDocument/rangeFormatting").unwrap();
    assert!(
        request.ends_with(r#"{"start":{"line":1,"character":0},"end":{"line":1,"character":3}}"#),
        "{request}"
    );
}

#[gpui::test]
fn a_range_formatter_alone_formats_the_document(cx: &mut TestAppContext) {
    let h = setup(cx, &["--no-document-formatting"]);
    let p = h.file("a.rs", "a  \nb  \n");
    h.open(cx, &p);
    ready(&h, cx);
    assert!(h.context_true(cx, "editorHasDocumentFormattingProvider"));
    keys(&h, cx, "shift-alt-f");
    until(cx, "the formatting", |cx| marked(&h, cx) == "|a\nb\n");
}

#[gpui::test]
fn format_on_save_formats_before_writing_when_enabled(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    set_text(&h, cx, "x  \n");
    keys(&h, cx, "cmd-s");
    until(cx, "the save", |cx| {
        server_log(&h, cx).iter().any(|l| l.starts_with("saved "))
    });
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "x  \n",
        "off by default"
    );
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "[rust]": { "editor.formatOnSave": true } }"#))
                .unwrap()
        })
        .unwrap();
    set_text(&h, cx, "y  \n");
    keys(&h, cx, "cmd-s");
    until(cx, "the formatted save", |_| {
        std::fs::read_to_string(&p).unwrap() == "y\n"
    });
    assert_eq!(marked(&h, cx), "y\n|");
    assert!(!h.edited(cx), "the formatted text is what was saved");
}

/// `files.participants.timeout` is 60 s in VS Code: a formatter that needs more than 5 s
/// still formats the save.
#[gpui::test]
fn a_formatter_slower_than_five_seconds_still_formats_the_save(cx: &mut TestAppContext) {
    let h = setup(cx, &["--format-delay", "1500"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(r#"{ "[rust]": { "editor.formatOnSave": true } }"#))
                .unwrap()
        })
        .unwrap();
    set_text(&h, cx, "y  \n");
    keys(&h, cx, "cmd-s");
    // Ten seconds of waiting pass at once, longer than the formatter's reply takes.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(10));
    until(cx, "the save", |_| {
        std::fs::read_to_string(&p).unwrap() != "x\n"
    });
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "y\n");
}

/// A formatter that is too slow does not hold the save: after the participants timeout the
/// text is written as it is.
#[gpui::test]
fn a_slow_formatter_times_out_and_the_save_writes_the_text_as_it_is(cx: &mut TestAppContext) {
    let h = setup(cx, &["--format-delay", "3000"]);
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    ready(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{ "[rust]": { "editor.formatOnSave": true }, "files.participants.timeout": 2000 }"#,
                ))
                .unwrap()
        })
        .unwrap();
    let limit = std::time::Duration::from_secs(2);
    set_text(&h, cx, "y  \n");
    keys(&h, cx, "cmd-s");
    // The formatter is working; the save waits.
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "x\n");
    cx.executor().advance_clock(limit);
    until(cx, "the unformatted save", |_| {
        std::fs::read_to_string(&p).unwrap() == "y  \n"
    });
    assert_eq!(marked(&h, cx), "y  \n|");
}

#[gpui::test]
fn without_a_formatter_format_document_says_so(cx: &mut TestAppContext) {
    let h = setup(cx, &["--bare"]);
    let p = h.file("a.rs", "x  \n");
    h.open(cx, &p);
    ready(&h, cx);
    keys(&h, cx, "shift-alt-f");
    let prompt = cx.pending_prompt().map(|p| p.0);
    assert_eq!(
        prompt.as_deref(),
        Some("There is no formatter for 'rust' files installed.")
    );
    cx.simulate_prompt_answer("OK");
    assert_eq!(marked(&h, cx), "|x  \n", "nothing changed");
}

/// VS Code waits for the provider; the "no formatter" message is for a language that has
/// none, not for one whose server is still starting.
#[gpui::test]
fn format_document_while_the_server_starts_waits_for_it(cx: &mut TestAppContext) {
    let h = setup(cx, &["--init-delay", "300"]);
    let p = h.file("a.rs", "x  \n");
    h.open(cx, &p);
    until(cx, "the text", |cx| h.text(cx) == "x  \n");
    keys(&h, cx, "shift-alt-f");
    assert_eq!(cx.pending_prompt(), None, "no message while it starts");
    until(cx, "the formatting", |cx| marked(&h, cx) == "|x\n");
    assert_eq!(cx.pending_prompt(), None);
}

#[gpui::test]
fn a_reply_for_text_typed_over_since_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx, &["--format-delay", "200"]);
    let p = h.file("a.rs", "a  \n");
    h.open(cx, &p);
    ready(&h, cx);
    keys(&h, cx, "shift-alt-f");
    until(cx, "the request", |cx| {
        logged(&h, cx, "textDocument/formatting").is_some()
    });
    cx.simulate_input(h.any, "z");
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(marked(&h, cx), "z|a  \n");
}

/// The fake formats a whole document with `\n` endings; a CRLF file keeps CRLF throughout,
/// whichever way the server describes its edits.
#[gpui::test]
fn formatting_a_crlf_file_keeps_crlf(cx: &mut TestAppContext) {
    for args in [
        &["--format-whole", "--lf-edits"][..],
        &["--format-whole"][..],
        &[][..],
    ] {
        let h = setup(cx, args);
        let p = h.file("a.rs", "a  \r\nbb\r\ncc  \r\n");
        h.open(cx, &p);
        ready(&h, cx);
        cursor_at(&h, cx, 1);
        keys(&h, cx, "shift-alt-f");
        until(cx, "the formatting", |cx| h.text(cx) == "a\r\nbb\r\ncc\r\n");
        assert!(!h.text(cx).replace("\r\n", "").contains('\n'));
    }
}

fn cursor_in_group(h: &Harness, cx: &mut TestAppContext, group: usize, offset: usize) {
    h.window
        .update(cx, |wb, _, cx| {
            let gid = wb.groups.groups()[group].id;
            let doc = wb.active_document().unwrap();
            let view = doc.view_in(gid).unwrap().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
                        offset,
                    )))
                })
            });
        })
        .unwrap();
}

fn selection_in_group(
    h: &Harness,
    cx: &mut TestAppContext,
    group: usize,
    anchor: usize,
    head: usize,
) {
    h.window
        .update(cx, |wb, _, cx| {
            let gid = wb.groups.groups()[group].id;
            let doc = wb.active_document().unwrap();
            let view = doc.view_in(gid).unwrap().clone();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::new(
                        anchor, head,
                    )))
                })
            });
        })
        .unwrap();
}

#[gpui::test]
fn format_split_document_from_second_group_uses_its_view(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "a  \nb  \nc  \n");
    h.open(cx, &p);
    ready(&h, cx);
    keys(&h, cx, "cmd-\\");
    cursor_in_group(&h, cx, 0, 8);
    cursor_in_group(&h, cx, 1, 1);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    keys(&h, cx, "shift-alt-f");
    until(cx, "the formatting from the second split", |cx| {
        h.text(cx) == "a\nb\nc\n"
    });
}

#[gpui::test]
fn format_split_selection_from_second_group_uses_its_view(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "a  \nb  \nc  \n");
    h.open(cx, &p);
    ready(&h, cx);
    keys(&h, cx, "cmd-\\");
    selection_in_group(&h, cx, 0, 0, 3);
    selection_in_group(&h, cx, 1, 4, 7);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    keys(&h, cx, "cmd-k cmd-f");
    until(cx, "the selection formatting from the second split", |cx| {
        h.text(cx) == "a  \nb\nc  \n"
    });
    let request = logged(&h, cx, "textDocument/rangeFormatting").unwrap();
    assert!(
        request.contains(r#""start":{"line":1,"character":0}"#),
        "the second split's selection is formatted: {request}"
    );
}

#[gpui::test]
fn format_split_reply_after_asking_view_closed_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx, &["--format-delay", "200"]);
    let p = h.file("a.rs", "a  \nb  \n");
    h.open(cx, &p);
    ready(&h, cx);
    keys(&h, cx, "cmd-\\");
    cursor_in_group(&h, cx, 0, 0);
    cursor_in_group(&h, cx, 1, 0);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    keys(&h, cx, "shift-alt-f");
    until(cx, "the formatting request", |cx| {
        logged(&h, cx, "textDocument/formatting").is_some()
    });
    h.window
        .update(cx, |wb, window, cx| wb.close_group(1, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, _| assert_eq!(wb.groups.len(), 1))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(h.text(cx), "a  \nb  \n", "the closed view gets no reply");
}
