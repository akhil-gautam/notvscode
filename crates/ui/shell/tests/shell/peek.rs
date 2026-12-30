//! The peek widget (alt+F12, shift+F12) over the fake server.
use crate::support;

use gpui::TestAppContext;
use nv_lsp::lsp::{Position, Range};
use nv_shell::peek::{PeekRow, preview_text};
use support::Harness;
use support::fake::{marked, ready, server_log, setup, until};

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

fn is_open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.peek_widget().is_some())
        .unwrap()
}

/// The peek's meta title, rows, selected location and its preview's text with the cursor.
fn peek(h: &Harness, cx: &mut TestAppContext) -> (String, Vec<PeekRow>, Option<usize>, String) {
    h.window
        .update(cx, |wb, _, cx| {
            let w = wb.peek_widget().expect("the peek is open");
            let w = w.read(cx);
            let preview = nv_editor::testing::marked(w.preview().read(cx).editor());
            (w.meta(), w.rows(), w.selected(), preview)
        })
        .unwrap()
}

#[test]
fn a_row_previews_the_line_from_a_word_before_the_location() {
    let rope = nv_text::Rope::from_str("    let value = compute(other_value);  \n");
    let range = Range::new(Position::new(0, 24), Position::new(0, 35));
    // Eight chars back is inside `compute`, so the preview starts at its start.
    assert_eq!(
        preview_text(&rope, &range),
        ("compute(other_value);".to_string(), 8..19)
    );
    let start = Range::new(Position::new(0, 4), Position::new(0, 7));
    assert_eq!(
        preview_text(&rope, &start),
        ("let value = compute(other_value);".to_string(), 0..3)
    );
}

#[gpui::test]
fn peek_definition_shows_the_definition_in_the_preview_and_escape_closes(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn foo() {}\nfoo();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 13);
    keys(&h, cx, "alt-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let (meta, rows, selected, preview) = peek(&h, cx);
    assert_eq!(meta, "Definitions (1)");
    assert_eq!(rows, vec![PeekRow::Reference(0)]);
    assert_eq!(selected, Some(0));
    assert_eq!(preview, "fn |foo() {}\nfoo();\n");
    assert!(h.context_true(cx, "referenceSearchVisible"));
    assert!(h.bounds(cx, "peek-widget").is_some());
    assert!(h.bounds(cx, "peek-tree").is_some());
    // The editor's cursor stays where it was.
    assert_eq!(marked(&h, cx), "fn foo() {}\nf|oo();\n");
    keys(&h, cx, "escape");
    assert!(!is_open(&h, cx));
    assert!(h.bounds(cx, "peek-widget").is_none());
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the editor has the focus back"
    );
}

#[gpui::test]
fn go_to_references_peeks_and_the_list_navigates_and_opens(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn foo\nfoo\nx foo\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let (meta, rows, selected, preview) = peek(&h, cx);
    assert_eq!(meta, "References (3)");
    assert_eq!(rows.len(), 3, "one file: its locations alone");
    assert_eq!(selected, Some(1), "the nearest to the cursor");
    assert_eq!(preview, "fn foo\n|foo\nx foo\n");
    keys(&h, cx, "down");
    let (_, _, selected, preview) = peek(&h, cx);
    assert_eq!(selected, Some(2));
    assert_eq!(preview, "fn foo\nfoo\nx |foo\n");
    keys(&h, cx, "enter");
    assert!(!is_open(&h, cx));
    assert_eq!(marked(&h, cx), "fn foo\nfoo\nx |foo\n");
}

#[gpui::test]
fn locations_in_several_files_group_by_file_and_f4_walks_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let b = h.file("b.rs", "use foo\n");
    let a = h.file("a.rs", "fn foo\nfoo\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let (meta, rows, selected, _) = peek(&h, cx);
    assert_eq!(meta, "References (3)");
    assert_eq!(
        rows,
        vec![
            PeekRow::File(0),
            PeekRow::Reference(0),
            PeekRow::Reference(1),
            PeekRow::File(1),
            PeekRow::Reference(2),
        ]
    );
    assert_eq!(selected, Some(1));
    // A click on a file row folds it.
    h.assert_row_fills(cx, "peek-row-3", "peek-tree", 0.);
    h.click(cx, "peek-row-3");
    let (_, rows, _, _) = peek(&h, cx);
    assert_eq!(rows.len(), 4);
    // F4: the editor goes to the next location, in b.rs, and the peek follows.
    keys(&h, cx, "f4");
    until(cx, "b.rs with the peek", |cx| {
        marked(&h, cx) == "use |foo\n" && is_open(&h, cx)
    });
    let (_, _, selected, preview) = peek(&h, cx);
    assert_eq!(selected, Some(2));
    assert_eq!(preview, "use |foo\n");
    keys(&h, cx, "shift-f4");
    until(cx, "back in a.rs", |cx| {
        marked(&h, cx) == "fn foo\n|foo\n" && is_open(&h, cx)
    });
}

#[gpui::test]
fn f12_on_the_definition_itself_goes_to_its_references(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn foo\nfoo\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4);
    keys(&h, cx, "f12");
    // The only reference besides the declaration opens directly.
    until(cx, "the use", |cx| marked(&h, cx) == "fn foo\n|foo\n");
    assert!(!is_open(&h, cx));
}

#[gpui::test]
fn peek_definition_on_the_definition_runs_plain_go_to_references(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn foo\nfoo\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4);
    keys(&h, cx, "alt-f12");
    // The alternative is the registered Go to References, which does not peek.
    until(cx, "the use", |cx| marked(&h, cx) == "fn foo\n|foo\n");
    assert!(!is_open(&h, cx));
}

#[gpui::test]
fn the_peek_keys_apply_only_while_its_editor_is_the_active_one(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "fn foo\nfoo\nx foo\n");
    let b = h.file("b.rs", "other\n");
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let visible = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.context(cx).is_true("referenceSearchVisible")
            })
            .unwrap()
    };
    assert!(visible(cx));
    h.open(cx, &b);
    assert!(!visible(cx), "the peek belongs to a.rs");
    keys(&h, cx, "escape");
    assert!(is_open(&h, cx), "escape in b.rs leaves a.rs's peek alone");
    h.open(cx, &a);
    assert!(visible(cx));
}

/// F3-m3: the list's focus is read live, as the editors' is: focus moved into the list
/// (a mouse press) and the keys read before the frame that tells the peek.
#[gpui::test]
fn the_peek_list_counts_as_inside_before_the_next_frame(cx: &mut TestAppContext) {
    use gpui::Focusable;
    let h = setup(cx, &[]);
    let a = h.file("a.rs", "fn foo\nfoo\nx foo\n");
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    // The focus leaves the peek, and a frame says so.
    h.window
        .update(cx, |wb, window, cx| window.focus(&wb.focus_handle(cx), cx))
        .unwrap();
    let _ = h.bounds(cx, "peek-tree");
    assert!(
        !h.context_true(cx, "referenceSearchVisible"),
        "the focus is outside the peek"
    );
    let inside = h
        .window
        .update(cx, |wb, window, cx| {
            let list = wb.peek_widget().unwrap().read(cx).focus_handle(cx);
            window.focus(&list, cx);
            wb.context_in(window, cx).is_true("referenceSearchVisible")
        })
        .unwrap();
    assert!(inside, "the list has the focus now");
}

#[gpui::test]
fn the_wheel_over_the_peek_list_scrolls_the_list_not_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let body = "foo\n".repeat(80);
    let p = h.file("a.rs", &body);
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 1);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let host = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().scroll_row()
            })
            .unwrap()
    };
    let before = host(cx);
    let tree = h.bounds(cx, "peek-tree").expect("the list is drawn");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: tree.center(),
        delta: gpui::ScrollDelta::Lines(gpui::point(0., -3.)),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(host(cx), before, "the editor under the peek stays");
}

#[gpui::test]
fn the_preview_of_a_file_that_is_not_open_fills_in_when_it_is_read(cx: &mut TestAppContext) {
    let h = setup(cx, &["--scan-siblings"]);
    let a = h.file("a.rs", "fn foo\nfoo\n");
    h.file("b.rs", "use foo\n");
    let big = h.file("c.rs", "foo\n");
    std::fs::OpenOptions::new()
        .append(true)
        .open(&big)
        .unwrap()
        .set_len(nv_shell::peek::MAX_PREVIEW_BYTES + 1)
        .unwrap();
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let (meta, rows, selected, _) = peek(&h, cx);
    assert_eq!(meta, "References (4)");
    assert_eq!(rows.len(), 7, "three files and their locations");
    assert_eq!(selected, Some(1));
    // b.rs's location: its text comes from a background read.
    keys(&h, cx, "down");
    until(cx, "b.rs in the preview", |cx| {
        peek(&h, cx).3 == "use |foo\n"
    });
    // c.rs is over the size a preview reads: its location is listed with nothing to show.
    keys(&h, cx, "down");
    cx.run_until_parked();
    let (_, _, selected, preview) = peek(&h, cx);
    assert_eq!(selected, Some(3));
    assert!(!preview.contains("foo"), "no preview of a huge file");
    assert!(
        preview.contains(nv_shell::peek::TOO_LARGE),
        "it says why: {preview:?}"
    );
    // Its list row is empty too; it is not a slice of the message. The row is drawn: the
    // match highlight of a readable file's row has width, this one's has none.
    let row = h
        .window
        .update(cx, |wb, _, cx| {
            wb.peek_widget().unwrap().read(cx).row_preview(3)
        })
        .unwrap();
    assert_eq!(row.0, "", "no text for a file that was not read");
    let readable = h
        .bounds(cx, "peek-match-1")
        .expect("a readable row is drawn");
    assert!(readable.size.width > gpui::px(0.), "{readable:?}");
    let unread = h
        .bounds(cx, "peek-match-3")
        .expect("the unread row is drawn");
    assert_eq!(unread.size.width, gpui::px(0.), "nothing drawn: {unread:?}");
}

/// `alwaysConsumeMouseWheel`: a list that does not overflow still takes the wheel.
#[gpui::test]
fn the_wheel_over_a_short_peek_list_does_not_scroll_the_editor_either(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let body = format!("foo\nfoo\n{}", "x\n".repeat(100));
    let p = h.file("a.rs", &body);
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 1);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let host = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().scroll_row()
            })
            .unwrap()
    };
    let before = host(cx);
    let tree = h.bounds(cx, "peek-tree").expect("the list is drawn");
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::ScrollWheelEvent {
        position: tree.center(),
        delta: gpui::ScrollDelta::Lines(gpui::point(0., -3.)),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(host(cx), before, "the editor under the peek stays");
}

#[gpui::test]
fn a_peek_reads_only_so_much_in_all(cx: &mut TestAppContext) {
    let h = setup(cx, &["--scan-siblings"]);
    let a = h.file("a.rs", "fn foo\nfoo\n");
    // Each file is under the per-file cap; together they are over the peek's.
    let each = nv_shell::peek::MAX_PEEK_BYTES / 4 + 1024;
    for name in ["b.rs", "c.rs", "d.rs", "e.rs", "f.rs"] {
        let p = h.file(name, "foo\n");
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .set_len(each)
            .unwrap();
    }
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    let skipped = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.peek_widget().unwrap().read(cx).too_large_files()
            })
            .unwrap()
    };
    // Three fit (four would be over): the other two are left unread.
    until(cx, "the files to be read", |cx| skipped(cx) == 2);
    cx.run_until_parked();
    assert_eq!(skipped(cx), 2);
}

#[gpui::test]
fn a_file_arriving_late_does_not_reopen_a_group_the_user_closed(cx: &mut TestAppContext) {
    let h = setup(cx, &["--scan-siblings"]);
    let a = h.file("a.rs", "fn foo\nfoo\n");
    let b = h.file("b.rs", "use foo\n");
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    // Down to b.rs's location, then its file collapsed by the user.
    keys(&h, cx, "down");
    until(cx, "b.rs in the preview", |cx| {
        peek(&h, cx).3 == "use |foo\n"
    });
    let rows = |cx: &mut TestAppContext| peek(&h, cx).1;
    let open_rows = rows(cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.peek_widget()
                .unwrap()
                .update(cx, |w, cx| w.toggle_file(1, cx))
        })
        .unwrap();
    let closed_rows = rows(cx);
    assert_eq!(closed_rows.len(), open_rows.len() - 1);
    // The read of b.rs finishes now (again): the preview shows it, the list stays as it is.
    h.window
        .update(cx, |wb, _, cx| {
            wb.peek_widget().unwrap().update(cx, |w, cx| {
                w.set_source_text(&b, nv_text::Rope::from_str("use foo\n"), cx)
            })
        })
        .unwrap();
    assert_eq!(rows(cx), closed_rows);
}

#[gpui::test]
fn references_send_one_request_unless_there_are_exactly_two_locations(cx: &mut TestAppContext) {
    let requests = |cx: &mut TestAppContext, h: &Harness| {
        server_log(h, cx)
            .iter()
            .filter(|l| l.starts_with("request textDocument/references"))
            .cloned()
            .collect::<Vec<_>>()
    };
    // Three locations: the common case is one request.
    let h = setup(cx, &["--log-requests", "textDocument/references"]);
    let p = h.file("a.rs", "fn foo\nfoo\nfoo\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4);
    keys(&h, cx, "shift-f12");
    until(cx, "the references", |cx| is_open(&h, cx));
    until(cx, "the request in the log", |cx| {
        !requests(cx, &h).is_empty()
    });
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(
        requests(cx, &h),
        ["request textDocument/references {\"includeDeclaration\":true}"]
    );
}

#[gpui::test]
fn two_references_ask_again_without_the_declaration(cx: &mut TestAppContext) {
    let h = setup(cx, &["--log-requests", "textDocument/references"]);
    let p = h.file("a.rs", "fn foo\nfoo\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4);
    keys(&h, cx, "f12");
    until(cx, "the use", |cx| marked(&h, cx) == "fn foo\n|foo\n");
    until(cx, "both requests in the log", |cx| {
        server_log(&h, cx)
            .iter()
            .filter(|l| l.starts_with("request textDocument/references"))
            .count()
            == 2
    });
    let log = server_log(&h, cx);
    assert!(
        log.iter()
            .any(|l| l.ends_with("{\"includeDeclaration\":false}"))
    );
}

#[test]
fn a_preview_on_a_huge_line_takes_the_text_around_the_location() {
    // A 6 MB minified line: the row shows a few hundred characters of it.
    let line = "word ".repeat(1_200_000);
    let rope = nv_text::Rope::from_str(&line);
    let started = std::time::Instant::now();
    let mut longest = 0;
    for i in 0..200u32 {
        let col = 1000 + i * 25_000;
        let range = Range::new(Position::new(0, col), Position::new(0, col + 4));
        let (text, highlight) = preview_text(&rope, &range);
        longest = longest.max(text.len());
        assert!(highlight.end <= text.len());
        assert_eq!(&text[highlight], "word");
    }
    assert!(longest < 1500, "{longest}");
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
    // A match that is itself huge is cut too.
    let range = Range::new(Position::new(0, 0), Position::new(0, 4_000_000));
    let (text, highlight) = preview_text(&rope, &range);
    assert!(text.len() < 1500, "{}", text.len());
    assert_eq!(highlight.start, 0);
}

// ---- the peek's keys hold only inside its editor (VS Code binds `referenceSearchVisible` in
// the editor's scoped context) ----

fn notify_info(
    h: &Harness,
    cx: &mut TestAppContext,
    text: &str,
) -> nv_workspace::notifications::NotificationId {
    let spec = nv_workspace::notifications::NotificationSpec {
        severity: Some(nv_workspace::notifications::Severity::Info),
        message: text.to_string(),
        ..Default::default()
    };
    let id = h
        .window
        .update(cx, |wb, _, cx| wb.notify(spec, cx))
        .unwrap();
    cx.run_until_parked();
    id.expect("shown")
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn expanded(
    h: &Harness,
    cx: &mut TestAppContext,
    id: nv_workspace::notifications::NotificationId,
) -> bool {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications().get(id).unwrap().expanded()
        })
        .unwrap()
}

/// Opens the references peek on `foo` in a.rs, with the focus in its list.
fn open_references_peek(h: &Harness, cx: &mut TestAppContext) {
    let p = h.file("a.rs", "fn foo\nfoo\nx foo\n");
    h.open(cx, &p);
    ready(h, cx);
    cursor_at(h, cx, 8);
    keys(h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(h, cx));
    assert!(
        h.context_true(cx, "referenceSearchVisible"),
        "in the peek's list"
    );
}

#[gpui::test]
fn with_a_peek_open_enter_on_a_focused_toast_toggles_the_notification(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_references_peek(&h, cx);
    let before = marked(&h, cx);
    let id = notify_info(&h, cx, "one");
    run(&h, cx, "notifications.focusToasts");
    assert!(
        !h.context_true(cx, "referenceSearchVisible"),
        "not in a toast"
    );
    keys(&h, cx, "enter");
    assert!(expanded(&h, cx, id), "notification.toggle ran");
    assert!(is_open(&h, cx), "the peek stays open");
    assert_eq!(marked(&h, cx), before, "the editor did not move");
}

#[gpui::test]
fn with_a_peek_open_the_center_rows_keep_their_keys(cx: &mut TestAppContext) {
    // `list.select` (cmd+down) on the notifications list sets a selection the list drops at
    // once; `notification.toggle` (enter) expands the row.
    let h = setup(cx, &[]);
    open_references_peek(&h, cx);
    let before = marked(&h, cx);
    let id = notify_info(&h, cx, "one");
    run(&h, cx, "notifications.showList");
    assert!(
        !h.context_true(cx, "referenceSearchVisible"),
        "not in the center"
    );
    keys(&h, cx, "cmd-down");
    assert!(is_open(&h, cx), "cmd-down: the peek stays open");
    assert_eq!(marked(&h, cx), before, "cmd-down: the editor did not move");
    assert!(!expanded(&h, cx, id), "cmd-down: nothing to do on the row");
    keys(&h, cx, "enter");
    assert!(expanded(&h, cx, id), "enter: notification.toggle ran");
    assert!(is_open(&h, cx), "enter: the peek stays open");
    assert_eq!(marked(&h, cx), before, "enter: the editor did not move");
}

#[gpui::test]
fn escape_outside_the_peeks_editor_leaves_the_peek_open(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    open_references_peek(&h, cx);
    // The side bar's view has the focus (no folder: the explorer's welcome).
    keys(&h, cx, "shift-cmd-e");
    assert!(!h.context_true(cx, "referenceSearchVisible"));
    keys(&h, cx, "escape");
    assert!(
        is_open(&h, cx),
        "escape in the side bar leaves the peek alone"
    );
    // Back in the editor the peek's keys apply again; in its list, enter still reveals.
    let view = h
        .window
        .update(cx, |wb, _, _| wb.active_view().unwrap())
        .unwrap();
    h.window
        .update(cx, |_, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.context_true(cx, "referenceSearchVisible"),
        "in the editor"
    );
    let tree = h
        .window
        .update(cx, |wb, _, cx| {
            gpui::Focusable::focus_handle(wb.peek_widget().unwrap().read(cx), cx)
        })
        .unwrap();
    h.window
        .update(cx, |_, window, cx| window.focus(&tree, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.context_true(cx, "referenceSearchVisible"),
        "in the peek's list"
    );
    keys(&h, cx, "down enter");
    assert!(!is_open(&h, cx));
    assert_eq!(marked(&h, cx), "fn foo\nfoo\nx |foo\n");
}

fn zone_count(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .flat_map(|d| d.views().map(|(_, v)| v.clone()).collect::<Vec<_>>())
                // The code lens zones (the fake lenses every `fn`) are not the peek's.
                .map(|v| v.read(cx).editor().zones().len() - v.read(cx).lens_zone_count())
                .sum::<usize>()
        })
        .unwrap()
}

/// The peek is a zone of the editor that opened it: closing it after the focus went to
/// another split removes the zone there.
#[gpui::test]
fn closing_the_peek_removes_its_zone_from_the_split_it_is_in(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn foo() {}\nfoo();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 13);
    keys(&h, cx, "alt-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    assert_eq!(zone_count(&h, cx), 1);
    keys(&h, cx, "cmd-\\");
    h.window
        .update(cx, |wb, window, cx| wb.close_peek(false, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(zone_count(&h, cx), 0);
}

/// G1F1 M-1: a file that is not open is read in the background, and its row may be filled
/// while the app is busy (a nested AppKit loop): it fills a frame later instead of panicking.
#[gpui::test]
fn a_preview_read_that_finds_the_app_busy_fills_its_row_a_frame_later(cx: &mut TestAppContext) {
    let h = setup(cx, &["--scan-siblings"]);
    let b = h.file("b.rs", "use foo\n");
    let a = h.file("a.rs", "fn foo\nfoo\n");
    h.file("c.rs", "x foo\n");
    h.open(cx, &b);
    h.open(cx, &a);
    ready(&h, cx);
    cursor_at(&h, cx, 8);
    keys(&h, cx, "shift-f12");
    until(cx, "the peek", |cx| is_open(&h, cx));
    assert_eq!(peek(&h, cx).0, "References (4)");
    // F4 to b.rs, open in a tab: the peek opens there at once and reads c.rs again ...
    h.window
        .update(cx, |wb, window, cx| {
            wb.peek_next_reference(true, window, cx)
        })
        .unwrap();
    assert!(is_open(&h, cx));
    let row = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.peek_widget().unwrap().read(cx).row_preview(3).0
            })
            .unwrap()
    };
    assert_eq!(row(&h, cx), "", "c.rs is not read yet");
    // ... and the read comes back while the app is busy.
    h.any
        .update(cx, |_, _, cx| cx.background_executor().run_until_parked())
        .unwrap();
    crate::busy_app::next_frame(cx);
    assert_eq!(row(&h, cx), "x foo");
}
