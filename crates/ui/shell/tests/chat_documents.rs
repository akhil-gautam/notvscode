//! The agent's writes to documents that are open (X1-C1, X1-I1, X1-I4): they go through the
//! document's own save path, never write the user's unsaved typing, and keep the language
//! server in step.
mod support;

use gpui::TestAppContext;
use nv_agent_panel::AgentPanel;
use serde_json::json;
use std::{fs, path::PathBuf};
use support::fake::{ready, server_log, server_text, set_text, until};
use support::git::{commit_all, init_repo};

const BEFORE: &str = "one\ntwo\nthree\n";
const AFTER: &str = "ONE\ntwo\nthree\n";

fn pending(p: &AgentPanel) -> usize {
    p.session().map_or(0, |s| s.review().pending().count())
}

/// `ctrl+cmd+i`, then type `text` and press enter.
fn send(h: &support::Harness, cx: &mut TestAppContext, text: &str) {
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i");
    cx.simulate_input(h.any, text);
    cx.simulate_keystrokes(h.any, "enter");
}

fn wb_doc<R>(
    h: &support::Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&nv_shell::documents::Document, &gpui::App) -> R,
) -> R {
    h.window
        .update(cx, |wb, _, cx| f(wb.active_document().unwrap(), cx))
        .unwrap()
}

/// `a.rs` open with the fake server, then written by the agent's turn through
/// `fs/write_text_file` (`via_disk` false) or on disk by its own tools (`via_disk` true).
fn agent(cx: &mut TestAppContext, via_disk: bool) -> (support::Harness, PathBuf) {
    let h = support::fake::setup_chat(cx, |dir| {
        let step = if via_disk { "disk" } else { "write" };
        support::steps(json!([
            {"do": step, "path": dir.join("a.rs"), "content": AFTER},
            {"do": "text", "text": "edited"}
        ]))
    });
    init_repo(&h.dir);
    let file = h.file("a.rs", BEFORE);
    commit_all(&h.dir, "init");
    h.open(cx, &file);
    ready(&h, cx);
    (h, file)
}

fn focus_editor(h: &support::Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn finished(h: &support::Harness, cx: &mut TestAppContext) {
    h.until(cx, "the agent edits", |p, _| {
        !p.is_busy() && pending(p) == 1
    });
}

/// X1-C1 for the chat's reload: an agent's own tool rewrote the file, the clean editor takes
/// the text, and the server hears of it and of the edits after.
#[gpui::test]
fn a_file_the_agent_rewrote_on_disk_reaches_the_server(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, true);
    send(&h, cx, "go");
    finished(&h, cx);
    assert_eq!(h.text(cx), AFTER);
    until(cx, "the server to hear of the new text", |cx| {
        server_text(&h, cx, &file).as_deref() == Some(AFTER)
    });
    set_text(&h, cx, "typed\n");
    until(cx, "the edit", |cx| {
        server_text(&h, cx, &file).as_deref() == Some("typed\n")
    });
}

/// X1-I1 (A, B): the agent's write to a clean open document leaves the document at the
/// file's new stamp: the watcher reporting it does not reload (undo history stays) and the
/// user's next save raises no "newer content" conflict.
#[gpui::test]
fn an_agent_write_to_a_clean_document_is_a_save(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    send(&h, cx, "go");
    finished(&h, cx);
    assert_eq!(h.text(cx), AFTER);
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    assert!(!h.edited(cx));
    assert_eq!(
        wb_doc(&h, cx, |d, _| d.disk_stamp()),
        nv_fs::stamp(&file),
        "the document knows the file as the agent left it"
    );
    // The language server heard of the text and of the save.
    until(cx, "didSave", |cx| {
        server_log(&h, cx).iter().any(|l| l.starts_with("saved "))
    });
    assert_eq!(server_text(&h, cx, &file).as_deref(), Some(AFTER));
    // The watcher reports the agent's own write: no reload, so one undo step still undoes it.
    let paths = vec![file.clone()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    focus_editor(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(h.text(cx), BEFORE, "the agent's edit is one undo step");
    cx.simulate_keystrokes(h.any, "cmd-shift-z cmd-s");
    cx.run_until_parked();
    assert!(
        !cx.has_pending_prompt(),
        "no conflict for a change the user never made"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
}

/// X1-I1 (C): unsaved typing of the user's is never written to disk by the agent's write.
#[gpui::test]
fn an_agent_write_to_a_dirty_document_does_not_save_the_users_typing(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    cx.simulate_input(h.any, "typed ");
    assert!(h.edited(cx));
    send(&h, cx, "go");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        BEFORE,
        "the disk has neither the user's typing nor the agent's text"
    );
    assert_eq!(h.text(cx), AFTER, "the agent's text is in the editor");
    assert!(
        wb_doc(&h, cx, |d, cx| d.is_dirty(cx)),
        "left for the user to save"
    );
    assert!(
        !server_log(&h, cx).iter().any(|l| l.starts_with("saved ")),
        "nothing was saved"
    );
}

/// X1-I1 (4): a file that changed on disk behind a clean buffer is not overwritten by an agent
/// write computed from the old text.
#[gpui::test]
fn an_agent_write_to_a_document_stale_on_disk_is_refused(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    // A formatter in the terminal rewrote the file; the watcher has not run yet.
    fs::write(&file, "external change!\n").unwrap();
    send(&h, cx, "go");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    assert_eq!(fs::read_to_string(&file).unwrap(), "external change!\n");
    assert_eq!(h.text(cx), BEFORE);
    let said = h.panel(cx).read_with(cx, |p, _| {
        p.thread()
            .entries
            .iter()
            .filter_map(|e| match e {
                nv_threads::Entry::Agent { parts, .. } => Some(format!("{parts:?}")),
                _ => None,
            })
            .collect::<String>()
    });
    assert!(said.contains("changed on disk"), "{said}");
}

/// X1-I1 (5): an Explorer move of the file in flight holds the agent's write back.
#[gpui::test]
fn an_agent_write_during_a_move_of_the_file_is_refused(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    let from = file.clone();
    h.window
        .update(cx, |wb, _, _| {
            wb.begin_move_for_test(&from, &from);
        })
        .unwrap();
    send(&h, cx, "go");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert_eq!(h.text(cx), BEFORE);
}

/// X1-M3 (b): a document opened for a path that did not exist is created by the agent's
/// write and is no longer new.
#[gpui::test]
fn an_agent_write_creates_the_file_of_a_new_file_document(cx: &mut TestAppContext) {
    let h = support::fake::setup_chat(cx, |dir| {
        support::steps(json!([
            {"do": "write", "path": dir.join("new.rs"), "content": AFTER},
            {"do": "text", "text": "created"}
        ]))
    });
    let file = h.dir.join("new.rs");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_paths(vec![file.clone()], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(wb_doc(&h, cx, |d, cx| d.is_dirty(cx)));
    send(&h, cx, "go");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
    assert!(!wb_doc(&h, cx, |d, cx| d.is_dirty(cx)), "no longer new");
}

/// X1-I4: Undo reads the agent's text from the record. An editor with unsaved typing is
/// not the agent's text and is not undone with it.
#[gpui::test]
fn undo_leaves_a_document_with_the_users_typing_alone(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, true);
    cx.simulate_input(h.any, "typed ");
    let typed = h.text(cx);
    send(&h, cx, "go");
    h.until(cx, "the agent edits", |p, _| {
        !p.is_busy() && pending(p) == 1
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER, "on disk");
    assert_eq!(h.text(cx), typed, "the editor keeps the user's text");
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    cx.run_until_parked();
    assert_eq!(h.text(cx), typed, "the user's typing is not undone");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        AFTER,
        "nothing was written"
    );
    h.panel(cx).read_with(cx, |p, _| {
        assert_eq!(pending(p), 1, "the change stays to review");
        assert!(
            p.notices()
                .iter()
                .any(|n| n.text.contains("unsaved changes")),
            "the user is told"
        );
    });
}

/// X1-I4: after the user has saved or reverted, the same Undo puts the agent's change back.
#[gpui::test]
fn undo_works_once_the_document_is_clean(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, true);
    cx.simulate_input(h.any, "typed ");
    send(&h, cx, "go");
    h.until(cx, "the agent edits", |p, _| {
        !p.is_busy() && pending(p) == 1
    });
    // Revert the user's typing: the document reloads from disk, the agent's text.
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb.active_document().unwrap().id;
            wb.revert_document_for_test(id, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(h.text(cx), AFTER);
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "undone", |p, _| pending(p) == 0);
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert_eq!(h.text(cx), BEFORE);
}
