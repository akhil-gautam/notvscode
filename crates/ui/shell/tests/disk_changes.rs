//! Open documents follow the disk: a clean one reloads when its file changes, a dirty one is
//! never overwritten behind the user's back (VS Code's `FILE_MODIFIED_SINCE` save conflict).
mod support;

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

#[gpui::test]
fn the_files_own_save_is_not_an_external_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "one\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    cx.simulate_input(h.any, "y");
    // The watcher reports our own write; the text typed since stays.
    disk_changed(&h, cx, &a);
    assert_eq!(h.text(cx), "xyone\n");
    assert!(h.edited(cx));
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
