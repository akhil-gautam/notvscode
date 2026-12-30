//! Hot exit: which documents are backed up for which shutdown, the backup timer, the
//! save-confirm and backup-failure dialogs, and bringing unsaved work back.
use crate::support;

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
    // `shouldBackupBeforeShutdown` (WB offset 19416065). Its third kind of answer,
    // `t.filter(i => i.capabilities & 4)`, is the scratchpads: an untitled model has
    // `capabilities = 2` (WB 4685351), and notvscode has no scratchpads, so that answer is
    // nothing, and a dirty untitled buffer is asked about instead.
    let rows: &[(ShutdownReason, HotExit, bool, bool, usize, BackupSet)] = &[
        // case 1 (CLOSE): a folder with onExitAndWindowClose is everything...
        (Close, OnExitAndWindowClose, true, true, 2, All),
        (Close, OnExitAndWindowClose, true, false, 1, All),
        // ... else on macOS or with several windows: scratchpads of a folder window, `[]`
        // of an empty one...
        (Close, OnExit, true, true, 1, Nothing),
        (Close, OnExit, false, true, 1, Nothing),
        (Close, OnExit, false, false, 2, Nothing),
        (Close, OnExit, true, false, 2, Nothing),
        (Close, OnExitAndWindowClose, false, true, 1, Nothing),
        // ... and the last window elsewhere is everything.
        (Close, OnExit, false, false, 1, All),
        (Close, OnExit, true, false, 1, All),
        (Close, OnExitAndWindowClose, false, false, 1, All),
        // case 4 (LOAD): a folder with onExitAndWindowClose is everything, another folder
        // window the scratchpads, an empty window `[]`.
        (Load, OnExitAndWindowClose, true, true, 1, All),
        (Load, OnExitAndWindowClose, true, false, 3, All),
        (Load, OnExit, true, true, 1, Nothing),
        (Load, OnExit, true, false, 1, Nothing),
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
    // `off` backs up nothing (`isHotExitEnabled`), Quit (case 2) and Reload (case 3)
    // everything, whatever the rest says.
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
fn a_file_with_a_short_auto_save_delay_backs_up_after_two_seconds() {
    use nv_settings::AutoSave::*;
    use nv_shell::hot_exit::backup_schedule_delay as delay;
    let ms = |d: Duration| d.as_millis();
    // `getBackupScheduleDelay` (WB 19412407): untitled is `default` (1000); otherwise
    // `hasShortAutoSaveDelay` (afterDelay, at most 1000 ms, not with autoSaveWhenNoErrors or
    // outside the workspace with autoSaveWorkspaceFilesOnly) is `delayed` (2000).
    assert_eq!(ms(delay(false, AfterDelay, 1000, false, false)), 2000);
    assert_eq!(ms(delay(false, AfterDelay, 100, false, false)), 2000);
    assert_eq!(ms(delay(false, AfterDelay, 1001, false, false)), 1000);
    assert_eq!(ms(delay(false, AfterDelay, 1000, true, false)), 1000);
    assert_eq!(ms(delay(false, AfterDelay, 1000, false, true)), 1000);
    assert_eq!(ms(delay(true, AfterDelay, 1000, false, false)), 1000);
    assert_eq!(ms(delay(false, Off, 1000, false, false)), 1000);
    assert_eq!(ms(delay(false, OnFocusChange, 1000, false, false)), 1000);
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

thread_local! {
    /// The temp folders of this test's backups, removed when the test's thread ends.
    static KEEP: std::cell::RefCell<Vec<tempfile::TempDir>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn with_backups(cx: &mut TestAppContext) -> (Harness, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Backups");
    KEEP.with(|k| k.borrow_mut().push(dir));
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
    wait(cx, 3000);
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
    let id = backup_id(&h, cx);
    assert!(
        !root.exists() || BackupStore::new(root).list(&id).is_empty(),
        "hot exit off keeps no backup"
    );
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
    support::git::open_folder(&h, cx, &h.dir);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "u");
    for (reason, force) in [
        (ShutdownReason::Quit, "Quit Anyway"),
        (ShutdownReason::Reload, "Reload Anyway"),
    ] {
        let go = shutdown(&h, cx, reason);
        let (message, detail) = cx.pending_prompt().expect("the error dialog");
        assert_eq!(
            message,
            "The following editors with unsaved changes could not be saved to the backup location."
        );
        // Both documents were backed up, both failed: the dialog names both (an untitled
        // tab is named by its first line).
        assert_eq!(
            detail,
            "a.txt\nu\nTry saving or reverting the editors with unsaved changes first and then try again."
        );
        cx.simulate_prompt_answer("OK");
        cx.run_until_parked();
        assert!(!go.get(), "OK vetoes");
        let go = shutdown(&h, cx, reason);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer(force);
        cx.run_until_parked();
        assert!(go.get(), "{force} goes on");
    }
    // Closing a folder window on macOS backs nothing up (and so fails nothing): it asks.
    if cfg!(target_os = "macos") {
        let go = shutdown(&h, cx, ShutdownReason::Close);
        let (message, _) = cx.pending_prompt().expect("the save-confirm dialog");
        assert!(
            message.starts_with("Do you want to save the changes"),
            "{message}"
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!go.get());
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
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Backups");
    KEEP.with(|k| k.borrow_mut().push(dir));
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

fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_folder_in(window: WindowHandle<Workbench>, cx: &mut TestAppContext, dir: &Path) {
    let dir = dir.to_path_buf();
    window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    settle(cx);
}

fn dirty_text(
    window: WindowHandle<Workbench>,
    cx: &mut TestAppContext,
    name: &str,
) -> Option<(String, bool)> {
    window
        .update(cx, |wb, _, cx| {
            let d = wb.documents.iter().find(|d| d.file_name() == name)?;
            Some((d.primary_view().read(cx).editor().text(), d.is_dirty(cx)))
        })
        .unwrap()
}

// C-1: a folder's backups wait for that folder; no startup deletes them.

#[gpui::test]
fn a_folders_backups_wait_for_that_folder_through_a_launch_that_opens_another(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let (a_dir, b_dir) = (h.dir.join("proj_a"), h.dir.join("proj_b"));
    std::fs::create_dir_all(&a_dir).unwrap();
    std::fs::create_dir_all(&b_dir).unwrap();
    let x = a_dir.join("x.txt");
    std::fs::write(&x, "disk\n").unwrap();
    open_folder_in(h.window, cx, &a_dir);
    h.open(cx, &x);
    cx.simulate_input(h.any, "unsaved ");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(go.get(), "backed up, so no question");
    let dir_a = nv_workspace::backup::folder_dir(&a_dir);
    let store = BackupStore::new(root);
    assert_eq!(store.list(&dir_a), [BackupKey::File(x.clone())]);
    // The next launch opens folder B only (a command line folder, `restoreWindows: one` and
    // `none` all come to this): housekeeping runs, and A's backup is still there.
    cx.update(|cx| nv_shell::hot_exit::prune_backups(cx));
    let other = new_window(cx);
    open_folder_in(other, cx, &b_dir);
    assert_eq!(store.list(&dir_a), [BackupKey::File(x.clone())]);
    // The first window went with the quit. Opening A later (in a window of its own) brings the
    // unsaved text back, dirty.
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    let again = new_window(cx);
    open_folder_in(again, cx, &a_dir);
    let shown = dirty_text(again, cx, "x.txt").expect("the file is back");
    assert_eq!(shown, ("unsaved disk\n".to_string(), true));
    assert_eq!(std::fs::read_to_string(&x).unwrap(), "disk\n");
}

#[gpui::test]
fn a_windows_without_a_folder_leaves_backups_that_an_empty_window_brings_back(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "scratch");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(go.get());
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    assert_eq!(store.empty_window_ids(), std::slice::from_ref(&id));
    cx.update(|cx| nv_shell::hot_exit::prune_backups(cx));
    assert_eq!(
        cx.update(|cx| nv_shell::hot_exit::empty_window_backups(cx)),
        std::slice::from_ref(&id)
    );
    // The launch opens a window with that id.
    let window = new_window(cx);
    let session = nv_workspace::session::WindowSession {
        backup_id: id,
        ..Default::default()
    };
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, false, window, cx)
        })
        .unwrap();
    settle(cx);
    assert_eq!(text_of(window, cx), "scratch");
}

// C-2: the bundle backs up untitled buffers on a window close only as scratchpads.

#[gpui::test]
fn closing_a_folder_window_with_a_dirty_untitled_buffer_asks_instead_of_backing_it_up(
    cx: &mut TestAppContext,
) {
    if !cfg!(target_os = "macos") {
        return; // elsewhere a single window's close backs everything up
    }
    let (h, root) = with_backups(cx);
    support::git::open_folder(&h, cx, &h.dir);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "scratch");
    let go = shutdown(&h, cx, ShutdownReason::Close);
    let (message, _) = cx.pending_prompt().expect("the save-confirm dialog");
    assert_eq!(
        message,
        "Do you want to save the changes you made to scratch?"
    );
    let id = backup_id(&h, cx);
    assert!(
        BackupStore::new(root.clone()).list(&id).is_empty(),
        "no orphan backup of a window that will not come back"
    );
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!go.get());
    // Quit still backs it up: the app comes back and restores it.
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(go.get());
    assert_eq!(BackupStore::new(root).list(&id), [BackupKey::Untitled(1)]);
}

// I-1: a save that leaves the document dirty keeps its backup.

#[gpui::test]
fn a_save_that_leaves_the_document_dirty_keeps_its_backup_and_rewrites_it(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    let key = BackupKey::File(a.clone());
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert_eq!(store.read(&id, &key).unwrap().1, "xdisk\n");
    // The save starts, and the user types before the write ends.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.files.save", window, cx)
        })
        .unwrap();
    // Step the executor until the write is in flight, then type.
    let in_flight = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().unwrap().save_in_flight()
            })
            .unwrap()
    };
    for _ in 0..200 {
        if in_flight(cx) {
            break;
        }
        cx.executor().tick();
    }
    assert!(in_flight(cx), "the write is under way");
    cx.simulate_input(h.any, "y");
    cx.run_until_parked();
    settle(cx);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xdisk\n");
    assert!(
        store.read(&id, &key).is_some(),
        "the document is still dirty: its backup stays"
    );
    wait(cx, 1000);
    assert_eq!(
        store.read(&id, &key).unwrap().1,
        "xydisk\n",
        "and is rewritten"
    );
    // A save that leaves it clean ends the backup.
    cx.simulate_keystrokes(h.any, "cmd-s");
    settle(cx);
    assert_eq!(store.read(&id, &key), None);
}

// I-2: a backup under a key the document no longer has goes.

#[gpui::test]
fn save_as_from_an_untitled_document_retires_the_untitled_backup(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "draft");
    wait(cx, 1000);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    assert_eq!(store.list(&id), [BackupKey::Untitled(1)]);
    cx.simulate_keystrokes(h.any, "cmd-s");
    let target = h.dir.join("saved.txt");
    let chosen = target.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    settle(cx);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "draft");
    assert!(store.list(&id).is_empty(), "{:?}", store.list(&id));
    wait(cx, 2000);
    assert!(store.list(&id).is_empty(), "no ghost comes back later");
}

#[gpui::test]
fn save_as_to_a_new_path_retires_the_old_paths_backup(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert_eq!(store.list(&id), [BackupKey::File(a.clone())]);
    cx.simulate_keystrokes(h.any, "cmd-shift-s");
    let b = h.dir.join("b.txt");
    let chosen = b.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    settle(cx);
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "xdisk\n");
    assert!(store.list(&id).is_empty(), "{:?}", store.list(&id));
}

#[gpui::test]
fn renaming_a_dirty_file_moves_its_backup_to_the_new_path(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert_eq!(store.list(&id), [BackupKey::File(a.clone())]);
    let c = h.dir.join("c.txt");
    let a_key = a.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    std::fs::rename(&a, &c).unwrap();
    let (from, to) = (a.clone(), c.clone());
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &a_key, &to, &before, window, cx)
        })
        .unwrap();
    settle(cx);
    wait(cx, 1000);
    settle(cx);
    assert_eq!(
        store.list(&id),
        [BackupKey::File(c.clone())],
        "the old path's backup is gone, the new path has the text"
    );
    assert_eq!(store.read(&id, &BackupKey::File(c)).unwrap().1, "xdisk\n");
}

// I-3: a backup that cannot be applied is kept.

fn write_backup(
    root: &Path,
    window: &str,
    key: BackupKey,
    encoding: &str,
    text: &str,
) -> BackupStore {
    let store = BackupStore::new(root.to_path_buf());
    let resource = match &key {
        BackupKey::File(p) => p.to_string_lossy().into_owned(),
        BackupKey::Untitled(n) => format!("untitled:{n}"),
    };
    let meta = nv_workspace::backup::BackupMeta {
        resource,
        encoding: Some(encoding.to_string()),
        ..Default::default()
    };
    store.write(window, &key, &meta, text).unwrap();
    store
}

fn launch_with_backup_id(cx: &mut TestAppContext, id: &str) -> WindowHandle<Workbench> {
    let window = new_window(cx);
    let session = nv_workspace::session::WindowSession {
        backup_id: id.to_string(),
        ..Default::default()
    };
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, false, window, cx)
        })
        .unwrap();
    settle(cx);
    window
}

#[gpui::test]
fn a_backup_of_a_file_that_reads_lossily_still_comes_back_in_the_encoding_it_had(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    // A Latin-1 file the user had reopened as windows-1252 and edited: read as UTF-8 it is
    // lossy and read-only, and the text must still reach the document.
    let a = h.dir.join("latin.txt");
    std::fs::write(&a, b"caf\xE9\n").unwrap();
    write_backup(
        &root,
        "w1",
        BackupKey::File(a.clone()),
        "windows1252",
        "caf\u{E9} edited\n",
    );
    let window = launch_with_backup_id(cx, "w1");
    let shown = dirty_text(window, cx, "latin.txt").expect("the file is open");
    assert_eq!(shown, ("caf\u{E9} edited\n".to_string(), true));
    let (encoding, read_only) = window
        .update(cx, |wb, _, cx| {
            let d = wb
                .documents
                .iter()
                .find(|d| d.file_name() == "latin.txt")
                .unwrap();
            let ro = d.primary_view().read(cx).editor().options.read_only;
            (d.meta.encoding, ro || d.meta.read_only)
        })
        .unwrap();
    assert_eq!(
        encoding, "windows1252",
        "the backup's encoding is the document's"
    );
    assert!(!read_only);
    // And it saves back in that encoding.
    let any: gpui::AnyWindowHandle = window.into();
    cx.simulate_keystrokes(any, "cmd-s");
    settle(cx);
    assert_eq!(std::fs::read(&a).unwrap(), b"caf\xE9 edited\n");
}

#[gpui::test]
fn a_backup_of_a_file_that_cannot_be_read_opens_as_a_new_file_holding_it(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let (h, root) = with_backups(cx);
    let a = h.dir.join("locked.txt");
    std::fs::write(&a, "disk\n").unwrap();
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o000)).unwrap();
    let store = write_backup(&root, "w1", BackupKey::File(a.clone()), "utf8", "unsaved\n");
    let window = launch_with_backup_id(cx, "w1");
    let shown = dirty_text(window, cx, "locked.txt");
    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(shown, Some(("unsaved\n".to_string(), true)));
    assert_eq!(store.list("w1"), [BackupKey::File(a)], "the backup is kept");
}

#[gpui::test]
fn a_backup_that_was_not_brought_back_survives_a_shutdown_with_nothing_dirty(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    // A folder window: a path that is a directory now has nothing to open it as.
    let folder = h.dir.join("proj");
    let gone = folder.join("now_a_dir");
    std::fs::create_dir_all(&gone).unwrap();
    let dir = nv_workspace::backup::folder_dir(&folder.canonicalize().unwrap());
    let kept = write_backup(
        &root,
        &dir,
        BackupKey::File(gone.clone()),
        "utf8",
        "unsaved\n",
    );
    let window = new_window(cx);
    open_folder_in(window, cx, &folder);
    let go = Rc::new(Cell::new(false));
    let g = go.clone();
    window
        .update(cx, |wb, window, cx| {
            wb.confirm_shutdown(ShutdownReason::Quit, window, cx, move |_, _, _| g.set(true))
        })
        .unwrap();
    settle(cx);
    assert!(go.get(), "nothing is dirty");
    assert_eq!(
        kept.list(&dir),
        [BackupKey::File(gone)],
        "the backup that was never restored stays on disk"
    );
}

// R1-7: an empty window follows the bundle (WB 19419540 `workbenchState === EMPTY ? [] :
// unrestoredBackups`): its clean shutdown discards everything it has, a backup that was never
// brought back included, so it does not reopen empty for ever.

#[gpui::test]
fn an_empty_windows_clean_shutdown_discards_every_backup_even_one_not_brought_back(
    cx: &mut TestAppContext,
) {
    let (_h, root) = with_backups(cx);
    let gone = _h.dir.join("now_a_dir");
    std::fs::create_dir_all(&gone).unwrap();
    let kept = write_backup(&root, "w1", BackupKey::File(gone), "utf8", "unsaved\n");
    let window = launch_with_backup_id(cx, "w1");
    let go = Rc::new(Cell::new(false));
    let g = go.clone();
    window
        .update(cx, |wb, window, cx| {
            wb.confirm_shutdown(ShutdownReason::Quit, window, cx, move |_, _, _| g.set(true))
        })
        .unwrap();
    settle(cx);
    assert!(go.get());
    assert!(kept.list("w1").is_empty(), "{:?}", kept.list("w1"));
    assert!(kept.empty_window_ids().is_empty(), "no window to reopen");
}

// P7C-FWA-1: `files.hotExit: off` only selects what a shutdown backs up (WB 19416065). Backups
// are still scheduled (WB 19411162) and restored (WB 19414370), so a crash loses nothing.

/// `files.hotExit: off` in the user's settings, for every window (open now or later).
fn hot_exit_off_everywhere(h: &Harness, cx: &mut TestAppContext) {
    let file = h.dir.join("user-settings.json");
    std::fs::write(&file, r#"{"files.hotExit": "off"}"#).unwrap();
    cx.update(|cx| nv_shell::settings::load_user_settings(cx, file));
    cx.run_until_parked();
}

#[gpui::test]
fn with_hot_exit_off_empty_windows_still_reopen_for_their_backups(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    write_backup(&root, "w1", BackupKey::Untitled(1), "utf8", "scratch");
    hot_exit_off_everywhere(&h, cx);
    assert_eq!(
        cx.update(|cx| nv_shell::hot_exit::empty_window_backups(cx)),
        ["w1"],
        "the window that left the text comes back (getEmptyWindowBackups ignores the setting)"
    );
    let window = launch_with_backup_id(cx, "w1");
    assert_eq!(text_of(window, cx), "scratch", "and restores it");
}

#[gpui::test]
fn with_hot_exit_off_an_edit_is_still_backed_up_and_a_crash_brings_it_back(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    hot_exit_off_everywhere(&h, cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "unsaved ");
    let id = backup_id(&h, cx);
    wait(cx, 1000);
    let store = BackupStore::new(root);
    assert_eq!(
        store.read(&id, &BackupKey::File(a.clone())).map(|b| b.1),
        Some("unsaved disk\n".to_string()),
        "the edit is backed up one second later, hot exit or not"
    );
    // A crash: no shutdown ran. The next launch brings the text back, dirty.
    let window = relaunch(&h, cx);
    assert_eq!(
        dirty_text(window, cx, "a.txt"),
        Some(("unsaved disk\n".to_string(), true))
    );
}

// I-4: shutdown cancels the timers, and the backups of a shutdown stand alone.

#[gpui::test]
fn a_shutdown_cancels_the_backup_timers(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    let key = BackupKey::File(a.clone());
    cx.simulate_input(h.any, "x");
    wait(cx, 900);
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(go.get());
    assert!(store.read(&id, &key).is_some(), "the shutdown backed it up");
    // The timer that was to fire 100 ms later does not: nothing writes beside the
    // shutdown's own backups.
    store.discard(&id, &key);
    wait(cx, 1500);
    assert_eq!(store.read(&id, &key), None, "the timer was cancelled");
}

// I-6: the "taking a bit longer" dialog closes when the backups finish.

#[gpui::test]
fn the_slow_backup_dialog_closes_when_the_backups_finish_and_before_the_next_dialog(
    cx: &mut TestAppContext,
) {
    let (h, _root) = with_backups(cx);
    cx.update(|cx| nv_shell::hot_exit::slow_backups_for_tests(cx, Duration::from_millis(2000)));
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(!go.get());
    wait(cx, 800);
    let open = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| wb.dialog_message_for_test(cx))
            .unwrap()
    };
    assert_eq!(
        open(cx).as_deref(),
        Some("Backing up editors with unsaved changes is taking a bit longer..."),
        "after 800 ms the dialog shows"
    );
    wait(cx, 1300);
    assert!(go.get(), "the backups finished, nothing to ask");
    assert_eq!(open(cx), None, "the dialog is gone");
}

#[gpui::test]
fn the_slow_backup_dialog_is_gone_before_the_failure_dialog(cx: &mut TestAppContext) {
    let blocker = tempfile::NamedTempFile::new().unwrap();
    let root = blocker.path().join("Backups");
    let h = support::setup_with(cx, move |cx| install_backups(cx, root, true));
    cx.update(|cx| nv_shell::hot_exit::slow_backups_for_tests(cx, Duration::from_millis(1500)));
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    wait(cx, 800);
    assert!(h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap());
    wait(cx, 1000);
    assert!(
        !h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap(),
        "closed when the backups failed"
    );
    let (message, _) = cx
        .pending_prompt()
        .expect("the failure dialog is the only one");
    assert!(message.starts_with("The following editors with unsaved changes could not be saved"));
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
    assert!(!go.get());
}

// M-5: one timer per document.

#[gpui::test]
fn a_document_has_one_backup_timer_that_a_save_drops(cx: &mut TestAppContext) {
    let (h, _root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let timer = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().unwrap().backup_timer_for_test()
            })
            .unwrap()
    };
    cx.simulate_input(h.any, "x");
    cx.simulate_input(h.any, "y");
    assert!(timer(cx));
    cx.simulate_keystrokes(h.any, "cmd-s");
    settle(cx);
    assert!(!timer(cx), "dropped by the save");
}

// M-6: auto save goes first on shutdown.

#[gpui::test]
fn on_shutdown_what_auto_save_covers_is_saved_instead_of_backed_up(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    settings(
        &h,
        cx,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 60000 }"#,
    );
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    settle(cx);
    assert!(go.get());
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        std::fs::read_to_string(&a).unwrap(),
        "xdisk\n",
        "saved by auto save"
    );
    let id = backup_id(&h, cx);
    assert!(
        BackupStore::new(root).list(&id).is_empty(),
        "no backup needed"
    );
}

#[gpui::test]
fn on_shutdown_what_auto_save_does_not_cover_is_backed_up(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    // An untitled document has nowhere to be auto saved.
    settings(&h, cx, r#"{ "files.autoSave": "afterDelay" }"#);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "draft");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(go.get());
    let id = backup_id(&h, cx);
    assert_eq!(BackupStore::new(root).list(&id), [BackupKey::Untitled(1)]);
}

// R1-1: a folder is open in one window, and a window's clean shutdown never removes what
// another window of the folder backed up.

fn window_of_folder(
    cx: &mut TestAppContext,
    folder: &Path,
    backup_id: &str,
) -> WindowHandle<Workbench> {
    let window = new_window(cx);
    let session = nv_workspace::session::WindowSession {
        folder: Some(folder.to_path_buf()),
        backup_id: backup_id.to_string(),
        ..Default::default()
    };
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, false, window, cx)
        })
        .unwrap();
    settle(cx);
    window
}

fn shutdown_of(
    window: WindowHandle<Workbench>,
    cx: &mut TestAppContext,
    reason: ShutdownReason,
) -> Rc<Cell<bool>> {
    let go = Rc::new(Cell::new(false));
    let g = go.clone();
    window
        .update(cx, |wb, window, cx| {
            wb.confirm_shutdown(reason, window, cx, move |_, _, _| g.set(true))
        })
        .unwrap();
    settle(cx);
    go
}

#[gpui::test]
fn opening_a_folder_that_another_window_has_focuses_that_window(cx: &mut TestAppContext) {
    // MAIN 910900 `doOpenFolderOrWorkspace` skips a folder an open window shows, and
    // `focusMainOrChildWindow` brings that window forward.
    let (h, _root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    open_folder_in(h.window, cx, &folder);
    let second = new_window(cx);
    open_folder_in(second, cx, &folder);
    let folder_of = |w: WindowHandle<Workbench>, cx: &mut TestAppContext| {
        w.update(cx, |wb, _, _| wb.folder.clone()).unwrap()
    };
    assert_eq!(
        folder_of(second, cx),
        None,
        "no second window on the folder"
    );
    assert!(folder_of(h.window, cx).is_some());
    let active = cx.update(|cx| cx.active_window());
    assert_eq!(
        active.map(|w| w.window_id()),
        Some(h.window.window_id()),
        "the window that has the folder is brought forward"
    );
}

#[gpui::test]
fn a_clean_windows_shutdown_leaves_the_unsaved_text_another_window_of_the_folder_backed_up(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let x = folder.join("x.txt");
    std::fs::write(&x, "disk\n").unwrap();
    // Two windows on one folder (only a launch that does not dedupe can make this).
    let a = window_of_folder(cx, &folder, "a-1");
    let b = window_of_folder(cx, &folder, "b-2");
    b.update(cx, |wb, window, cx| {
        wb.open_paths_or_folder(vec![x.clone()], true, window, cx)
    })
    .unwrap();
    settle(cx);
    cx.simulate_input(b.into(), "unsaved ");
    let dir = b.update(cx, |wb, _, _| wb.backup_id()).unwrap();
    // Quit: B is asked first, backs up; A (clean) goes next.
    assert!(shutdown_of(b, cx, ShutdownReason::Quit).get());
    let store = BackupStore::new(root);
    assert_eq!(store.list(&dir), [BackupKey::File(x.clone())]);
    assert!(shutdown_of(a, cx, ShutdownReason::Quit).get());
    assert_eq!(
        store.list(&dir),
        [BackupKey::File(x)],
        "A's clean shutdown removed B's unsaved text"
    );
}

// R1-2: when the window's backup folder changes, the open editors' backups follow.

#[gpui::test]
fn an_untitled_backed_up_in_an_empty_window_follows_it_into_a_folder(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "scratch");
    let old = backup_id(&h, cx);
    wait(cx, 1000);
    let store = BackupStore::new(root);
    assert_eq!(store.list(&old), [BackupKey::Untitled(1)]);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    open_folder_in(h.window, cx, &folder);
    let new = backup_id(&h, cx);
    assert_ne!(old, new);
    wait(cx, 1000);
    settle(cx);
    assert_eq!(
        store.list(&new),
        [BackupKey::Untitled(1)],
        "moved under the folder"
    );
    assert!(
        store.list(&old).is_empty(),
        "left under the window id: {:?}",
        store.list(&old)
    );
    // The next launch of this window finds it again.
    let window = relaunch(&h, cx);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    assert_eq!(text_of(window, cx), "scratch");
}

#[gpui::test]
fn a_save_right_after_open_folder_leaves_no_backup_in_either_folder(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let old = backup_id(&h, cx);
    wait(cx, 1000);
    let store = BackupStore::new(root);
    assert_eq!(store.list(&old), [BackupKey::File(a.clone())]);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    open_folder_in(h.window, cx, &folder);
    let new = backup_id(&h, cx);
    // Saved before the rewrite under the folder happened.
    cx.simulate_keystrokes(h.any, "cmd-s");
    settle(cx);
    wait(cx, 1500);
    assert!(store.list(&old).is_empty(), "{:?}", store.list(&old));
    assert!(store.list(&new).is_empty(), "{:?}", store.list(&new));
}

/// A backup the window never brought back stays keyed to the workspace it belongs to when the
/// window opens a folder: VS Code reloads into the other workspace, and only
/// `registerWorkspaceBackup`'s `migrateFrom` (a saved untitled workspace, MAIN 492393) moves a
/// backup folder; a folder's never moves.
#[gpui::test]
fn a_backup_not_brought_back_stays_with_the_empty_window_that_opens_a_folder(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let gone = h.dir.join("now_a_dir");
    std::fs::create_dir_all(&gone).unwrap();
    let store = write_backup(
        &root,
        "w1",
        BackupKey::File(gone.clone()),
        "utf8",
        "unsaved\n",
    );
    let window = launch_with_backup_id(cx, "w1");
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    open_folder_in(window, cx, &folder);
    let new = window.update(cx, |wb, _, _| wb.backup_id()).unwrap();
    assert!(store.list(&new).is_empty(), "{:?}", store.list(&new));
    assert_eq!(store.list("w1"), [BackupKey::File(gone.clone())]);
    // A clean shutdown of the folder window leaves it where it is.
    assert!(shutdown_of(window, cx, ShutdownReason::Quit).get());
    assert_eq!(store.list("w1"), [BackupKey::File(gone)]);
}

/// The same for a folder → folder switch: folder A's backup that was not brought back stays
/// under A, and nothing of A shows in B's window.
#[gpui::test]
fn a_backup_not_brought_back_stays_with_its_folder_when_the_window_switches(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let (a, b) = (h.dir.join("a"), h.dir.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let a = a.canonicalize().unwrap();
    let gone = a.join("now_a_dir");
    std::fs::create_dir_all(&gone).unwrap();
    let a_dir = nv_workspace::backup::folder_dir(&a);
    let store = write_backup(
        &root,
        &a_dir,
        BackupKey::File(gone.clone()),
        "utf8",
        "unsaved\n",
    );
    open_folder_in(h.window, cx, &a);
    assert_eq!(store.list(&a_dir), [BackupKey::File(gone.clone())]);
    open_folder_in(h.window, cx, &b);
    wait(cx, 1500);
    settle(cx);
    let b_dir = h.window.update(cx, |wb, _, _| wb.backup_id()).unwrap();
    assert_ne!(b_dir, a_dir);
    assert!(store.list(&b_dir).is_empty(), "{:?}", store.list(&b_dir));
    assert_eq!(store.list(&a_dir), [BackupKey::File(gone)]);
}

// R1-4: stale backups are retired after a shutdown backup, and only by a write under the
// document's current key.

#[gpui::test]
fn a_shutdown_right_after_a_rename_retires_the_old_paths_backup(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert_eq!(store.list(&id), [BackupKey::File(a.clone())]);
    let c = h.dir.join("c.txt");
    let a_key = a.canonicalize().unwrap();
    let before = h
        .window
        .update(cx, |wb, _, _| wb.begin_move_for_test(&a, &a_key))
        .unwrap();
    std::fs::rename(&a, &c).unwrap();
    let (from, to) = (a.clone(), c.clone());
    h.window
        .update(cx, |wb, window, cx| {
            wb.repoint_documents_for_test(&from, &a_key, &to, &before, window, cx)
        })
        .unwrap();
    // The quit comes before the backup timer: the shutdown backup writes the new path.
    assert!(shutdown(&h, cx, ShutdownReason::Quit).get());
    assert_eq!(
        store.list(&id),
        [BackupKey::File(c)],
        "a ghost backup of the old path would reopen as a new file"
    );
}

#[gpui::test]
fn a_write_under_an_old_key_does_not_retire_the_backup_of_an_older_one(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let id = backup_id(&h, cx);
    let store = BackupStore::new(root);
    cx.simulate_input(h.any, "x");
    wait(cx, 1000);
    assert_eq!(store.list(&id), [BackupKey::File(a.clone())]);
    // Renamed twice before any backup of the new paths: a -> c -> d.
    let rename = |from: &Path, to: &Path, cx: &mut TestAppContext| {
        let key = from.canonicalize().unwrap();
        let before = h
            .window
            .update(cx, |wb, _, _| wb.begin_move_for_test(from, &key))
            .unwrap();
        std::fs::rename(from, to).unwrap();
        h.window
            .update(cx, |wb, window, cx| {
                wb.repoint_documents_for_test(from, &key, to, &before, window, cx)
            })
            .unwrap();
    };
    let (c, d) = (h.dir.join("c.txt"), h.dir.join("d.txt"));
    rename(&a, &c, cx);
    rename(&c, &d, cx);
    // A write that began under c ends now: d, the document's key, has no backup yet, so
    // the only backup of the text (a's) must stay.
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.documents[0].id;
            wb.backup_written_for_test(doc, &id, BackupKey::File(c.clone()), cx)
        })
        .unwrap();
    assert_eq!(
        store.list(&id),
        [BackupKey::File(a)],
        "the text had no other backup"
    );
}

// R2-1: Open Folder never applies a restored backup over an open document that was edited.

#[gpui::test]
fn open_folder_keeps_the_newer_text_of_an_edited_document_and_its_newer_backup(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let f = folder.join("f.txt");
    std::fs::write(&f, "disk\n").unwrap();
    // An earlier session left an unrestored backup of f in the folder's backup folder.
    let dir = nv_workspace::backup::folder_dir(&folder.canonicalize().unwrap());
    let store = write_backup(
        &root,
        &dir,
        BackupKey::File(f.canonicalize().unwrap()),
        "utf8",
        "old backup\n",
    );
    // In an empty window f is opened and edited: that text is newer.
    h.open(cx, &f);
    cx.simulate_input(h.any, "newer ");
    let own = backup_id(&h, cx);
    open_folder_in(h.window, cx, &folder);
    assert_eq!(
        dirty_text(h.window, cx, "f.txt"),
        Some(("newer disk\n".to_string(), true)),
        "the open document's newer text was replaced by the old backup"
    );
    wait(cx, 1000);
    settle(cx);
    let key = BackupKey::File(f.canonicalize().unwrap());
    assert_eq!(
        store.read(&dir, &key).map(|b| b.1),
        Some("newer disk\n".to_string()),
        "the newer text is backed up under the folder"
    );
    assert!(
        store.list(&own).is_empty(),
        "left in the window's own folder: {:?}",
        store.list(&own)
    );
    // Quit and relaunch: the newer text comes back.
    assert!(shutdown(&h, cx, ShutdownReason::Quit).get());
    let window = relaunch(&h, cx);
    assert_eq!(
        dirty_text(window, cx, "f.txt"),
        Some(("newer disk\n".to_string(), true))
    );
}

// R2-2 (a): a folder window restored from the session also finds the backups its window id
// still holds (a crash between Open Folder and the rewrite).

#[gpui::test]
fn a_session_window_with_a_folder_recovers_text_left_under_its_window_id(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let f = folder.join("f.txt");
    std::fs::write(&f, "disk\n").unwrap();
    write_backup(
        &root,
        "w1",
        BackupKey::File(f.canonicalize().unwrap()),
        "utf8",
        "typed before the crash\n",
    );
    let window = window_of_folder(cx, &folder, "w1");
    window
        .update(cx, |wb, window, cx| {
            wb.open_paths_or_folder(vec![f.clone()], true, window, cx)
        })
        .unwrap();
    settle(cx);
    assert_eq!(
        dirty_text(window, cx, "f.txt"),
        Some(("typed before the crash\n".to_string(), true))
    );
}

// R3-2: a crash after Open Folder in the R2-1 situation (the folder already held an older
// backup of the file) and before the rewrite: the relaunch brings back the newer text, which
// was left under the window id.

/// Sets when every backup in `dir` (a folder under `root`) was written, `secs` seconds ago.
fn backups_written_ago(root: &Path, dir: &str, secs: u64) {
    let when = std::time::SystemTime::now() - Duration::from_secs(secs);
    for entry in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
        let file = std::fs::File::options()
            .write(true)
            .open(entry.path())
            .unwrap();
        file.set_modified(when).unwrap();
    }
}

#[gpui::test]
fn after_a_crash_the_newer_text_under_the_window_id_wins_over_the_folders_older_backup(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let f = folder.join("f.txt");
    std::fs::write(&f, "disk\n").unwrap();
    let key = BackupKey::File(f.canonicalize().unwrap());
    let dir = nv_workspace::backup::folder_dir(&folder.canonicalize().unwrap());
    let store = write_backup(&root, &dir, key.clone(), "utf8", "old backup\n");
    backups_written_ago(&root, &dir, 60);
    write_backup(&root, "w1", key.clone(), "utf8", "newer text\n");
    let window = window_of_folder(cx, &folder, "w1");
    window
        .update(cx, |wb, window, cx| {
            wb.open_paths_or_folder(vec![f.clone()], true, window, cx)
        })
        .unwrap();
    settle(cx);
    assert_eq!(
        dirty_text(window, cx, "f.txt"),
        Some(("newer text\n".to_string(), true)),
        "the folder's older backup came back instead of the newer text"
    );
    assert!(
        store.list("w1").is_empty(),
        "nothing is left under the window id"
    );
}

#[gpui::test]
fn after_a_crash_an_older_text_under_the_window_id_gives_way_to_the_folders_newer_backup(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let f = folder.join("f.txt");
    std::fs::write(&f, "disk\n").unwrap();
    let key = BackupKey::File(f.canonicalize().unwrap());
    let dir = nv_workspace::backup::folder_dir(&folder.canonicalize().unwrap());
    let store = write_backup(&root, "w1", key.clone(), "utf8", "old text\n");
    backups_written_ago(&root, "w1", 60);
    write_backup(&root, &dir, key.clone(), "utf8", "newer backup\n");
    let window = window_of_folder(cx, &folder, "w1");
    window
        .update(cx, |wb, window, cx| {
            wb.open_paths_or_folder(vec![f.clone()], true, window, cx)
        })
        .unwrap();
    settle(cx);
    assert_eq!(
        dirty_text(window, cx, "f.txt"),
        Some(("newer backup\n".to_string(), true))
    );
    assert!(
        store.list("w1").is_empty(),
        "an older copy stays under the window id, where no window reads it"
    );
}

// R3-2, untitled: an untitled number names a document, not a version of one. Two backups of
// "Untitled-1" (one carried into the folder, one the folder kept from an earlier session) are
// two texts, and both come back.

fn texts(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<String> {
    let mut all: Vec<String> = window
        .update(cx, |wb, _, cx| {
            wb.documents
                .iter()
                .map(|d| d.primary_view().read(cx).editor().text())
                .collect()
        })
        .unwrap();
    all.sort();
    all
}

#[gpui::test]
fn an_untitled_buffer_carried_into_a_folder_with_its_own_untitled_backup_keeps_both(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let dir = nv_workspace::backup::folder_dir(&folder.canonicalize().unwrap());
    let store = write_backup(&root, &dir, BackupKey::Untitled(1), "utf8", "from before");
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "typed now");
    open_folder_in(h.window, cx, &folder);
    wait(cx, 1000);
    settle(cx);
    assert_eq!(texts(h.window, cx), ["from before", "typed now"]);
    let mut kept: Vec<String> = store
        .list(&dir)
        .iter()
        .filter_map(|k| store.read(&dir, k).map(|b| b.1))
        .collect();
    kept.sort();
    assert_eq!(
        kept,
        ["from before", "typed now"],
        "a backup was overwritten"
    );
}

#[gpui::test]
fn after_a_crash_an_untitled_left_under_the_window_id_and_the_folders_own_both_come_back(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let dir = nv_workspace::backup::folder_dir(&folder.canonicalize().unwrap());
    let store = write_backup(&root, &dir, BackupKey::Untitled(1), "utf8", "the folder's");
    backups_written_ago(&root, &dir, 60);
    write_backup(&root, "w1", BackupKey::Untitled(1), "utf8", "the window's");
    let window = window_of_folder(cx, &folder, "w1");
    settle(cx);
    assert_eq!(texts(window, cx), ["the folder's", "the window's"]);
    assert!(
        store.list("w1").is_empty(),
        "nothing is left under the window id"
    );
}

// R2-2 (b): a write that ended after the folder changed is a stale backup of the document.

#[gpui::test]
fn a_write_that_lands_in_the_old_folder_after_open_folder_goes_with_the_stale_ones(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let old = backup_id(&h, cx);
    let key = BackupKey::File(a.clone());
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    open_folder_in(h.window, cx, &folder);
    // A timer write that began before the switch ends now, in the old folder.
    let store = write_backup(&root, &old, key.clone(), "utf8", "xdisk\n");
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.documents[0].id;
            wb.backup_written_for_test(doc, &old, key.clone(), cx)
        })
        .unwrap();
    wait(cx, 1000);
    settle(cx);
    assert!(
        store.list(&old).is_empty(),
        "left in the old folder: {:?}",
        store.list(&old)
    );
    assert_eq!(
        store.read(&backup_id(&h, cx), &key).map(|b| b.1),
        Some("xdisk\n".to_string())
    );
}

// R2-4: a folder with files, when another window has the folder, goes to that window.

#[gpui::test]
fn a_folder_with_files_dropped_on_another_window_opens_the_files_in_the_folders_window(
    cx: &mut TestAppContext,
) {
    let (h, _root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let f = folder.join("f.txt");
    std::fs::write(&f, "disk\n").unwrap();
    open_folder_in(h.window, cx, &folder);
    let second = new_window(cx);
    second
        .update(cx, |wb, window, cx| {
            wb.open_paths_or_folder(vec![folder.clone(), f.clone()], true, window, cx)
        })
        .unwrap();
    settle(cx);
    assert!(
        dirty_text(h.window, cx, "f.txt").is_some(),
        "the folder's window opened the file"
    );
    assert!(
        dirty_text(second, cx, "f.txt").is_none(),
        "the file opened in the window that was asked"
    );
}

// P7C-FWA-2 (I2): a restored backup opens the way the bundle's `restoreBackups` resolves it
// (WB 19414370: `openEditors(…, {pinned: true, preserveFocus: true, inactive: true})`, no
// `validateTrust`): no trust prompt, no recents entry, not activated, no window routing. An
// empty window keeps at its clean shutdown a backup whose text never reached a document.

/// A folder outside every trusted one, kept for the test.
fn untrusted_dir() -> PathBuf {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    KEEP.with(|k| k.borrow_mut().push(dir));
    path
}

#[gpui::test]
fn a_restored_backup_outside_the_trusted_folders_opens_inactive_with_no_prompt_and_no_recents(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    let notes = untrusted_dir().join("notes.txt");
    std::fs::write(&notes, "disk\n").unwrap();
    let session = h
        .window
        .update(cx, |wb, window, cx| capture_window(wb, window, cx))
        .unwrap();
    write_backup(
        &root,
        &session.backup_id,
        BackupKey::File(notes.clone()),
        "utf8",
        "unsaved\n",
    );
    let window = new_window(cx);
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, true, window, cx)
        })
        .unwrap();
    settle(cx);
    assert!(
        !window.update(cx, |wb, _, _| wb.dialog_open()).unwrap(),
        "a restored backup is never asked about"
    );
    assert_eq!(
        dirty_text(window, cx, "notes.txt"),
        Some(("unsaved\n".to_string(), true)),
        "the text is back, dirty"
    );
    let active = window
        .update(cx, |wb, _, _| wb.active_document().map(|d| d.file_name()))
        .unwrap();
    assert_eq!(
        active.as_deref(),
        Some("a.txt"),
        "the session's active editor stays active"
    );
    let recents = cx.update(|cx| nv_shell::folder::storage(cx).unwrap().recent_files.clone());
    assert!(!recents.contains(&notes), "{recents:?}");
}

#[gpui::test]
fn an_empty_window_keeps_a_backup_whose_text_never_reached_a_document_at_a_clean_shutdown(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let notes = h.file("notes.txt", "disk\n");
    let store = write_backup(
        &root,
        "w1",
        BackupKey::File(notes.clone()),
        "utf8",
        "unsaved\n",
    );
    let window = new_window(cx);
    let session = nv_workspace::session::WindowSession {
        backup_id: "w1".to_string(),
        ..Default::default()
    };
    // The restored tab is closed before its file has loaded: the text never reached it.
    window
        .update(cx, |wb, window, cx| {
            wb.restore_session(session, false, window, cx);
            assert_eq!(wb.documents.len(), 1, "the restored file has a tab");
            wb.run_command("workbench.action.closeActiveEditor", window, cx);
        })
        .unwrap();
    settle(cx);
    assert!(
        window
            .update(cx, |wb, _, _| wb.documents.is_empty())
            .unwrap()
    );
    assert!(
        shutdown_of(window, cx, ShutdownReason::Quit).get(),
        "nothing dirty"
    );
    assert_eq!(
        store.list("w1"),
        [BackupKey::File(notes)],
        "the only copy of the unsaved text was deleted"
    );
}

// P7C-FWA-4 (I4): a quit started by the OS (Dock > Quit, logout, restart) reaches only gpui's
// quit observers, not `confirm_shutdown`: the observer writes every dirty document's backup
// there and then, timer or not.

fn untitled_with(window: WindowHandle<Workbench>, cx: &mut TestAppContext, text: &str) {
    window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.files.newUntitledFile", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_input(window.into(), text);
}

fn an_os_quit_backs_up_now(cx: &mut TestAppContext, hot_exit_off: bool) {
    let (h, root) = with_backups(cx);
    if hot_exit_off {
        hot_exit_off_everywhere(&h, cx);
    }
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "unsaved ");
    untitled_with(h.window, cx, "scratch");
    let other = new_window(cx);
    untitled_with(other, cx, "other");
    // The edits' backup timers have not fired.
    wait(cx, 500);
    let (id, other_id) = (
        backup_id(&h, cx),
        other.update(cx, |wb, _, _| wb.backup_id()).unwrap(),
    );
    let store = BackupStore::new(root);
    assert!(store.list(&id).is_empty() && store.list(&other_id).is_empty());
    cx.update(nv_shell::hot_exit::on_app_quit);
    // Written before the observer returned: the process ends right after it.
    assert_eq!(
        store.read(&id, &BackupKey::File(a.clone())).map(|b| b.1),
        Some("unsaved disk\n".to_string())
    );
    assert_eq!(
        store.read(&id, &BackupKey::Untitled(1)).map(|b| b.1),
        Some("scratch".to_string())
    );
    assert_eq!(
        store.read(&other_id, &BackupKey::Untitled(1)).map(|b| b.1),
        Some("other".to_string())
    );
    // The timers that were pending write nothing more.
    store.discard(&id, &BackupKey::File(a));
    wait(cx, 1500);
    assert_eq!(store.list(&id), [BackupKey::Untitled(1)]);
}

#[gpui::test]
fn an_os_quit_backs_up_every_dirty_document_of_every_window_at_once(cx: &mut TestAppContext) {
    an_os_quit_backs_up_now(cx, false);
}

/// With hot exit off the Quit command asks; an OS quit cannot, so the text is kept rather than
/// lost (it comes back dirty, as after a crash).
#[gpui::test]
fn an_os_quit_with_hot_exit_off_still_keeps_the_unsaved_text(cx: &mut TestAppContext) {
    an_os_quit_backs_up_now(cx, true);
}

// P7C-FWA-5 (M2): a window opened from the saved session never takes the backup id of a live
// window (the session's `last_active` can still name a window that has switched folders).

#[gpui::test]
fn a_window_opened_from_the_session_never_shares_a_live_windows_backup_id(cx: &mut TestAppContext) {
    let (h, _root) = with_backups(cx);
    let window_id = |w: WindowHandle<Workbench>, cx: &mut TestAppContext| {
        w.update(cx, |wb, window, cx| {
            capture_window(wb, window, cx).backup_id
        })
        .unwrap()
    };
    let live = window_id(h.window, cx);
    let folder = h.dir.join("proj_a");
    std::fs::create_dir_all(&folder).unwrap();
    let plan = nv_workspace::session::WindowPlan {
        session: Some(nv_workspace::session::WindowSession {
            folder: Some(folder),
            backup_id: live.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let opened = cx
        .update(|cx| nv_shell::window::open_workbench_window(cx, plan, None))
        .expect("a window");
    settle(cx);
    let id = window_id(opened, cx);
    assert_ne!(id, live, "two live windows share one backup id");
    assert!(!id.is_empty());
    assert_eq!(
        window_id(h.window, cx),
        live,
        "the live window keeps its own"
    );
}

// P7C-FWA-6 (R1-6): the backups of a folder that no longer exists open in an empty window at
// the next launch (MAIN 493494 `validateFolders` → `convertToEmptyWindowBackup`).

#[gpui::test]
fn the_unsaved_text_of_a_folder_that_is_gone_opens_in_an_empty_window_at_the_next_launch(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let folder = h.dir.join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let x = folder.join("x.txt");
    std::fs::write(&x, "disk\n").unwrap();
    open_folder_in(h.window, cx, &folder);
    h.open(cx, &x);
    cx.simulate_input(h.any, "unsaved ");
    assert!(shutdown(&h, cx, ShutdownReason::Quit).get());
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    // The project folder is renamed before the next launch.
    std::fs::rename(&folder, h.dir.join("proj-renamed")).unwrap();
    cx.update(|cx| nv_shell::hot_exit::prune_backups(cx));
    let ids = cx.update(|cx| nv_shell::hot_exit::empty_window_backups(cx));
    let [id] = &ids[..] else {
        panic!(
            "the text waits under the gone folder's hash: {:?}",
            BackupStore::new(root).list(&nv_workspace::backup::folder_dir(&folder))
        )
    };
    let window = launch_with_backup_id(cx, id);
    assert_eq!(
        dirty_text(window, cx, "x.txt"),
        Some(("unsaved disk\n".to_string(), true))
    );
}

// P7C-FWA-7 (M3): a window that leaves a folder and comes back to it restores the folder's
// backups again (in VS Code a folder switch reloads the window, and `restoreBackups` runs).

#[gpui::test]
fn coming_back_to_a_folder_brings_back_what_could_not_be_restored_the_first_time(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let (a, b) = (h.dir.join("proj_a"), h.dir.join("proj_b"));
    std::fs::create_dir_all(&b).unwrap();
    // A backup of a path that is a folder at the first restore: nothing to open it as.
    let notes = a.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    write_backup(
        &root,
        &nv_workspace::backup::folder_dir(&a),
        BackupKey::File(notes.clone()),
        "utf8",
        "unsaved\n",
    );
    open_folder_in(h.window, cx, &a);
    assert_eq!(dirty_text(h.window, cx, "notes"), None);
    open_folder_in(h.window, cx, &b);
    // Now it is a file again, and the window comes back to A.
    std::fs::remove_dir(&notes).unwrap();
    std::fs::write(&notes, "disk\n").unwrap();
    open_folder_in(h.window, cx, &a);
    assert_eq!(
        dirty_text(h.window, cx, "notes"),
        Some(("unsaved\n".to_string(), true)),
        "A's backups were not restored again"
    );
}

// P7C-FWB-3 (N1): coming back to a folder before the moved document's backup is written
// brings back nothing this window already has open.

#[gpui::test]
fn coming_back_to_a_folder_within_the_backup_delay_opens_no_second_copy_of_an_untitled(
    cx: &mut TestAppContext,
) {
    let (h, root) = with_backups(cx);
    let (a, b) = (h.dir.join("proj_a"), h.dir.join("proj_b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    open_folder_in(h.window, cx, &a);
    untitled_with(h.window, cx, "typed in A");
    wait(cx, 1000);
    settle(cx);
    let dir_a = nv_workspace::backup::folder_dir(&a.canonicalize().unwrap());
    let store = BackupStore::new(root);
    assert_eq!(store.list(&dir_a), [BackupKey::Untitled(1)]);

    // A → B → A, all inside the one second before the backup under B is written.
    open_folder_in(h.window, cx, &b);
    open_folder_in(h.window, cx, &a);
    assert_eq!(texts(h.window, cx), ["typed in A"], "a second copy opened");

    wait(cx, 1000);
    settle(cx);
    assert_eq!(texts(h.window, cx), ["typed in A"]);
    let kept: Vec<String> = store
        .list(&dir_a)
        .iter()
        .filter_map(|k| store.read(&dir_a, k).map(|b| b.1))
        .collect();
    assert_eq!(kept, ["typed in A"]);
}

// Typing after confirm_shutdown_now took its snapshot must not be lost when the shutdown
// backup finishes and the window closes.

#[gpui::test]
fn text_typed_during_a_shutdown_backup_is_not_lost_when_the_window_closes(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    cx.update(|cx| nv_shell::hot_exit::slow_backups_for_tests(cx, Duration::from_millis(600)));
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(!go.get(), "the slow backup is still pending");

    // The snapshot is "xdisk\n"; type "y" while its backup write is still pending, then
    // let the shutdown write finish before the new edit's own 1 s backup timer.
    cx.simulate_input(h.any, "y");
    wait(cx, 700);

    if !go.get() && cx.has_pending_prompt() {
        cx.simulate_prompt_answer("Save");
        settle(cx);
    }
    let store = BackupStore::new(root);
    let id = backup_id(&h, cx);
    let key = BackupKey::File(a.clone());
    let saved = std::fs::read_to_string(&a).unwrap();
    let backed = store.read(&id, &key).map(|(_, text)| text);
    assert!(go.get(), "shutdown proceeded after the newer text was kept");
    assert!(
        saved == "xydisk\n" || backed.as_deref() == Some("xydisk\n"),
        "every keystroke survived: saved={saved:?} backup={backed:?}"
    );
}

/// A document that was clean when the shutdown began is looked at again too.
#[gpui::test]
fn text_typed_into_a_clean_document_during_a_shutdown_backup_is_not_lost(cx: &mut TestAppContext) {
    let (h, root) = with_backups(cx);
    cx.update(|cx| nv_shell::hot_exit::slow_backups_for_tests(cx, Duration::from_millis(600)));
    let a = h.file("a.txt", "a\n");
    let b = h.file("b.txt", "b\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    h.open(cx, &b);
    let go = shutdown(&h, cx, ShutdownReason::Quit);
    assert!(!go.get(), "the slow backup is still pending");
    cx.simulate_input(h.any, "y");
    wait(cx, 700);
    if !go.get() && cx.has_pending_prompt() {
        cx.simulate_prompt_answer("Save");
        settle(cx);
    }
    let store = BackupStore::new(root);
    let backed = store
        .read(&backup_id(&h, cx), &BackupKey::File(b.clone()))
        .map(|(_, text)| text);
    let saved = std::fs::read_to_string(&b).unwrap();
    assert!(go.get(), "the shutdown went on");
    assert!(
        saved == "yb\n" || backed.as_deref() == Some("yb\n"),
        "saved={saved:?} backup={backed:?}"
    );
}
