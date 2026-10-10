//! Hot exit: which documents are backed up for which shutdown, the backup timer, the
//! save-confirm and backup-failure dialogs, and bringing unsaved work back.
mod support;

use gpui::{TestAppContext, WindowHandle};
use nv_shell::Workbench;
use nv_shell::hot_exit::{
    BackupSet, HotExit, ShutdownReason, backup_set, install_backups, save_confirm_text,
};
use nv_shell::session::capture_window;
use nv_workspace::backup::{BackupKey, BackupStore};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use support::Harness;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn backup_set_matches_the_bundle_table() {
    use BackupSet::*;
    use HotExit::*;
    use ShutdownReason::*;
    // The rows named by the bundle (`shouldBackupBeforeShutdown`, WB offset 19416007).
    let rows: &[(ShutdownReason, HotExit, bool, bool, usize, BackupSet)] = &[
        (Close, OnExit, true, true, 1, UntitledOnly),
        (Close, OnExit, false, true, 1, Nothing),
        (Close, OnExit, false, false, 1, All),
        (Close, OnExit, false, false, 2, Nothing),
        (Close, OnExit, true, false, 2, UntitledOnly),
        (Close, OnExit, true, false, 1, All),
        (Close, OnExitAndWindowClose, true, true, 2, All),
        (Close, OnExitAndWindowClose, false, true, 1, Nothing),
        (Load, OnExit, true, true, 1, UntitledOnly),
        (Load, OnExitAndWindowClose, true, true, 1, All),
        (Load, OnExit, false, true, 1, Nothing),
        (Load, OnExitAndWindowClose, false, false, 1, Nothing),
    ];
    for &(reason, mode, folder, mac, windows, want) in rows {
        assert_eq!(
            backup_set(reason, mode, folder, mac, windows),
            want,
            "{reason:?} {mode:?} folder={folder} mac={mac} windows={windows}"
        );
    }
    // `off` backs up nothing, Quit and Reload everything, whatever the rest says.
    for folder in [false, true] {
        for mac in [false, true] {
            for windows in [1, 2] {
                for reason in [Close, Quit, Reload, Load] {
                    assert_eq!(backup_set(reason, Off, folder, mac, windows), Nothing);
                }
                for mode in [OnExit, OnExitAndWindowClose] {
                    assert_eq!(backup_set(Quit, mode, folder, mac, windows), All);
                    assert_eq!(backup_set(Reload, mode, folder, mac, windows), All);
                }
            }
        }
    }
}

#[test]
fn save_confirm_text_one_and_many() {
    let one = save_confirm_text(&names(&["a.txt"]));
    assert_eq!(
        one.message,
        "Do you want to save the changes you made to a.txt?"
    );
    assert_eq!(
        one.detail,
        "Your changes will be lost if you don't save them."
    );
    assert_eq!(
        (one.save_label, one.dont_save_label, one.cancel_label),
        ("Save", "Don't Save", "Cancel")
    );
    let three = save_confirm_text(&names(&["a", "b", "c"]));
    assert_eq!(
        three.message,
        "Do you want to save the changes to the following 3 files?"
    );
    assert_eq!(
        three.detail,
        "a\nb\nc\n\nYour changes will be lost if you don't save them."
    );
    assert_eq!(three.save_label, "Save All");
    let many: Vec<String> = (1..=12).map(|i| format!("f{i}")).collect();
    let twelve = save_confirm_text(&many);
    assert!(twelve.detail.starts_with("f1\nf2\n"), "{}", twelve.detail);
    assert!(
        twelve
            .detail
            .contains("f10\n...2 additional files not shown\n\nYour changes"),
        "{}",
        twelve.detail
    );
    assert!(!twelve.detail.contains("f11"));
    let eleven = save_confirm_text(&many[..11]);
    assert!(
        eleven
            .detail
            .contains("f10\n...1 additional file not shown\n\n"),
        "{}",
        eleven.detail
    );
}

fn with_backups(cx: &mut TestAppContext) -> (Harness, PathBuf) {
    let root = tempfile::tempdir().unwrap().keep().join("Backups");
    let r = root.clone();
    let h = support::setup_with(cx, move |cx| install_backups(cx, r, true));
    (h, root)
}

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let json = json.to_string();
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(&json)).unwrap())
        .unwrap();
}

fn backup_id(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| wb.backup_id().to_string())
        .unwrap()
}

fn wait(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// Starts a shutdown of `h`'s window for `reason`; the flag says whether it may go.
fn shutdown(h: &Harness, cx: &mut TestAppContext, reason: ShutdownReason) -> Rc<Cell<bool>> {
    let go = Rc::new(Cell::new(false));
    let g = go.clone();
    h.window
        .update(cx, |wb, window, cx| {
            wb.confirm_shutdown(reason, window, cx, move |_, _, _| g.set(true))
        })
        .unwrap();
    cx.run_until_parked();
    go
}

fn new_window(cx: &mut TestAppContext) -> WindowHandle<Workbench> {
    let window = cx.add_window(Workbench::new);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
}

fn relaunch(h: &Harness, cx: &mut TestAppContext) -> WindowHandle<Workbench> {
    let session = h
        .window
        .update(cx, |wb, window, cx| capture_window(wb, window, cx))
        .unwrap();
    let window = new_window(cx);
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx)
        })
        .unwrap();
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    window
}

fn text_of(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> String {
    window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().text()
        })
        .unwrap()
}

fn tabs(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .map(|d| (d.file_name(), d.is_dirty(cx)))
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_dirty_and_an_untitled_buffer_survive_quit_and_relaunch(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "edited ");
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "scratch");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(
        go.get(),
        "everything is backed up: no question, the quit goes on"
    );
    assert!(!cx.has_pending_prompt());
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    assert_eq!(store.list(&id).len(), 2);
    // A fresh window with the same backup folder brings both back.
    let window = relaunch(&h, cx);
    let shown = tabs(window, cx);
    assert!(shown.contains(&("a.txt".to_string(), true)), "{shown:?}");
    assert_eq!(shown.len(), 2, "{shown:?}");
    let a_text = window
        .update(cx, |wb, _, cx| {
            let d = wb.documents.iter().find(|d| d.path.is_some()).unwrap();
            d.primary_view().read(cx).editor().text()
        })
        .unwrap();
    assert_eq!(a_text, "edited disk\n");
    let untitled = window
        .update(cx, |wb, _, cx| {
            let d = wb.documents.iter().find(|d| d.untitled.is_some()).unwrap();
            d.primary_view().read(cx).editor().text()
        })
        .unwrap();
    assert_eq!(untitled, "scratch");
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "disk\n",
        "the file itself is untouched"
    );
}

#[gpui::test]
fn a_backup_is_written_one_second_after_the_last_edit_and_edits_reschedule(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    let key = BackupKey::File(a.clone());
    cx.simulate_input(h.any, "1");
    wait(cx, 999);
    cx.simulate_input(h.any, "2");
    wait(cx, 999);
    assert_eq!(store.read(&id, &key), None, "the edit restarted the timer");
    wait(cx, 1);
    let (meta, content) = store
        .read(&id, &key)
        .expect("one second after the last edit");
    assert_eq!(content, "12disk\n");
    assert_eq!(meta.resource, a.to_string_lossy());
    assert!(meta.mtime_ms.is_some());
}

#[gpui::test]
fn saving_cancels_and_deletes_the_backup(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    let key = BackupKey::File(a.clone());
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert!(store.read(&id, &key).is_some());
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(store.read(&id, &key), None, "saved: no backup");
    // A pending backup of an edit that is then saved is cancelled.
    cx.simulate_input(h.any, "y");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    wait(cx, 1500);
    assert_eq!(store.read(&id, &key), None);
}

#[gpui::test]
fn reverting_deletes_the_backup(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    let key = BackupKey::File(a.clone());
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert!(store.read(&id, &key).is_some());
    run(&h, cx, "workbench.action.files.revert");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(store.read(&id, &key), None);
    wait(cx, 1500);
    assert_eq!(
        store.read(&id, &key),
        None,
        "a clean document has no backup"
    );
}

#[gpui::test]
fn hot_exit_off_asks_to_save_and_dont_save_closes_and_loses_the_edit(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    settings(&h, cx, r#"{ "files.hotExit": "off" }"#);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Close);
    let (message, _) = cx.pending_prompt().expect("a question");
    assert_eq!(
        message,
        "Do you want to save the changes you made to a.txt?"
    );
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(go.get());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "disk\n");
    assert!(!root.exists() || BackupStore::new(root).list("x").is_empty());
}

#[gpui::test]
fn cancel_keeps_the_window_open(cx: &mut TestAppContext) {
    let (h, _root) = with_backups(cx);
    settings(&h, cx, r#"{ "files.hotExit": "off" }"#);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Close);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!go.get());
}

#[gpui::test]
fn save_writes_the_file_then_closes(cx: &mut TestAppContext) {
    let (h, _root) = with_backups(cx);
    settings(&h, cx, r#"{ "files.hotExit": "off" }"#);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Close);
    cx.simulate_prompt_answer("Save");
    for _ in 0..10 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(go.get());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xdisk\n");
}

/// A backup folder that cannot be made fails the backup: the error dialog, whose OK vetoes
/// the shutdown and whose last button (by reason) goes on.
#[gpui::test]
fn a_failed_backup_shows_the_error_dialog_with_ok_and_the_force_button_per_reason(
    cx: &mut TestAppContext,
) {
    let blocker = tempfile::NamedTempFile::new().unwrap();
    let root = blocker.path().join("Backups");
    let r = root.clone();
    let h = support::setup_with(cx, move |cx| install_backups(cx, r, true));
    // A folder is open, so a window close backs up only untitled documents: it gets one.
    support::git::open_folder(&h, cx, &h.dir);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "u");
    for (reason, force) in [
        (ShutdownReason::Close, "Close Anyway"),
        (ShutdownReason::Quit, "Quit Anyway"),
        (ShutdownReason::Reload, "Reload Anyway"),
    ] {
        let go = shutdown(&h, cx, reason);
        let (message, detail) = cx.pending_prompt().expect("the error dialog");
        assert_eq!(
            message,
            "The following editors with unsaved changes could not be saved to the backup location."
        );
        let tail =
            "Try saving or reverting the editors with unsaved changes first and then try again.";
        assert!(detail.ends_with(tail), "{detail}");
        // Close backs up the untitled one only (and it failed); the file is asked about too.
        assert!(detail.contains('u'), "{detail}");
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert!(!go.get(), "OK vetoes");
        let go = shutdown(&h, cx, reason);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer(force);
        cx.run_until_parked();
        assert!(go.get(), "{force} goes on");
    }
}

#[gpui::test]
fn a_backup_for_a_deleted_file_reopens_as_dirty_content(cx: &mut TestAppContext) {
    let (h, _root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "unsaved ");
    shutdown(&h, cx, ShutdownReason::Quit);
    std::fs::remove_file(&a).unwrap();
    let window = relaunch(&h, cx);
    let shown = tabs(window, cx);
    assert_eq!(shown, [("a.txt".to_string(), true)], "{shown:?}");
    assert_eq!(text_of(window, cx), "unsaved disk\n");
}

#[gpui::test]
fn a_file_changed_since_the_backup_arms_the_conflict_check(cx: &mut TestAppContext) {
    let (h, _root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "mine ");
    shutdown(&h, cx, ShutdownReason::Quit);
    std::thread::sleep(Duration::from_millis(50));
    std::fs::write(&a, "theirs, changed meanwhile\n").unwrap();
    let window = relaunch(&h, cx);
    assert_eq!(text_of(window, cx), "mine disk\n");
    let any: gpui::AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-s");
    cx.run_until_parked();
    let (message, _) = cx.pending_prompt().expect("the conflict dialog");
    assert!(
        message.starts_with("Failed to save 'a.txt': The content of the file is newer"),
        "{message}"
    );
}

#[gpui::test]
fn parity_capture_env_disables_backups(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap().keep().join("Backups");
    let r = root.clone();
    // The app installs backups with `enabled = session_enabled(env)`, false when
    // NOTVSCODE_WINDOW_BOUNDS pins the window.
    let h = support::setup_with(cx, move |cx| install_backups(cx, r, false));
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    wait(cx, 3000);
    assert!(!root.exists(), "no backup is written");
    let _ = Path::new("");
}
