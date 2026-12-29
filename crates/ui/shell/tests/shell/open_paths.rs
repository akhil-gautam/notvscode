//! Paths from the Open dialogs, the OS (a drop on the window) and the Dock or Finder: which
//! window each opens in, and what a drop does (`ResourcesDropHandler.handleDrop`).
use crate::support;

use gpui::{TestAppContext, WindowHandle};
use nv_shell::{
    Workbench,
    open_paths::{
        OpenOrigin, OpenPlan, OpenTarget, Tri, WindowForce, open_urls, paths_from_urls, plan_open,
        position_offset, should_open_new_window, should_open_new_window_with,
    },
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
    use OpenOrigin::{CommandLine, DockOrFinder, FileMenu, OsDropOnEditor, OsDropOutsideEditor};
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
        // Outside macOS every context but the menus and dialogs opens files in a new window.
        (Tri::Default, DockOrFinder, false, New),
    ];
    for (setting, origin, mac, want) in cases {
        let plan = plan_open(std::slice::from_ref(&file), origin, setting, Tri::Off, mac);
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
            let plan = plan_open(std::slice::from_ref(&file), origin, setting, Tri::On, true);
            assert_eq!(plan.files, files(This), "{origin:?} {setting:?}");
        }
    }

    // Folders (`shouldOpenNewWindow`): the setting decides when it is `on` or `off`; with
    // `default` only the Dock, Finder and the command line ask for a new window (`preferNewWindow`),
    // and whether this window has a folder plays no part.
    // (setting, origin, target)
    let cases = [
        (Tri::Off, FileMenu, This),
        (Tri::Off, DockOrFinder, This),
        (Tri::Off, CommandLine, This),
        (Tri::Off, OsDropOutsideEditor, This),
        (Tri::On, FileMenu, New),
        (Tri::On, OsDropOnEditor, New),
        (Tri::Default, FileMenu, This),
        (Tri::Default, OsDropOutsideEditor, This),
        (Tri::Default, OsDropOnEditor, This),
        (Tri::Default, DockOrFinder, New),
        (Tri::Default, CommandLine, New),
    ];
    for (setting, origin, want) in cases {
        let plan = plan_open(
            std::slice::from_ref(&folder),
            origin,
            Tri::Off,
            setting,
            true,
        );
        assert_eq!(
            plan.folders,
            vec![(folder.clone(), want)],
            "folders {setting:?} {origin:?}"
        );
        assert!(plan.files.0.is_empty());
    }
}

#[test]
fn files_follow_should_open_new_window_per_platform() {
    use OpenOrigin::{CommandLine, DockOrFinder, FileMenu};
    // `default`: macOS opens files in a new window only for the Dock (context 1); elsewhere
    // for everything but the menus and dialogs (contexts 2 and 3).
    assert!(should_open_new_window(DockOrFinder, Tri::Default, Tri::Default, true).1);
    assert!(!should_open_new_window(CommandLine, Tri::Default, Tri::Default, true).1);
    assert!(should_open_new_window(CommandLine, Tri::Default, Tri::Default, false).1);
    assert!(!should_open_new_window(FileMenu, Tri::Default, Tri::Default, false).1);
    // `on` and `off` decide.
    assert!(should_open_new_window(FileMenu, Tri::On, Tri::Default, true).1);
    assert!(!should_open_new_window(DockOrFinder, Tri::Off, Tri::Default, true).1);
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
fn dropped_files_with_untrusted_files_new_window_open_in_a_new_window_and_not_here(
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
    drop_on(&h, cx, vec![loose.clone()], Some(0));
    assert_eq!(h.tabs(cx), 0, "the file did not open here");
    let new = others(&h, cx);
    assert_eq!(new.len(), 1, "a new window opened");
    let (files, folder) = new[0]
        .update(cx, |wb, _, _| {
            let files: Vec<_> = wb
                .documents
                .iter()
                .filter(|d| d.pane.is_none())
                .map(|d| d.path.clone())
                .collect();
            (files, wb.folder.clone())
        })
        .unwrap();
    // `handleWorkspaceTrust` (WB 7200236): `openWindow(files, {forceNewWindow: true})`.
    assert_eq!(
        (files, folder),
        (vec![Some(loose)], None),
        "the new window has the file"
    );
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
fn a_dropped_path_that_no_longer_exists_gets_the_bundles_dialog_and_the_rest_open(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let gone = h.dir.join("gone.txt");
    drop_on(&h, cx, vec![gone, a.clone()], Some(0));
    assert_eq!(h.tabs(cx), 1, "the file that exists opened");
    // `doOpen`'s message box (nls 4443, 4442).
    let (message, detail) = h
        .window
        .update(cx, |wb, _, cx| {
            (wb.dialog_message_for_test(cx), wb.dialog_details(cx))
        })
        .unwrap();
    assert_eq!(message.as_deref(), Some("Path does not exist"));
    let detail = detail.unwrap().join("");
    assert!(
        detail.starts_with("The path '")
            && detail.ends_with("gone.txt' does not exist on this computer."),
        "{detail}"
    );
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

#[test]
fn a_percent_sign_before_a_multibyte_character_does_not_panic() {
    assert_eq!(
        paths_from_urls(&["file:///a%\u{e9}b%zz%4".to_string()]),
        [PathBuf::from("/a%\u{e9}b%zz%4")]
    );
    assert_eq!(
        paths_from_urls(&["file:///a%20b%C3%A9".to_string()]),
        [PathBuf::from("/a b\u{e9}")]
    );
}

/// Drops `paths` from the OS with the pointer at `at`.
fn os_drop_at(
    h: &Harness,
    cx: &mut TestAppContext,
    at: gpui::Point<gpui::Pixels>,
    paths: &[PathBuf],
) {
    use gpui::{ExternalPaths, FileDropEvent};
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(FileDropEvent::Entered {
        position: at,
        paths: ExternalPaths(paths.iter().cloned().collect()),
    });
    vcx.simulate_event(FileDropEvent::Submit { position: at });
    for _ in 0..20 {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[gpui::test]
fn each_drop_site_has_its_own_allow_workspace_open(cx: &mut TestAppContext) {
    let outside = tempfile::tempdir().unwrap();
    let folder = outside.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir(&folder).unwrap();
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let b = h.file("b.txt", "b\n");
    let _s = user_settings(cx, r#"{ "window.openFoldersInNewWindow": "on" }"#);
    h.open(cx, &a);
    let strip = h.bounds(cx, "tab-strip").expect("a tab strip").center();
    // The tab bar opens files but not a workspace (`allowWorkspaceOpen: false`).
    os_drop_at(&h, cx, strip, &[folder.clone(), b.clone()]);
    assert_eq!(h.tabs(cx), 2, "the file opened");
    assert!(
        others(&h, cx).is_empty(),
        "the folder did not open a window"
    );
    assert!(h.window.update(cx, |wb, _, _| wb.folder.is_none()).unwrap());
    // The window has no catch-all: the status bar takes no drop.
    let status = h.bounds(cx, "status-bar").expect("a status bar").center();
    os_drop_at(&h, cx, status, std::slice::from_ref(&folder));
    assert!(
        others(&h, cx).is_empty(),
        "a drop on the status bar does nothing"
    );
    // The editor area opens the workspace.
    let editor = h.bounds(cx, "editor-text").expect("an editor").center();
    os_drop_at(&h, cx, editor, std::slice::from_ref(&folder));
    assert_eq!(others(&h, cx).len(), 1, "an editor group takes the folder");
}

/// How many Welcome tabs the window has (a pane, not a file).
fn welcome_tabs(w: WindowHandle<Workbench>, cx: &mut TestAppContext) -> usize {
    w.update(cx, |wb, _, _| {
        wb.documents.iter().filter(|d| d.pane.is_some()).count()
    })
    .unwrap()
}

#[gpui::test]
fn the_startup_editor_runs_only_when_a_same_window_folder_open_switched_the_window(
    cx: &mut TestAppContext,
) {
    let outside = tempfile::tempdir().unwrap();
    let root = outside.path().canonicalize().unwrap();
    let folder = root.join("repo");
    std::fs::create_dir(&folder).unwrap();
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    let file = root.join("a.txt");
    std::fs::write(&file, "a\n").unwrap();
    let h = support::setup(cx);

    // The folder is open in another window: that one comes forward, and this window, still
    // empty, gets no Welcome tab.
    cx.update(|cx| {
        nv_shell::window::open_workbench_window(
            cx,
            nv_workspace::session::WindowPlan {
                open_folder: Some(folder.clone()),
                ..Default::default()
            },
            None,
        )
    })
    .expect("the other window opens");
    cx.run_until_parked();
    drop_on(&h, cx, vec![folder.clone()], Some(0));
    assert_eq!(welcome_tabs(h.window, cx), 0, "folder open elsewhere");
    assert_eq!(
        h.window.read_with(cx, |wb, _| wb.folder.clone()).unwrap(),
        None
    );

    // A path that is not a folder is a file here, not a switch.
    drop_on(&h, cx, vec![file], Some(0));
    assert_eq!(welcome_tabs(h.window, cx), 0, "a file");

    // A folder that really replaces this window's workspace runs it (the positive case)...
    drop_on(&h, cx, vec![other.clone()], Some(0));
    assert_eq!(welcome_tabs(h.window, cx), 1, "a switch");
    // ... and the same folder again, already this window's, does not run it a second time
    // once the tab is closed.
    h.window
        .update(cx, |wb, window, cx| {
            let ids: Vec<_> = wb.documents.iter().map(|d| d.id).collect();
            wb.close_docs(0, ids, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    drop_on(&h, cx, vec![other], Some(0));
    assert_eq!(welcome_tabs(h.window, cx), 0, "its own folder");
}

#[gpui::test]
fn open_recent_on_a_path_that_is_gone_shows_the_same_dialog(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let gone = h.dir.join("gone.txt");
    cx.update(|cx| nv_shell::folder::update_storage(cx, |s| s.add_recent_file(gone.clone())));
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.openRecent", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let message = h
        .window
        .update(cx, |wb, _, cx| wb.dialog_message_for_test(cx))
        .unwrap();
    assert_eq!(message.as_deref(), Some("Path does not exist"));
    assert!(recent_files(cx).is_empty(), "the entry is dropped");
}

/// URLs from the Dock that arrive while the app is busy still open, a frame later.
#[gpui::test]
fn dock_urls_that_arrive_while_the_app_is_busy_still_open(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "a\n");
    let (tx, rx) = async_channel::unbounded();
    cx.update(|cx| nv_shell::open_paths::serve_urls(rx, cx));
    tx.send_blocking(vec![format!("file://{}", a.display())])
        .unwrap();
    // The task takes them inside an update of the window.
    h.window
        .update(cx, |_, _, cx| cx.background_executor().run_until_parked())
        .unwrap();
    crate::busy_app::next_frame(cx);
    let open = |cx: &mut TestAppContext| {
        workbenches(cx).into_iter().any(|w| {
            w.update(cx, |wb, _, _| {
                wb.documents.iter().any(|d| d.file_name() == "a.txt")
            })
            .unwrap()
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !open(cx) {
        assert!(std::time::Instant::now() < deadline, "a.txt never opened");
        std::thread::sleep(std::time::Duration::from_millis(5));
        cx.run_until_parked();
    }
}

/// T4-05: `-n` and `-r` decide for folders and files, over the settings; `--wait` and `-r`
/// take back the command line's preference for a new window (MAIN 933274).
#[test]
fn force_flags_decide_over_the_settings() {
    let cli = OpenOrigin::CommandLine;
    let new = WindowForce {
        force_new: true,
        ..WindowForce::default()
    };
    let reuse = WindowForce {
        force_reuse: true,
        ..WindowForce::default()
    };
    let wait = WindowForce {
        prefer_new: Some(false),
        ..WindowForce::default()
    };
    assert_eq!(
        should_open_new_window_with(cli, new, Tri::Off, Tri::Off, true),
        (true, true)
    );
    assert_eq!(
        should_open_new_window_with(cli, reuse, Tri::On, Tri::On, true),
        (false, false)
    );
    assert_eq!(
        should_open_new_window_with(cli, wait, Tri::Default, Tri::Default, true),
        (false, false),
        "--wait does not prefer a new window for a folder"
    );
    assert_eq!(
        should_open_new_window_with(cli, wait, Tri::Default, Tri::On, true),
        (true, false),
        "the setting still decides"
    );
    assert_eq!(
        should_open_new_window_with(
            cli,
            WindowForce::default(),
            Tri::Default,
            Tri::Default,
            true
        ),
        should_open_new_window(cli, Tri::Default, Tri::Default, true)
    );
}

/// T4-03: a file URL with a host other than this machine is not a path.
#[test]
fn file_urls_from_another_host_are_not_paths() {
    assert!(paths_from_urls(&["file://other-host/x".to_string()]).is_empty());
    assert_eq!(
        paths_from_urls(&["file:///a/b%20".to_string()]),
        [PathBuf::from("/a/b ")]
    );
}

/// M-6 / M-4: an unrecognized URL is logged with scheme, host and port only — never userinfo,
/// path, query string, or fragment.
#[test]
fn unknown_protocol_url_log_strips_userinfo_path_query_and_fragment() {
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log(
            "notvscode://my.ext/did-authenticate?code=secret&state=123#frag"
        ),
        "notvscode://my.ext"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log(
            "notvscode://user:token@my.ext:8080/callback/secret-path?code=1#frag"
        ),
        "notvscode://my.ext:8080"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("notvscode://u:p@ss@my.ext/cb"),
        "notvscode://my.ext"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("file://user:pw@otherhost/etc/passwd"),
        "file://otherhost"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("notvscode://my.ext/path#only-frag"),
        "notvscode://my.ext"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("notvscode://my.ext/plain"),
        "notvscode://my.ext"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("mailto:alice@example.com?subject=hi"),
        "mailto:"
    );
    // M-4: validate RFC 3986 scheme before splitting on `://` or `:`, and never log a
    // scheme-less or invalid-scheme input whole.
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("x:SECRET/a://b"),
        "x:"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("secret-token-without-scheme"),
        "<unparseable>"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log(""),
        "<unparseable>"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("://secret/path"),
        "<unparseable>"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("123://secret/path"),
        "<unparseable>"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("bad scheme:secret"),
        "<unparseable>"
    );
    assert_eq!(
        nv_shell::open_paths::sanitize_url_for_log("vscode+insiders://my.ext/path?k=v"),
        "vscode+insiders://my.ext"
    );
}

#[test]
fn position_offset_clamps_line_and_column() {
    let rope = nv_text::Rope::from_str("ab\ncd\u{e9}f\n");
    assert_eq!(position_offset(&rope, 1, 1), 0);
    assert_eq!(position_offset(&rope, 2, 3), 5);
    assert_eq!(
        position_offset(&rope, 2, 4),
        7,
        "after the two-byte character"
    );
    assert_eq!(position_offset(&rope, 2, 99), 8, "the line's end");
    assert_eq!(position_offset(&rope, 0, 0), 0);
    assert_eq!(position_offset(&rope, 99, 1), 9, "the last line");
}

fn cursor_position(h: &Harness, cx: &mut TestAppContext) -> Option<(String, (u32, u32))> {
    h.window
        .update(cx, |wb, _, cx| {
            let name = wb.active_document().map(|d| d.file_name())?;
            let pos = wb.active_view()?.read(cx).editor().cursor_position();
            Some((name, pos))
        })
        .unwrap()
}

fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn dialog_message(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| wb.dialog_message_for_test(cx))
        .unwrap()
}

/// T4-01, T4-02: `notvscode://file/<path>:line:col` asks first (`shouldBlockOpenable`), then
/// opens the file at the position.
#[gpui::test]
fn a_notvscode_url_asks_first_then_opens_at_the_line(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "one\ntwo\nthree\n");
    let url = format!("notvscode://file{}:2:3", a.display());
    cx.update(|cx| open_urls(cx, vec![url]));
    settle(cx);
    let message = dialog_message(&h, cx).expect("the confirmation shows");
    assert_eq!(
        message,
        format!(
            "An external application wants to open '{}' in notvscode. Do you want to open this file or folder?",
            nv_shell::folder::tildify(&a)
        )
    );
    assert_eq!(h.tabs(cx), 0, "nothing opens before the answer");
    cx.simulate_keystrokes(h.any, "enter");
    settle(cx);
    assert_eq!(
        cursor_position(&h, cx),
        Some(("a.txt".to_string(), (2, 3))),
        "line 2, column 3"
    );
}

#[gpui::test]
fn no_to_the_notvscode_url_opens_nothing(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.file("a.txt", "x\n");
    cx.update(|cx| open_urls(cx, vec![format!("notvscode://file{}", a.display())]));
    settle(cx);
    assert!(dialog_message(&h, cx).is_some());
    cx.simulate_keystrokes(h.any, "escape");
    settle(cx);
    assert_eq!(h.tabs(cx), 0);
}

/// The checkbox turns `security.promptForLocalFileProtocolHandling` off; then no prompt.
#[gpui::test]
fn allow_without_asking_turns_the_prompt_off(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let settings = user_settings(cx, "{}");
    let a = h.file("a.txt", "x\n");
    let b = h.file("b.txt", "y\n");
    cx.update(|cx| open_urls(cx, vec![format!("notvscode://file{}", a.display())]));
    settle(cx);
    cx.simulate_keystrokes(h.any, "shift-tab space tab enter");
    settle(cx);
    assert_eq!(h.tabs(cx), 1);
    let written = std::fs::read_to_string(settings.path().join("settings.json")).unwrap();
    assert!(
        written.contains("\"security.promptForLocalFileProtocolHandling\": false"),
        "{written}"
    );
    cx.update(|cx| open_urls(cx, vec![format!("notvscode://file{}", b.display())]));
    settle(cx);
    assert!(dialog_message(&h, cx).is_none(), "no second prompt");
    assert_eq!(h.tabs(cx), 2);
}

/// A `file://` URL from the Dock is not an external application's request: no prompt.
#[gpui::test]
fn a_file_url_does_not_ask(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let _s = user_settings(cx, r#"{ "window.openFilesInNewWindow": "off" }"#);
    let a = h.file("a.txt", "x\n");
    cx.update(|cx| open_urls(cx, vec![format!("file://{}", a.display())]));
    settle(cx);
    assert!(dialog_message(&h, cx).is_none());
    assert_eq!(h.tabs(cx), 1);
}

fn head_offset(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .map(|v| v.read(cx).editor().selections().primary().head)
                .unwrap_or(usize::MAX)
        })
        .unwrap()
}

fn open_error_keys(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .filter_map(|n| n.key().map(str::to_string))
                .filter(|k| k.starts_with("open:"))
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn an_unrelated_open_error_toast_does_not_cancel_a_reveal(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let missing = h.dir.join("missing-unrelated.txt");
    h.window
        .update(cx, |wb, window, cx| wb.open_path(missing, window, cx))
        .unwrap();
    support::fake::until(cx, "the unrelated open error toast", |cx| {
        !open_error_keys(&h, cx).is_empty()
    });

    let target = h.file(
        "target-goto.txt",
        &(0..30).map(|i| format!("line {i}\n")).collect::<String>(),
    );
    let wb = h.window.update(cx, |_, _, cx| cx.entity()).unwrap();
    cx.update(|cx| nv_shell::open_paths::reveal_when_loaded(&wb, target.clone(), 20, 1, cx));
    // Unrelated workbench activity while the target has not even started loading.
    h.window.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();

    h.open(cx, &target);
    support::fake::until(cx, "the target to finish loading", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().is_some_and(|d| !d.loading)
            })
            .unwrap()
    });
    cx.run_until_parked();
    let want = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            v.read(cx).editor().rope().line_to_byte(19)
        })
        .unwrap();
    assert_eq!(head_offset(&h, cx), want);
}

fn untrusted_loose_file(h: &Harness, cx: &mut TestAppContext) -> (tempfile::TempDir, PathBuf) {
    support::git::open_folder(h, cx, &h.dir);
    let outside = tempfile::tempdir().unwrap();
    let loose = outside.path().canonicalize().unwrap().join("loose.txt");
    std::fs::write(
        &loose,
        (0..30)
            .map(|i| format!("loose line {i}\n"))
            .collect::<String>(),
    )
    .unwrap();
    (outside, loose)
}

#[gpui::test]
fn a_trust_cancel_does_not_leave_a_reveal_waiting(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (_outside, loose) = untrusted_loose_file(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_target(
                nv_launch::cli::Target {
                    path: loose.clone(),
                    line: Some(20),
                    column: Some(3),
                },
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap(),
        "the untrusted file prompts"
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap());

    // Open the file in this window afterwards: no stale reveal moves its cursor.
    h.window
        .update(cx, |wb, window, cx| wb.open_path(loose, window, cx))
        .unwrap();
    support::fake::until(cx, "loose.txt to load", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().is_some_and(|d| !d.loading)
            })
            .unwrap()
    });
    h.window.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();
    assert_eq!(head_offset(&h, cx), 0);
}

#[gpui::test]
fn a_trust_open_in_new_window_does_not_leave_a_reveal_in_this_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (_outside, loose) = untrusted_loose_file(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_target(
                nv_launch::cli::Target {
                    path: loose.clone(),
                    line: Some(20),
                    column: Some(3),
                },
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.window.update(cx, |wb, _, _| wb.dialog_open()).unwrap());
    // Second button ("tab enter") is OpenFilesTrust::NewWindow (trust_open.rs).
    cx.simulate_keystrokes(h.any, "tab enter");
    cx.run_until_parked();

    // Open the file here later: this window never scheduled a reveal for it.
    h.window
        .update(cx, |wb, window, cx| wb.open_path(loose, window, cx))
        .unwrap();
    support::fake::until(cx, "loose.txt to load here", |cx| {
        h.window
            .update(cx, |wb, _, _| {
                wb.active_document().is_some_and(|d| !d.loading)
            })
            .unwrap()
    });
    h.window.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();
    assert_eq!(head_offset(&h, cx), 0);
}

#[test]
fn position_offset_counts_utf16_code_units() {
    let rope = nv_text::Rope::from_str("😀ab\r\nnext\r\n");
    assert_eq!(position_offset(&rope, 1, 1), 0);
    assert_eq!(
        position_offset(&rope, 1, 3),
        4,
        "after the emoji's two UTF-16 units"
    );
    assert_eq!(position_offset(&rope, 1, 4), 5, "after 'a'");
    assert_eq!(position_offset(&rope, 1, 5), 6, "at the line's end");
    assert_eq!(position_offset(&rope, 1, 99), 6, "clamped before CRLF");
}
