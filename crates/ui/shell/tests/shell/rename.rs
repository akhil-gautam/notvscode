//! Rename Symbol over the fake server: F2 opens the box on the word the server names, the
//! name selected; Enter renames every occurrence in one undo step; Escape cancels; the
//! server's refusals show at the cursor.
use crate::support;

use gpui::TestAppContext;
use support::Harness;
use support::fake::{marked, ready, server_log, server_runs, setup, until};

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn cursor_at(h: &Harness, cx: &mut TestAppContext, range: std::ops::Range<usize>) {
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.set_selections(nv_text::Selections::single(nv_text::SelRange::new(
                        range.start,
                        range.end,
                    )))
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
}

/// The box's text and selection, while it shows.
fn input(h: &Harness, cx: &mut TestAppContext) -> Option<(String, std::ops::Range<usize>)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.rename_widget().map(|w| {
                let i = w.read(cx).input().read(cx);
                (i.text().to_string(), i.selected_range())
            })
        })
        .unwrap()
}

fn message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .message()
                .map(str::to_string)
        })
        .unwrap()
}

fn open_box(h: &Harness, cx: &mut TestAppContext) {
    keys(h, cx, "f2");
    until(cx, "the rename box", |cx| input(h, cx).is_some());
}

#[gpui::test]
fn f2_then_enter_renames_every_occurrence_in_one_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 16..16);
    open_box(&h, cx);
    assert_eq!(input(&h, cx), Some(("apple".into(), 0..5)));
    cx.simulate_input(h.any, "pear");
    cx.run_until_parked();
    keys(&h, cx, "enter");
    assert_eq!(input(&h, cx), None);
    until(cx, "the rename", |cx| {
        h.text(cx) == "fn pear() {}\npear();\n"
    });
    // The editor has focus again, and the whole rename undoes at once.
    keys(&h, cx, "cmd-z");
    assert_eq!(h.text(cx), "fn apple() {}\napple();\n");
}

#[gpui::test]
fn a_selection_inside_the_word_stays_selected_and_escape_cancels(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4..7);
    open_box(&h, cx);
    assert_eq!(input(&h, cx), Some(("apple".into(), 1..4)));
    keys(&h, cx, "escape");
    assert_eq!(input(&h, cx), None);
    // Typing goes to the editor again.
    cx.simulate_input(h.any, "X");
    cx.run_until_parked();
    assert_eq!(marked(&h, cx), "fn aX|e() {}\n");
}

#[gpui::test]
fn an_unchanged_name_renames_nothing(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 4..4);
    open_box(&h, cx);
    keys(&h, cx, "enter");
    assert_eq!(input(&h, cx), None);
    assert_eq!(h.text(cx), "fn apple() {}\n");
    assert_eq!(message(&h, cx), None);
}

#[gpui::test]
fn the_servers_refusals_show_at_the_cursor(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\n");
    h.open(cx, &p);
    ready(&h, cx);
    // No word: prepareRename answers null.
    cursor_at(&h, cx, 11..11);
    keys(&h, cx, "f2");
    until(cx, "the message", |cx| message(&h, cx).is_some());
    assert_eq!(message(&h, cx).unwrap(), "The element can't be renamed.");
    assert_eq!(input(&h, cx), None);
    // A name the server rejects.
    cursor_at(&h, cx, 4..4);
    open_box(&h, cx);
    cx.simulate_input(h.any, "bad");
    cx.run_until_parked();
    keys(&h, cx, "enter");
    until(cx, "the message", |cx| {
        message(&h, cx).as_deref() == Some("The name 'bad' is not allowed.")
    });
    assert_eq!(h.text(cx), "fn apple() {}\n");
}

/// The box closes before the request goes out, so the user can keep typing or move while
/// it is answered; the reply is for the text and cursor it was asked about, so it is
/// dropped (rename.ts's `EditorStateCancellationTokenSource` for Value | Position).
fn rename_with_slow_server(
    cx: &mut TestAppContext,
    interfere: impl FnOnce(&Harness, &mut TestAppContext),
) -> String {
    rename_with_slow_server_and(cx, &[], interfere)
}

/// [`rename_with_slow_server`] with more server options.
fn rename_with_slow_server_and(
    cx: &mut TestAppContext,
    options: &[&str],
    interfere: impl FnOnce(&Harness, &mut TestAppContext),
) -> String {
    let h = slow_rename(cx, options, |_, _| {}, interfere);
    h.text(cx)
}

/// The slow rename of `apple` to `pear` in a.rs: `prepare` runs once a.rs is open and its
/// server ready, before the cursor is placed and the box opens; `interfere` while the server
/// holds the reply. Returns once the reply was handled.
fn slow_rename(
    cx: &mut TestAppContext,
    options: &[&str],
    prepare: impl FnOnce(&Harness, &mut TestAppContext),
    interfere: impl FnOnce(&Harness, &mut TestAppContext),
) -> Harness {
    // The server holds the reply for 1 s of real time: the test interferes as soon as the
    // server has the request, long before the reply, however loaded the machine is.
    let mut args = vec!["--delay", "textDocument/rename", "1000"];
    args.extend_from_slice(options);
    let h = setup(cx, &args);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    prepare(&h, cx);
    cursor_at(&h, cx, 16..16);
    open_box(&h, cx);
    cx.simulate_input(h.any, "pear");
    cx.run_until_parked();
    keys(&h, cx, "enter");
    until(cx, "the server has the rename request", |cx| {
        server_log(&h, cx)
            .iter()
            .any(|l| l.starts_with("delayed textDocument/rename"))
    });
    interfere(&h, cx);
    // The server answers its requests in order: when this one is answered, the rename's
    // reply was delivered before it (this blocks for the rest of the 1 s hold).
    server_runs(&h, cx, "fake.args", serde_json::json!([]));
    for _ in 0..5 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// a.rs's text, read from its document wherever it shows.
fn text_of_a(h: &Harness, cx: &mut TestAppContext) -> String {
    let a = h.dir.join("a.rs");
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb
                .documents
                .iter()
                .find(|d| d.path.as_deref() == Some(a.as_path()))
                .unwrap();
            doc.primary_view().read(cx).editor().text()
        })
        .unwrap()
}

/// Escape while the server works cancels the rename: `editor.cancelOperation` (Escape,
/// precondition `cancellableOperation`, 1.143.0 WB 2316041), which the flight's token sets in
/// its editor's context.
#[gpui::test]
fn escape_during_the_request_cancels_it(cx: &mut TestAppContext) {
    let h = slow_rename(
        cx,
        &[],
        |_, _| {},
        |h, cx| {
            assert!(h.context_true(cx, "cancellableOperation"), "while it waits");
            keys(h, cx, "escape");
            assert!(!h.context_true(cx, "cancellableOperation"), "cancelled");
        },
    );
    assert_eq!(h.text(cx), "fn apple() {}\napple();\n");
    assert!(!h.context_true(cx, "cancellableOperation"));
}

/// Another document shown in the group while the server works cancels the rename: the
/// token listens to `onDidChangeModel` (nR, WB 2317784), and coming back does not re-arm it.
#[gpui::test]
fn switching_the_groups_document_during_the_request_cancels_it(cx: &mut TestAppContext) {
    let h = slow_rename(
        cx,
        &[],
        |_, _| {},
        |h, cx| {
            let b = h.file("b.rs", "fn other() {}\n");
            h.open(cx, &b);
            h.open(cx, &h.dir.join("a.rs"));
        },
    );
    assert_eq!(text_of_a(&h, cx), "fn apple() {}\napple();\n");
}

/// The split the rename was asked in closes while the server works: its editor is gone, and
/// the rename with it (the controller's token is disposed with its editor).
#[gpui::test]
fn closing_the_split_during_the_request_cancels_it(cx: &mut TestAppContext) {
    let h = slow_rename(
        cx,
        &[],
        |h, cx| run(h, cx, "workbench.action.splitEditor"),
        |h, cx| run(h, cx, "workbench.action.closeActiveEditor"),
    );
    assert_eq!(text_of_a(&h, cx), "fn apple() {}\napple();\n");
}

#[gpui::test]
fn typing_during_the_request_drops_the_reply(cx: &mut TestAppContext) {
    let text = rename_with_slow_server(cx, |h, cx| cx.simulate_input(h.any, "X"));
    assert_eq!(text, "fn apple() {}\napXple();\n");
}

#[gpui::test]
fn moving_the_cursor_during_the_request_drops_the_reply(cx: &mut TestAppContext) {
    let text = rename_with_slow_server(cx, |h, cx| cursor_at(h, cx, 2..2));
    assert_eq!(text, "fn apple() {}\napple();\n");
}

#[gpui::test]
fn a_cursor_that_leaves_and_comes_back_still_drops_the_reply(cx: &mut TestAppContext) {
    // The token cancels the moment the cursor leaves the range; coming back does not
    // re-arm it.
    let text = rename_with_slow_server(cx, |h, cx| {
        cursor_at(h, cx, 2..2);
        cursor_at(h, cx, 16..16);
    });
    assert_eq!(text, "fn apple() {}\napple();\n");
}

#[gpui::test]
fn moving_the_cursor_inside_the_word_keeps_the_rename(cx: &mut TestAppContext) {
    // The token's position rule is "the cursor is still in the range the server prepared"
    // (here the word).
    let text = rename_with_slow_server(cx, |h, cx| cursor_at(h, cx, 18..18));
    assert_eq!(text, "fn pear() {}\npear();\n");
}

#[gpui::test]
fn an_undisturbed_slow_rename_still_applies(cx: &mut TestAppContext) {
    let text = rename_with_slow_server(cx, |_, _| {});
    assert_eq!(text, "fn pear() {}\npear();\n");
}

/// A document that closes while its rename box is open takes the box with it (no key can
/// close the document without first blurring the box, so the document is forgotten as an
/// explorer delete or a workspace edit forgets it).
#[gpui::test]
fn closing_the_document_ends_its_rename(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 16..16);
    open_box(&h, cx);
    h.window
        .update(cx, |wb, _, _| {
            let id = wb.active_document().unwrap().id;
            wb.forget_document(id);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.rename_widget().is_none())
            .unwrap()
    );
}

/// An edit while the box is open closes it: the name would be for text that moved (the
/// token's `onDidChangeModelContent`), so accepting afterwards asks the server nothing.
#[gpui::test]
fn an_edit_while_the_box_is_open_closes_it(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    cursor_at(&h, cx, 16..16);
    open_box(&h, cx);
    cx.simulate_input(h.any, "pear");
    cx.run_until_parked();
    // An edit the box did not make (a reload, a server's edit, another view).
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "// x\n".into(),
                    }])
                    .unwrap()
                })
            })
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(input(&h, cx), None, "the box closed");
    h.window
        .update(cx, |wb, window, cx| wb.rename_accept(window, cx))
        .unwrap();
    // Anything the server was asked has been answered once this round trip ends.
    server_runs(&h, cx, "fake.args", serde_json::json!([]));
    cx.run_until_parked();
    assert_eq!(h.text(cx), "// x\nfn apple() {}\napple();\n");
}

/// The same through the document's other view (a split): the other view's `Changed` reaches
/// the box after `catch_up_views` moved the box's view to the new text (the views share one
/// buffer, so the version the box was opened at is gone), and the box closes.
#[gpui::test]
fn an_edit_through_the_documents_other_view_closes_the_box(cx: &mut TestAppContext) {
    let h = setup(cx, &[]);
    let p = h.file("a.rs", "fn apple() {}\napple();\n");
    h.open(cx, &p);
    ready(&h, cx);
    run(&h, cx, "workbench.action.splitEditor");
    cursor_at(&h, cx, 16..16);
    open_box(&h, cx);
    cx.simulate_input(h.any, "pear");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            let shown = wb.active_view().unwrap().entity_id();
            let doc = wb.active_document().unwrap();
            let other = doc
                .views()
                .map(|(_, v)| v.clone())
                .find(|v| v.entity_id() != shown)
                .expect("the split's other view");
            other.update(cx, |v, cx| {
                v.update_editor(cx, |e| {
                    e.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "// x\n".into(),
                    }])
                    .unwrap()
                })
            })
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(input(&h, cx), None, "the box closed");
    h.window
        .update(cx, |wb, window, cx| wb.rename_accept(window, cx))
        .unwrap();
    server_runs(&h, cx, "fake.args", serde_json::json!([]));
    cx.run_until_parked();
    assert_eq!(h.text(cx), "// x\nfn apple() {}\napple();\n");
}

#[gpui::test]
fn moving_the_cursor_inside_the_prepared_range_keeps_the_rename(cx: &mut TestAppContext) {
    // `--wide-prepare`: the server's range is `apple();`, wider than the word. The token's
    // position rule is that range, not the word: the cursor on the `;` keeps the rename.
    let text =
        rename_with_slow_server_and(cx, &["--wide-prepare"], |h, cx| cursor_at(h, cx, 21..21));
    assert_eq!(text, "fn pear() {}\npear();\n");
}
