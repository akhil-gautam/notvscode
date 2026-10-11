//! Paths from the Open dialogs, the OS (a drop on the window) and the Dock or Finder: which
//! window each opens in, and what a drop does (`ResourcesDropHandler.handleDrop`).
mod support;

use gpui::{TestAppContext, WindowHandle};
use nv_shell::{
    Workbench,
    open_paths::{OpenOrigin, OpenPlan, OpenTarget, Tri, open_urls, paths_from_urls, plan_open},
};
use std::path::PathBuf;
use support::Harness;

/// A folder and a file in a temp dir: `plan_open` asks the file system which is which.
fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let folder = root.join("proj");
    std::fs::create_dir(&folder).unwrap();
    let file = root.join("a.txt");
    std::fs::write(&file, "a\n").unwrap();
    (dir, folder, file)
}

#[test]
fn plan_open_table() {
    use OpenOrigin::{DockOrFinder, FileMenu, OsDropOnEditor, OsDropOutsideEditor};
    use OpenTarget::{NewWindow as New, ThisWindow as This};
    let (_dir, folder, file) = fixture();
    let files = |t| (vec![file.clone()], t);

    // Files: `off` is always this window, `on` always a new one, `default` only for the Dock
    // (or Finder) on macOS.
    // (setting, origin, mac, target)
    let cases = [
        (Tri::Off, FileMenu, true, This),
        (Tri::Off, DockOrFinder, true, This),
        (Tri::On, FileMenu, true, New),
        (Tri::On, DockOrFinder, false, New),
        (Tri::Default, FileMenu, true, This),
        (Tri::Default, FileMenu, false, This),
        (Tri::Default, DockOrFinder, true, New),
        (Tri::Default, DockOrFinder, false, This),
    ];
    for (setting, origin, mac, want) in cases {
        let plan = plan_open(
            std::slice::from_ref(&file),
            origin,
            setting,
            Tri::Off,
            true,
            mac,
        );
        assert_eq!(
            plan,
            OpenPlan {
                folders: vec![],
                files: files(want)
            },
            "files {setting:?} {origin:?} mac={mac}"
        );
    }
    // A drop opens files where it was dropped, whatever the setting.
    for origin in [OsDropOnEditor, OsDropOutsideEditor] {
        for setting in [Tri::Off, Tri::On, Tri::Default] {
            let plan = plan_open(
                std::slice::from_ref(&file),
                origin,
                setting,
                Tri::On,
                true,
                true,
            );
            assert_eq!(plan.files, files(This), "{origin:?} {setting:?}");
        }
    }

    // Folders: (setting, origin, has_folder, target)
    let cases = [
        (Tri::Off, FileMenu, true, This),
        (Tri::Off, DockOrFinder, true, This),
        (Tri::Off, OsDropOutsideEditor, true, This),
        (Tri::On, FileMenu, false, New),
        (Tri::On, OsDropOnEditor, false, New),
        (Tri::Default, FileMenu, true, This),
        (Tri::Default, FileMenu, false, This),
        (Tri::Default, DockOrFinder, true, New),
        (Tri::Default, DockOrFinder, false, This),
        (Tri::Default, OsDropOutsideEditor, true, New),
        (Tri::Default, OsDropOnEditor, true, New),
        (Tri::Default, OsDropOutsideEditor, false, This),
    ];
    for (setting, origin, has_folder, want) in cases {
        let plan = plan_open(
            std::slice::from_ref(&folder),
            origin,
            Tri::Off,
            setting,
            has_folder,
            true,
        );
        assert_eq!(
            plan.folders,
            vec![(folder.clone(), want)],
            "folders {setting:?} {origin:?} has_folder={has_folder}"
        );
        assert!(plan.files.0.is_empty());
    }
}

#[test]
fn several_folders_open_the_first_by_the_rule_and_each_other_in_a_new_window() {
    let (dir, one, _) = fixture();
    let two = dir.path().canonicalize().unwrap().join("two");
    let three = dir.path().canonicalize().unwrap().join("three");
    std::fs::create_dir(&two).unwrap();
    std::fs::create_dir(&three).unwrap();
    let plan = plan_open(
        &[one.clone(), two.clone(), three.clone()],
        OpenOrigin::FileMenu,
        Tri::Off,
        Tri::Off,
        true,
        true,
    );
    assert_eq!(
        plan.folders,
        vec![
            (one, OpenTarget::ThisWindow),
            (two, OpenTarget::NewWindow),
            (three, OpenTarget::NewWindow),
        ]
    );
}

#[test]
fn a_drop_with_a_folder_opens_only_the_folders() {
    // `handleDrop` returns once `handleWorkspaceDrop` took the drop: files dropped with a
    // folder are not opened.
    let (_dir, folder, file) = fixture();
    let plan = plan_open(
        &[file, folder.clone()],
        OpenOrigin::OsDropOutsideEditor,
        Tri::Off,
        Tri::Off,
        false,
        true,
    );
    assert_eq!(plan.folders, vec![(folder, OpenTarget::ThisWindow)]);
    assert!(plan.files.0.is_empty());
}

#[test]
fn urls_from_the_os_are_file_paths() {
    let urls = [
        "file:///Users/me/a%20b.txt".to_string(),
        "file://localhost/tmp/x".to_string(),
        "https://example.com/y".to_string(),
    ];
    assert_eq!(
        paths_from_urls(&urls),
        [PathBuf::from("/Users/me/a b.txt"), PathBuf::from("/tmp/x")]
    );
}

fn workbenches(cx: &mut TestAppContext) -> Vec<WindowHandle<Workbench>> {
    cx.update(|cx| {
        cx.windows()
            .into_iter()
            .filter_map(|w| w.downcast::<Workbench>())
            .collect()
    })
}

fn others(h: &Harness, cx: &mut TestAppContext) -> Vec<WindowHandle<Workbench>> {
    workbenches(cx)
        .into_iter()
        .filter(|w| *w != h.window)
        .collect()
}

fn drop_on(h: &Harness, cx: &mut TestAppContext, paths: Vec<PathBuf>, group: Option<usize>) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.drop_external_paths(paths, group, window, cx)
        })
        .unwrap();
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn recent_files(cx: &mut TestAppContext) -> Vec<PathBuf> {
    cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.recent_files.clone())
            .unwrap_or_default()
    })
}

fn user_settings(cx: &mut TestAppContext, json: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    dir
}

#[gpui::test]
fn a_dropped_file_opens_pinned_in_the_group_under_the_pointer_and_joins_recents(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let b = h.file("b.txt", "b\n");
    h.open(cx, &a);
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-1");
    cx.run_until_parked();
    // The drop lands on group 1 while group 0 is active.
    drop_on(&h, cx, vec![b.clone()], Some(1));
    let (names, active, preview) = h
        .window
        .update(cx, |wb, _, _| {
            let g = &wb.groups.groups()[1];
            let names: Vec<String> = g
                .tabs()
                .iter()
                .map(|t| wb.doc(t.doc).unwrap().file_name())
                .collect();
            (names, wb.groups.active_index(), g.preview_index())
        })
        .unwrap();
    assert_eq!(names, ["a.txt", "b.txt"], "b.txt joined group 1");
    assert_eq!(active, 1, "the group under the pointer took the focus");
    assert_eq!(preview, None, "dropped files are pinned");
    let group0 = h
        .window
        .update(cx, |wb, _, _| wb.groups.groups()[0].tabs().len())
        .unwrap();
    assert_eq!(group0, 1, "the other group is unchanged");
    assert_eq!(recent_files(cx), [b]);
}

#[gpui::test]
fn dropped_files_with_untrusted_files_new_window_open_an_empty_window_and_not_the_files(
    cx: &mut TestAppContext,
) {
    let outside = tempfile::tempdir().unwrap();
    let loose = outside.path().canonicalize().unwrap().join("loose.txt");
    std::fs::write(&loose, "x\n").unwrap();
    let h = support::setup(cx);
    let _s = user_settings(
        cx,
        r#"{ "security.workspace.trust.untrustedFiles": "newWindow" }"#,
    );
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_folder(h.dir.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    drop_on(&h, cx, vec![loose], Some(0));
    assert_eq!(h.tabs(cx), 0, "the file did not open here");
    let new = others(&h, cx);
    assert_eq!(new.len(), 1, "an empty window opened");
    let (docs, folder) = new[0]
        .update(cx, |wb, _, _| (wb.documents.len(), wb.folder.clone()))
        .unwrap();
    assert_eq!((docs, folder), (0, None), "and it has not opened the file");
}

#[gpui::test]
fn a_dropped_folder_opens_in_a_new_window_when_the_setting_says_and_asks_trust_there(
    cx: &mut TestAppContext,
) {
    let outside = tempfile::tempdir().unwrap();
    let folder = outside.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir(&folder).unwrap();
    let h = support::setup(cx);
    let _s = user_settings(
        cx,
        r#"{ "window.openFoldersInNewWindow": "on",
             "security.workspace.trust.startupPrompt": "always" }"#,
    );
    drop_on(&h, cx, vec![folder.clone()], None);
    let new = others(&h, cx);
    assert_eq!(new.len(), 1);
    // The startup dialog waits for the first focus.
    new[0]
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    let (open, dialog, trusted) = new[0]
        .update(cx, |wb, _, _| {
            (
                wb.folder.clone(),
                wb.dialog_open(),
                wb.is_workspace_trusted(),
            )
        })
        .unwrap();
    assert_eq!(open, Some(folder));
    // `handleWorkspaceDrop` hands the folder to `openWindow`; the trust question is the new
    // window's startup dialog, and the folder is untrusted until it is answered.
    assert!(dialog, "the folder's window asks for trust");
    assert!(!trusted);
    assert!(h.window.update(cx, |wb, _, _| wb.folder.is_none()).unwrap());
}

#[gpui::test]
fn several_dropped_folders_open_the_first_by_the_rule_and_the_rest_in_new_windows(
    cx: &mut TestAppContext,
) {
    let outside = tempfile::tempdir().unwrap();
    let root = outside.path().canonicalize().unwrap();
    let names = ["one", "two", "three"];
    let folders: Vec<PathBuf> = names.iter().map(|n| root.join(n)).collect();
    for f in &folders {
        std::fs::create_dir(f).unwrap();
    }
    let h = support::setup(cx);
    // `off`: the first replaces this window's (empty) workspace.
    let _s = user_settings(cx, r#"{ "window.openFoldersInNewWindow": "off" }"#);
    drop_on(&h, cx, folders.clone(), None);
    let here = h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap();
    assert_eq!(here, Some(folders[0].clone()));
    let mut rest: Vec<PathBuf> = others(&h, cx)
        .iter()
        .map(|w| w.update(cx, |wb, _, _| wb.folder.clone().unwrap()).unwrap())
        .collect();
    rest.sort();
    let mut want = folders[1..].to_vec();
    want.sort();
    assert_eq!(rest, want, "each other folder has its own window");
}

#[gpui::test]
fn a_dropped_path_that_no_longer_exists_is_skipped_with_a_status_message_and_the_rest_open(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let gone = h.dir.join("gone.txt");
    drop_on(&h, cx, vec![gone, a.clone()], Some(0));
    assert_eq!(h.tabs(cx), 1, "the file that exists opened");
    let message = h.status_message(cx).expect("a message");
    assert!(message.contains("gone.txt"), "{message}");
    assert_eq!(recent_files(cx), [a]);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn open_urls_from_the_dock_use_the_dock_origin(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let url = format!("file://{}", a.display());
    // `default` on macOS: files opened through the Dock open in a new window.
    let _s = user_settings(cx, r#"{ "window.openFilesInNewWindow": "default" }"#);
    cx.update(|cx| open_urls(cx, vec![url.clone()]));
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(h.tabs(cx), 0, "not in the window that was open");
    let new = others(&h, cx);
    assert_eq!(new.len(), 1);
    let names: Vec<String> = new[0]
        .update(cx, |wb, _, _| {
            wb.documents.iter().map(|d| d.file_name()).collect()
        })
        .unwrap();
    assert_eq!(names, ["a.txt"]);
}
