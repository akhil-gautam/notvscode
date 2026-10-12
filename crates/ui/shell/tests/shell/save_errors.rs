//! Save errors with their Overwrite / Retry / Save As / Revert buttons, Revert File, Toggle
//! Auto Save, `files.saveConflictResolution` and the two auto save filters.
use crate::support;

use gpui::TestAppContext;
use nv_shell::save_errors::{SaveFailure, classify, save_error_actions, save_error_message};
use nv_workspace::notifications::NotificationId;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use support::fake::{set_text, setup as fake_setup, until};
use support::git::open_folder;
use support::{Harness, setup};

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let json = json.to_string();
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(&json)).unwrap())
        .unwrap();
}

fn user_file(h: &Harness, cx: &mut TestAppContext, text: &str) -> PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// (id, text, button labels) of every notification showing.
fn toasts(h: &Harness, cx: &mut TestAppContext) -> Vec<(NotificationId, String, Vec<String>)> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| {
                    (
                        n.id(),
                        n.text().to_string(),
                        n.actions()
                            .primary
                            .iter()
                            .map(|a| a.label.clone())
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap()
}

fn press(h: &Harness, cx: &mut TestAppContext, id: NotificationId, index: usize) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(id, index, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn save(h: &Harness, cx: &mut TestAppContext) {
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[gpui::test]
fn toggle_auto_save_flips_between_off_and_after_delay_and_writes_the_user_file(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = user_file(&h, cx, "{\n}");
    let auto = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                format!("{:?}", wb.settings.settings().files.auto_save)
            })
            .unwrap()
    };
    assert_eq!(auto(&h, cx), "Off");
    run(&h, cx, "workbench.action.toggleAutoSave");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains(r#""files.autoSave": "afterDelay""#)
    );
    assert_eq!(auto(&h, cx), "AfterDelay");
    // onFocusChange turns it off, even when a workspace value would say otherwise.
    std::fs::write(&path, r#"{ "files.autoSave": "onFocusChange" }"#).unwrap();
    cx.update(nv_shell::settings::reload_user_settings);
    cx.run_until_parked();
    run(&h, cx, "workbench.action.toggleAutoSave");
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains(r#""files.autoSave": "off""#)
    );
    assert_eq!(auto(&h, cx), "Off");
}

/// P7C-FWC-I6: Toggle Auto Save never writes under a settings.json with unsaved changes. It is
/// refused with error 9 (nls 26076) and the buttons "Save and Retry" (nls 26115) and "Open
/// Settings" (WB 18939000, `onConfigurationFileDirtyError`); Save and Retry saves the document,
/// then writes.
#[gpui::test]
fn toggle_auto_save_with_a_dirty_settings_file_is_refused_with_save_and_retry(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = user_file(&h, cx, "{\n}\n");
    h.open(cx, &path);
    cx.simulate_input(h.any, "// unsaved\n");
    assert!(h.edited(cx));
    run(&h, cx, "workbench.action.toggleAutoSave");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n}\n");
    let shown = toasts(&h, cx);
    let (id, _, buttons) = shown
        .iter()
        .find(|(_, text, _)| {
            text == "Unable to write into user settings because the file has unsaved changes. Please save the user settings file first and then try again."
        })
        .cloned()
        .unwrap_or_else(|| panic!("no error 9 notification: {shown:?}"));
    assert_eq!(buttons, ["Save and Retry", "Open Settings"]);
    press(&h, cx, id, 0);
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.starts_with("// unsaved\n") && after.contains(r#""files.autoSave": "afterDelay""#),
        "{after}"
    );
    assert!(!h.edited(cx), "the document holds what was written");
}

/// FWC-m1: the dirty check covers every window of the process. settings.json with unsaved
/// changes in window B refuses Toggle Auto Save in window A with error 9.
#[gpui::test]
fn toggle_auto_save_is_refused_while_another_window_has_settings_json_dirty(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = user_file(&h, cx, "{\n}\n");
    let b = cx
        .update(|cx| nv_shell::window::open_new_window(cx, None))
        .unwrap();
    cx.run_until_parked();
    let p = path.clone();
    b.update(cx, |wb, window, cx| wb.open_path(p, window, cx))
        .unwrap();
    cx.run_until_parked();
    b.update(cx, |wb, _, cx| {
        let view = wb.active_view().unwrap();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                ed.apply_edits(&[nv_text::TextEdit {
                    range: 0..0,
                    new_text: "// unsaved\n".into(),
                }])
                .unwrap()
            })
        });
    })
    .unwrap();
    cx.run_until_parked();
    run(&h, cx, "workbench.action.toggleAutoSave");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n}\n");
    let shown = toasts(&h, cx);
    assert!(
        shown.iter().any(|(_, text, buttons)| text
            == "Unable to write into user settings because the file has unsaved changes. Please save the user settings file first and then try again."
            && buttons == &["Save and Retry", "Open Settings"]),
        "{shown:?}"
    );
}

#[gpui::test]
fn revert_file_discards_edits_and_reloads_disk_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    assert!(h.edited(cx));
    run(&h, cx, "workbench.action.files.revert");
    until(cx, "the revert", |cx| !h.edited(cx));
    assert_eq!(h.text(cx), "disk\n");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "disk\n");
}

/// VS Code's command filters untitled editors out (`!hasCapability(Untitled)`): reverting
/// one does nothing. (The plan said "clears to empty"; the bundle, `workbench.action.files.revert`
/// handler at WB offset 9426153, decides.)
#[gpui::test]
fn revert_on_an_untitled_document_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.files.newUntitledFile");
    cx.simulate_input(h.any, "scratch");
    run(&h, cx, "workbench.action.files.revert");
    assert_eq!(h.text(cx), "scratch");
}

#[gpui::test]
fn revert_failure_reports_the_bundle_text(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    std::fs::remove_file(&a).unwrap();
    run(&h, cx, "workbench.action.files.revert");
    until(cx, "the failure", |cx| {
        toasts(&h, cx)
            .iter()
            .any(|(_, t, _)| t.starts_with("Failed to revert 'a.txt': "))
    });
    assert_eq!(h.text(cx), "my disk\n", "the buffer stays");
}

/// The palette lists Revert File whatever the editor holds: the bundle's palette `when` is
/// `!isAuxiliaryWindow`-like (`KF({id:F4e,...},Uo.negate())`), not a dirty check (the plan said dirty).
#[gpui::test]
fn revert_file_is_listed_in_the_palette(cx: &mut TestAppContext) {
    use nv_shell::{quick_input::QuickKind, quick_open::AccessRow};
    let h = setup(cx);
    let a = h.file("a.txt", "disk\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let ids: Vec<String> = h
        .window
        .update(cx, |wb, _, _| {
            let q = wb.quick.as_ref().expect("the palette");
            let QuickKind::Access(a) = &q.kind else {
                panic!()
            };
            a.rows
                .iter()
                .filter_map(|r| match r {
                    AccessRow::Command(id) => Some(id.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap();
    for id in [
        "workbench.action.files.revert",
        "workbench.action.toggleAutoSave",
    ] {
        assert!(ids.iter().any(|i| i == id), "{id} is listed");
    }
}

#[gpui::test]
fn a_read_only_file_save_shows_the_overwrite_message_and_actions(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "x\n");
    mode(&a, 0o444);
    h.open(cx, &a);
    cx.simulate_input(h.any, "y");
    save(&h, cx);
    let shown = toasts(&h, cx);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].1,
        "Failed to save 'a.txt': File is read-only. Select 'Overwrite' to attempt to make it writeable."
    );
    assert_eq!(shown[0].2, ["Overwrite", "Save As...", "Revert"]);
    press(&h, cx, shown[0].0, 0);
    until(cx, "the overwrite", |_| {
        std::fs::read_to_string(&a).unwrap() == "yx\n"
    });
    assert!(toasts(&h, cx).is_empty(), "the notification went");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn a_failed_write_shows_retry_and_retry_succeeds_after_the_cause_is_fixed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let dir = h.dir.join("d");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.txt");
    std::fs::write(&a, "x\n").unwrap();
    h.open(cx, &a);
    cx.simulate_input(h.any, "y");
    std::fs::remove_dir_all(&dir).unwrap();
    save(&h, cx);
    let shown = toasts(&h, cx);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(
        shown[0].1.starts_with("Failed to save 'a.txt': "),
        "{}",
        shown[0].1
    );
    assert_eq!(shown[0].2, ["Retry", "Save As...", "Revert"]);
    std::fs::create_dir_all(&dir).unwrap();
    press(&h, cx, shown[0].0, 0);
    until(cx, "the retry", |_| a.exists());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "yx\n");
    assert!(toasts(&h, cx).is_empty());
}

#[gpui::test]
fn the_error_notification_is_replaced_per_file_and_closed_on_save_or_revert(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let dir = h.dir.join("d");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.txt");
    std::fs::write(&a, "x\n").unwrap();
    h.open(cx, &a);
    cx.simulate_input(h.any, "y");
    std::fs::remove_dir_all(&dir).unwrap();
    save(&h, cx);
    save(&h, cx);
    assert_eq!(toasts(&h, cx).len(), 1, "one per file");
    // A revert (the file is gone, so it fails and says so) clears the save error first.
    run(&h, cx, "workbench.action.files.revert");
    until(cx, "the revert text", |cx| {
        toasts(&h, cx)
            .iter()
            .all(|(_, t, _)| t.starts_with("Failed to revert"))
    });
    std::fs::create_dir_all(&dir).unwrap();
    save(&h, cx);
    until(cx, "the save", |_| {
        std::fs::read_to_string(&a).unwrap() == "yx\n"
    });
    assert!(
        toasts(&h, cx)
            .iter()
            .all(|(_, t, _)| !t.starts_with("Failed to save")),
        "a save closes its error"
    );
}

#[test]
fn permission_denied_uses_the_generic_message_and_no_admin_action() {
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert_eq!(classify(&denied), SaveFailure::PermissionDenied);
    assert_eq!(
        save_error_message("a.txt", &classify(&denied)),
        "Failed to save 'a.txt': Permission denied"
    );
    assert_eq!(
        save_error_actions(&classify(&denied)),
        ["Retry", "Save As...", "Revert"]
    );
    let ro = std::io::Error::from(std::io::ErrorKind::ReadOnlyFilesystem);
    assert_eq!(classify(&ro), SaveFailure::ReadOnly);
    assert_eq!(
        save_error_actions(&SaveFailure::ReadOnly),
        ["Overwrite", "Save As...", "Revert"]
    );
    let other = std::io::Error::other("disk on fire");
    assert_eq!(
        save_error_message("b", &classify(&other)),
        "Failed to save 'b': disk on fire"
    );
}

/// A save that no retry changes names the reason once (the file is already in the message's
/// own words) and offers no Retry.
#[gpui::test]
fn a_refused_save_does_not_repeat_the_path_and_offers_no_retry(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.dir.join("latin.txt");
    std::fs::write(&a, b"caf\xE9\n").unwrap();
    h.open(cx, &a);
    // Read as UTF-8 it is lossy, so the document is read-only and its save refused.
    save(&h, cx);
    let shown = toasts(&h, cx);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(
        shown[0].1,
        "Failed to save 'latin.txt': not saved, the file is not valid in its encoding and is open read-only"
    );
    assert_eq!(
        shown[0].2,
        ["Save As...", "Revert"],
        "Retry could not succeed"
    );
    assert_eq!(
        save_error_actions(&SaveFailure::Refused("x".into())),
        ["Save As...", "Revert"]
    );
}

/// Save with Encoding to an encoding that cannot hold the text is refused, and the document
/// goes back to its encoding: it is not left dirty with every later save failing.
#[gpui::test]
fn a_refused_save_with_encoding_gives_the_encoding_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "plain\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "\u{65E5}");
    h.window
        .update(cx, |wb, window, cx| {
            let doc = wb.active_document().unwrap().id;
            wb.save_with_encoding(doc, "windows1252", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let shown = toasts(&h, cx);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(
        shown[0]
            .1
            .starts_with("Failed to save 'a.txt': not saved, "),
        "{}",
        shown[0].1
    );
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "plain\n");
    let (encoding, dirty) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap();
            (d.meta.encoding, d.is_dirty(cx))
        })
        .unwrap();
    assert_eq!(encoding, "utf8", "the encoding is given back");
    assert!(dirty, "the typed character is still unsaved");
    // The next save works in the document's own encoding.
    save(&h, cx);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "\u{65E5}plain\n");
}

#[gpui::test]
fn overwrite_file_on_disk_resolution_skips_the_conflict_dialog(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "mine\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "my ");
    settings(
        &h,
        cx,
        r#"{ "files.saveConflictResolution": "overwriteFileOnDisk" }"#,
    );
    // The file changes behind the editor's back (a later mtime).
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&a, "theirs, changed outside\n").unwrap();
    save(&h, cx);
    until(cx, "the save", |_| {
        std::fs::read_to_string(&a).unwrap() == "my mine\n"
    });
    assert!(!cx.has_pending_prompt(), "no conflict dialog");
    assert!(!h.edited(cx));
}

#[gpui::test]
fn auto_save_workspace_files_only_skips_files_outside_the_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let proj = h.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let inside = proj.join("in.txt");
    let outside = h.file("out.txt", "o\n");
    std::fs::write(&inside, "i\n").unwrap();
    open_folder(&h, cx, &proj);
    settings(
        &h,
        cx,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 100,
             "files.autoSaveWorkspaceFilesOnly": true }"#,
    );
    let wait = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    };
    h.open(cx, &outside);
    cx.simulate_input(h.any, "x");
    wait(cx);
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "o\n",
        "outside: not saved"
    );
    h.open(cx, &inside);
    cx.simulate_input(h.any, "x");
    wait(cx);
    until(cx, "the inside save", |_| {
        std::fs::read_to_string(&inside).unwrap() != "i\n"
    });
    assert_eq!(std::fs::read_to_string(&inside).unwrap(), "xi\n");
}

#[gpui::test]
fn auto_save_when_no_errors_waits_for_clean_markers(cx: &mut TestAppContext) {
    let h = fake_setup(cx, &[]);
    let p = h.file("a.rs", "ok\n");
    h.open(cx, &p);
    support::fake::ready(&h, cx);
    settings(
        &h,
        cx,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 100,
             "files.autoSaveWhenNoErrors": true }"#,
    );
    set_text(&h, cx, "error\n");
    until(cx, "the problem", |cx| {
        support::fake::counts(&h, cx).errors > 0
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "ok\n",
        "not while it has errors"
    );
    set_text(&h, cx, "fine\n");
    until(cx, "the problem to clear", |cx| {
        support::fake::counts(&h, cx).errors == 0
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    until(cx, "the save", |_| {
        std::fs::read_to_string(&p).unwrap() == "fine\n"
    });
}
