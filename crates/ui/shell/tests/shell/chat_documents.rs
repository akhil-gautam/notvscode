//! The agent's writes to documents that are open (X1-C1, X1-I1, X1-I4): they go through the
//! document's own save path, never write the user's unsaved typing, and keep the language
//! server in step.
use crate::support;

use gpui::TestAppContext;
use nv_agent_host::ReviewDecision;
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
    // With no folder open the agent takes no checkpoint (X2-M3), so a file it writes
    // itself is not reviewed: the project is open, as a user's would be.
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &file);
    ready(&h, cx);
    (h, file)
}

/// X2-M3 in the shell: a new window has no folder, so its sessions take no checkpoint; the
/// panel learns the folder when one is opened.
#[gpui::test]
fn the_chat_knows_which_folders_are_open(cx: &mut TestAppContext) {
    let h = support::fake::setup_chat(cx, |_| support::steps(json!([])));
    let workspace = |h: &support::Harness, cx: &mut TestAppContext| {
        h.panel(cx)
            .read_with(cx, |p, _| p.workspace().map(<[PathBuf]>::to_vec))
    };
    assert_eq!(workspace(&h, cx), Some(Vec::new()), "no folder is open");
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(workspace(&h, cx), Some(vec![h.dir.clone()]));
}

fn focus_editor(h: &support::Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The turn is over and the working set has its changes, including those the turn-end diff
/// of the disk collects on a thread of its own (a move made before it arrives would show up
/// in it as a deletion and a new file).
fn finished(h: &support::Harness, cx: &mut TestAppContext) {
    h.until(cx, "the agent edits", |p, _| {
        !p.is_busy() && !p.session().is_some_and(|s| s.turn_diff_pending()) && pending(p) == 1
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

/// X1-I1 (4), and the review's note: a file that changed on disk behind a clean buffer is not
/// overwritten by an agent write computed from the old text; the refusal says "read it
/// again" and that can now succeed, as the editor has taken the file's text meanwhile (the
/// agent's `fs/read_text_file` answers from the editor), so the next attempt goes through.
#[gpui::test]
fn an_agent_write_to_a_document_stale_on_disk_is_refused_and_the_document_reloaded(
    cx: &mut TestAppContext,
) {
    let (h, file) = agent(cx, false);
    // A formatter in the terminal rewrote the file; the watcher has not run yet.
    fs::write(&file, "external change!\n").unwrap();
    send(&h, cx, "go");
    h.until(cx, "the turn ends", |p, _| !p.is_busy());
    assert_eq!(fs::read_to_string(&file).unwrap(), "external change!\n");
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
    assert_eq!(
        h.text(cx),
        "external change!\n",
        "the editor holds the file's text now, so a read gives the agent the real one"
    );
    assert!(!h.edited(cx));
    // The agent tries again, from the text it reads now.
    send(&h, cx, "again");
    h.until(cx, "the agent edits", |p, _| !p.is_busy());
    assert_eq!(h.text(cx), AFTER);
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER);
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

/// X1-I4 (R-I1), as VS Code's `_doReject`: Undo reverts the agent's hunks in the editor even
/// though the user has typed since, the typing outside them stays, and nothing is written
/// (the document is not all the agent's: `allEditsAreFromUs` is false).
#[gpui::test]
fn undo_keeps_the_users_typing_and_saves_nothing(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    send(&h, cx, "go");
    finished(&h, cx);
    assert_eq!(fs::read_to_string(&file).unwrap(), AFTER, "the agent saved");
    focus_editor(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, "typed");
    assert!(wb_doc(&h, cx, |d, cx| d.is_dirty(cx)));
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    cx.run_until_parked();
    assert_eq!(
        h.text(cx),
        format!("{BEFORE}typed"),
        "the agent's change is undone, the user's typing is not"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        AFTER,
        "the user's typing was not saved for them"
    );
    assert!(wb_doc(&h, cx, |d, cx| d.is_dirty(cx)), "still unsaved");
    h.panel(cx).read_with(cx, |p, _| {
        assert_eq!(pending(p), 0, "decided");
        assert!(p.notices().is_empty(), "{:?}", p.notices());
    });
}

/// VS Code's `allEditsAreFromUs` is sticky: once the user has edited the document during the
/// agent session, Undo never saves it, even after the user saved their typing (the document
/// is clean again, but not all the agent's).
#[gpui::test]
fn undo_after_the_user_edited_and_saved_is_still_not_saved(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    send(&h, cx, "go");
    finished(&h, cx);
    focus_editor(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-down");
    cx.simulate_input(h.any, "typed");
    cx.simulate_keystrokes(h.any, "cmd-s");
    h.until(cx, "the user's save", |_, _| {
        fs::read_to_string(&file).unwrap() == format!("{AFTER}typed")
    });
    assert!(!wb_doc(&h, cx, |d, cx| d.is_dirty(cx)), "clean again");
    cx.simulate_keystrokes(h.any, "ctrl-cmd-i cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "undone", |p, _| pending(p) == 0);
    assert_eq!(h.text(cx), BEFORE, "the editor took the undo");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("{AFTER}typed"),
        "but nothing was saved for the user"
    );
    assert!(wb_doc(&h, cx, |d, cx| d.is_dirty(cx)), "left unsaved");
}

/// X1 re-review M-E: an Undo on a clean document whose file changed on disk is refused after
/// the editor took the file's text, and says so to the user, not "read it again" (which is
/// addressed to the agent).
#[gpui::test]
fn undo_of_a_document_stale_on_disk_says_so_to_the_user(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    send(&h, cx, "go");
    finished(&h, cx);
    fs::write(&file, "external change!\n").unwrap();
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "the refusal", |p, _| !p.notices().is_empty());
    let notice = h
        .panel(cx)
        .read_with(cx, |p, _| p.notices()[0].text.clone());
    assert!(notice.contains("changed on disk"), "{notice}");
    assert!(!notice.contains("read it again"), "{notice}");
    assert!(notice.contains("Undo"), "it says what to do: {notice}");
}

/// R-I1: with every edit the agent's, the undo is saved.
#[gpui::test]
fn undo_of_a_clean_document_is_saved(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    send(&h, cx, "go");
    finished(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "undone", |p, _| pending(p) == 0);
    assert_eq!(h.text(cx), BEFORE);
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE);
    assert!(!wb_doc(&h, cx, |d, cx| d.is_dirty(cx)));
}

/// R-I1: a file the user moved in the app is reviewed at its new path.
#[gpui::test]
fn undo_after_the_user_moved_the_file_reverts_the_new_path(cx: &mut TestAppContext) {
    let (h, file) = agent(cx, false);
    send(&h, cx, "go");
    finished(&h, cx);
    let moved = file.with_file_name("b.rs");
    let from = file.clone();
    let to = moved.clone();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&from, &from))
        .unwrap();
    fs::rename(&file, &moved).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &from, &to, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.panel(cx).read_with(cx, |p, _| {
        assert_eq!(pending(p), 1);
        assert!(p.session().unwrap().review().file(&moved).is_some());
    });
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.simulate_prompt_answer("Yes");
    h.until(cx, "undone", |p, _| pending(p) == 0);
    assert_eq!(fs::read_to_string(&moved).unwrap(), BEFORE);
    assert!(!file.exists(), "the old name is not recreated");
    assert_eq!(h.text(cx), BEFORE);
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

/// X1-M3 (a): a read-only editor (a file that is not UTF-8) cannot take edits. When the host
/// reports the file changed on disk, it is not adopted as if the editor had its text: the
/// document keeps the stamp it read, so the disk check reloads it.
#[gpui::test]
fn an_agent_change_to_a_read_only_document_is_left_to_the_disk_check(cx: &mut TestAppContext) {
    use nv_agent_panel::Documents;
    let h = support::fake::setup_chat(cx, |_| support::steps(json!([])));
    let file = h.dir.join("b.rs");
    fs::write(&file, [0xff, 0xfe, b'a', 0x80, b'\n']).unwrap();
    h.open(cx, &file);
    ready(&h, cx);
    assert!(wb_doc(&h, cx, |d, _| d.meta.read_only), "not editable");
    let read = wb_doc(&h, cx, |d, _| d.disk_stamp());
    fs::write(&file, "text now\n").unwrap();
    let docs = nv_shell::chat::WorkbenchDocuments(h.window.root(cx).unwrap().downgrade());
    cx.update(|cx| docs.reload(std::slice::from_ref(&file), cx));
    assert_eq!(
        wb_doc(&h, cx, |d, _| d.disk_stamp()),
        read,
        "the editor was not marked as holding the new file"
    );
    assert_ne!(read, nv_fs::stamp(&file));
}

fn agent_deleted_open_clean(
    cx: &mut TestAppContext,
    names: &[&str],
) -> (support::Harness, Vec<PathBuf>) {
    let h = support::fake::setup_chat(cx, |dir| {
        let _ = dir;
        support::steps(json!([
            {"do": "text", "text": "DELETING_NOW"},
            {"do": "sleep", "ms": 1500},
            {"do": "text", "text": "deleted"}
        ]))
    });
    init_repo(&h.dir);
    let files: Vec<PathBuf> = names.iter().map(|n| h.file(n, BEFORE)).collect();
    commit_all(&h.dir, "init");
    let folder = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(folder, window, cx))
        .unwrap();
    cx.run_until_parked();
    for f in &files {
        h.open(cx, f);
    }
    ready(&h, cx);
    send(&h, cx, "go");
    h.until(cx, "the turn to start and checkpoint", |p, _| {
        p.session().is_some_and(|s| {
            s.thread().entries.iter().any(|e| {
                matches!(e, nv_threads::Entry::Agent { parts, .. } if format!("{parts:?}").contains("DELETING_NOW"))
            })
        })
    });
    for f in &files {
        fs::remove_file(f).unwrap();
    }
    h.window
        .update(cx, |wb, window, cx| {
            wb.check_documents_on_disk(None, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.until(cx, "the turn diff of the deletions", |p, _| {
        !p.is_busy()
            && !p.session().is_some_and(|s| s.turn_diff_pending())
            && pending(p) == names.len()
    });
    for f in &files {
        let marked = h
            .window
            .update(cx, |wb, _, _| {
                let id = wb.doc_for_any_path(f).unwrap();
                wb.doc(id).unwrap().deleted
            })
            .unwrap();
        assert!(marked, "{} is marked deleted", f.display());
        assert!(
            !h.window
                .update(cx, |wb, _, cx| {
                    let id = wb.doc_for_any_path(f).unwrap();
                    wb.doc(id).unwrap().is_dirty(cx)
                })
                .unwrap()
        );
    }
    (h, files)
}

#[gpui::test]
fn undo_file_restores_a_deleted_file_still_open_in_a_clean_tab(cx: &mut TestAppContext) {
    let (h, files) = agent_deleted_open_clean(cx, &["a.rs"]);
    let file = files[0].clone();
    h.panel(cx).update(cx, |p, cx| {
        p.review(ReviewDecision::UndoFile(file.clone()), cx)
    });
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(&file).unwrap(), BEFORE, "back on disk");
    assert_eq!(h.text(cx), BEFORE);
    h.window
        .update(cx, |wb, _, cx| {
            let id = wb.doc_for_any_path(&file).unwrap();
            let d = wb.doc(id).unwrap();
            assert!(!d.deleted, "tab is no longer marked deleted");
            assert!(!d.is_dirty(cx), "tab is clean");
        })
        .unwrap();
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
}

#[gpui::test]
fn undo_all_restores_deleted_files_still_open_in_clean_tabs(cx: &mut TestAppContext) {
    let (h, files) = agent_deleted_open_clean(cx, &["a.rs", "b.rs"]);
    h.panel(cx)
        .update(cx, |p, cx| p.review(ReviewDecision::UndoAll, cx));
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            for f in &files {
                assert_eq!(fs::read_to_string(f).unwrap(), BEFORE, "back on disk");
                let id = wb.doc_for_any_path(f).unwrap();
                let d = wb.doc(id).unwrap();
                assert!(!d.deleted, "tab is no longer marked deleted");
                assert!(!d.is_dirty(cx), "tab is clean");
            }
        })
        .unwrap();
    assert_eq!(h.panel(cx).read_with(cx, |p, _| pending(p)), 0);
}
