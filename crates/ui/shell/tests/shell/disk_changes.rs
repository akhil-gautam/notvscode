//! Open documents follow the disk: a clean one reloads when its file changes, a dirty one is
//! never overwritten behind the user's back (VS Code's `FILE_MODIFIED_SINCE` save conflict).
use crate::support;

use gpui::TestAppContext;
use std::path::Path;
use std::time::Duration;
use support::{Harness, setup};

/// What the Explorer's watcher does for a batch: route the changed paths to the workbench.
fn disk_changed(h: &Harness, cx: &mut TestAppContext, path: &Path) {
    let paths = vec![path.to_path_buf()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// Writes `text` as another program would: a later modification time or a different size.
fn external_write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn selection(h: &Harness, cx: &mut TestAppContext) -> std::ops::Range<usize> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .selections()
                .primary()
                .range()
        })
        .unwrap()
}

#[gpui::test]
fn an_external_edit_of_a_clean_open_file_reloads_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "hello world\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "right right right");
    let before = selection(&h, cx);
    external_write(&a, "hello there, world\n");
    disk_changed(&h, cx, &a);
    assert_eq!(h.text(cx), "hello there, world\n");
    assert!(!h.edited(cx), "a reload is not an edit");
    assert_eq!(selection(&h, cx), before, "the cursor stays where it was");
    // Typing goes on from there, and a save writes the new text.
    cx.simulate_input(h.any, "!");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "hel!lo there, world\n"
    );
}

/// Undo steps back over the typed text only if the buffer was not replaced by a reload
/// (a reload starts a new history), so it tells a reload from none.
fn undo_still_works(h: &Harness, cx: &mut TestAppContext) -> bool {
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    h.edited(cx) || !h.text(cx).starts_with('x')
}

#[gpui::test]
fn the_files_own_save_is_not_an_external_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(!h.edited(cx));
    // The watcher reports our own write while the document is clean: it is not reloaded
    // (a reload would drop the undo history) and nothing asks.
    disk_changed(&h, cx, &a);
    assert!(!cx.has_pending_prompt());
    assert!(
        undo_still_works(&h, cx),
        "the buffer was reloaded after its own save"
    );
    assert_eq!(h.text(cx), "one\n");
}

#[gpui::test]
fn an_event_during_a_save_is_not_an_external_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    h.window
        .update(cx, |wb, window, cx| wb.save_active(window, cx))
        .unwrap();
    for _ in 0..1_000 {
        let flying = h
            .window
            .update(cx, |wb, _, _| {
                wb.active_document().unwrap().save_in_flight()
            })
            .unwrap();
        if flying {
            break;
        }
        assert!(cx.executor().tick(), "the save never started");
    }
    let paths = vec![a.clone()];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&paths, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    disk_changed(&h, cx, &a);
    assert!(!cx.has_pending_prompt());
    assert!(!h.edited(cx));
    assert!(undo_still_works(&h, cx), "reloaded over its own write");
    assert_eq!(h.text(cx), "one\n");
}

#[gpui::test]
fn a_writer_that_renames_a_temp_file_over_it_is_followed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    let tmp = h.dir.join(".a.txt.tmp");
    std::fs::write(&tmp, "two, from an atomic writer\n").unwrap();
    std::fs::rename(&tmp, &a).unwrap();
    disk_changed(&h, cx, &a);
    assert_eq!(h.text(cx), "two, from an atomic writer\n");
    assert!(!h.edited(cx));
    // The new file is the one the document knows now: a save of an edit is not "newer".
    cx.simulate_input(h.any, "!");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "!two, from an atomic writer\n"
    );
}

#[gpui::test]
fn undoing_back_to_clean_after_an_external_change_reloads(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    disk_changed(&h, cx, &a);
    assert_eq!(
        h.text(cx),
        "my mine\n",
        "the edit stays while it is unsaved"
    );
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "theirs, changed outside\n");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn the_stamp_is_the_new_files_after_save_as_and_rename(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    // Save As: the new file's own write is not an external change.
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-shift-s");
    let b = h.dir.join("b.txt");
    let chosen = b.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    cx.run_until_parked();
    disk_changed(&h, cx, &b);
    assert!(undo_still_works(&h, cx), "reloaded after Save As");
    // Rename: the same file under another name is not an external change either.
    cx.simulate_keystrokes(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    let c = h.dir.join("c.txt");
    let b_key = b.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&b, &b_key))
        .unwrap();
    std::fs::rename(&b, &c).unwrap();
    let (from, to) = (b.clone(), c.clone());
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &b_key, &to, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    disk_changed(&h, cx, &c);
    assert!(undo_still_works(&h, cx), "reloaded after a rename");
}

#[gpui::test]
fn a_file_deleted_on_disk_keeps_its_buffer(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    std::fs::remove_file(&a).unwrap();
    disk_changed(&h, cx, &a);
    assert_eq!(h.text(cx), "one\n");
    assert!(!h.edited(cx));
    assert_eq!(h.tabs(cx), 1);
    // Typing and saving writes the file again.
    cx.simulate_input(h.any, "x");
    disk_changed(&h, cx, &a);
    assert_eq!(h.text(cx), "xone\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xone\n");
}

#[gpui::test]
fn a_reload_that_a_save_overtook_is_dropped(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "old\n");
    h.open(cx, &a);
    // A reload planned now reads the file as it is.
    let planned = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().disk_stamp())
        .unwrap();
    let stale = nv_fs::load(&a).unwrap();
    // Meanwhile the file changed, the user typed and overwrote it.
    external_write(&a, "newer outside\n");
    cx.simulate_input(h.any, "mine ");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Overwrite");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "mine old\n");
    // The read from before lands now.
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb.active_document().unwrap().id;
            wb.finish_reload_for_test(id, planned, stale, window, cx)
        })
        .unwrap();
    assert_eq!(
        h.text(cx),
        "mine old\n",
        "older text did not replace the saved buffer"
    );
}

#[gpui::test]
fn a_move_to_another_volume_does_not_make_the_next_save_conflict(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    let b = h.dir.join("b.txt");
    let a_key = a.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    // Copy then delete gives the file a new modification time.
    std::fs::copy(&a, &b).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(30);
    std::fs::File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_modified(later)
        .unwrap();
    std::fs::remove_file(&a).unwrap();
    let (from, to) = (a.clone(), b.clone());
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &a_key, &to, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "no false 'newer' prompt");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "xone\n");
}

/// The move re-stamps only a document that was current: a file someone else changed before it
/// moved is still newer than what the document read, and saving it asks.
#[gpui::test]
fn an_external_edit_before_a_move_still_conflicts_after_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    let b = h.dir.join("b.txt");
    let a_key = a.canonicalize().unwrap();
    cx.simulate_input(h.any, "mine ");
    // Another program writes the file; nobody noticed before the move.
    external_write(&a, "theirs, changed outside\n");
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    std::fs::rename(&a, &b).unwrap();
    let (from, to) = (a.clone(), b.clone());
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &a_key, &to, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "the save asks about their edit");
    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "theirs, changed outside\n"
    );
}

#[gpui::test]
fn an_auto_save_timer_from_before_a_cancel_does_not_ask_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(user.parent().unwrap()).unwrap();
    std::fs::write(
        &user,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 500 }"#,
    )
    .unwrap();
    let u = user.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, u));
    cx.run_until_parked();
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    // The timer starts with this edit.
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    // The old timer fires with the conflict known: nothing asks.
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn saving_a_dirty_file_that_changed_on_disk_asks_and_overwrite_writes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    disk_changed(&h, cx, &a);
    assert_eq!(h.text(cx), "my mine\n", "unsaved edits are not replaced");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    let (message, _) = cx.pending_prompt().expect("a prompt");
    assert_eq!(
        message,
        "Failed to save 'a.txt': The content of the file is newer. Please compare your version with the file contents or overwrite the content of the file with your changes."
    );
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "theirs, changed outside\n",
        "nothing was written before the answer"
    );
    cx.simulate_prompt_answer("Overwrite");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "my mine\n");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn revert_takes_the_disks_content_and_drops_the_edits(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Revert");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "theirs, changed outside\n");
    assert!(!h.edited(cx));
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "theirs, changed outside\n"
    );
}

#[gpui::test]
fn cancelling_the_conflict_keeps_both_and_the_close_waits(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    // Close: Save -> conflict -> Cancel leaves the tab open.
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "the conflict question");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1);
    assert!(h.edited(cx));
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "theirs, changed outside\n"
    );
}

#[gpui::test]
fn auto_save_never_overwrites_newer_disk_content(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(user.parent().unwrap()).unwrap();
    std::fs::write(
        &user,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 500 }"#,
    )
    .unwrap();
    let u = user.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, u));
    cx.run_until_parked();
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "theirs, changed outside\n",
        "auto save did not write over it"
    );
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    // The conflict is known: further typing does not ask again until the user saves.
    cx.simulate_input(h.any, "x");
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "theirs, changed outside\n"
    );
}

/// A read that a save overtook says nothing about the file now: it must not mark a document
/// edited since as changed on disk, or undoing back to clean would reload it and drop the
/// undo history.
#[gpui::test]
fn a_stale_reload_does_not_mark_an_edited_document_changed_on_disk(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "old\n");
    h.open(cx, &a);
    let planned = h
        .window
        .update(cx, |wb, _, _| wb.active_document().unwrap().disk_stamp())
        .unwrap();
    let stale = nv_fs::load(&a).unwrap();
    // The file changed, the user typed and overwrote it, then typed again.
    external_write(&a, "newer outside\n");
    cx.simulate_input(h.any, "mine ");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Overwrite");
    cx.run_until_parked();
    cx.simulate_input(h.any, "y");
    assert!(h.edited(cx));
    // The read from before lands while the document is dirty.
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb.active_document().unwrap().id;
            wb.finish_reload_for_test(id, planned, stale, window, cx)
        })
        .unwrap();
    // Undo back to clean, and once more: the history is still there.
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "mine old\n");
    assert!(!h.edited(cx));
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    assert_eq!(
        h.text(cx),
        "old\n",
        "the undo history was dropped by a reload"
    );
}

/// Overwrite after the "newer on disk" question writes the document's file as it is named
/// now: renamed while the question was up, the old name must not come back.
#[gpui::test]
fn overwrite_after_a_rename_meanwhile_writes_the_new_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "mine\n");
    let b = h.dir.join("b.txt");
    h.open(cx, &a);
    let a_key = a.canonicalize().unwrap();
    cx.simulate_input(h.any, "my ");
    external_write(&a, "theirs, changed outside\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "the conflict question");
    // Renamed while it is up.
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    std::fs::rename(&a, &b).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&a, &a_key, &b, &before, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Overwrite");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "my mine\n");
    assert!(!a.exists(), "the old name did not come back");
    assert!(!h.edited(cx));
}
