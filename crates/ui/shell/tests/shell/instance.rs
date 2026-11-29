//! A second launch's paths, opened by the running instance: the window that has the folder,
//! the last active window, or a new one (VS Code's `startOpenWindow` and `doOpen`), and the
//! whole way from a second launch's claim through the socket.
use crate::support;

use gpui::{TestAppContext, WindowHandle};
use nv_shell::Workbench;
use nv_shell::instance::{OpenWindow, open_request, serve};
use nv_workspace::instance::{Claim, Request, claim};
use nv_workspace::session::WindowPlan;
use std::{
    cell::RefCell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn new_window(cx: &mut TestAppContext) -> WindowHandle<Workbench> {
    let window = cx.add_window(Workbench::new);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
}

fn open_folder_in(window: WindowHandle<Workbench>, cx: &mut TestAppContext, dir: &Path) {
    let dir = dir.to_path_buf();
    window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    settle(cx);
}

fn activate(window: WindowHandle<Workbench>, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn names(window: WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<String> {
    window
        .update(cx, |wb, _, _| {
            wb.documents.iter().map(|d| d.file_name()).collect()
        })
        .unwrap()
}

fn active_window(cx: &mut TestAppContext) -> Option<gpui::AnyWindowHandle> {
    cx.update(|cx| cx.active_window())
}

/// The windows the request asked to be opened (the app's `open_window`, recorded).
fn recorder() -> (OpenWindow, Rc<RefCell<Vec<WindowPlan>>>) {
    let plans = Rc::new(RefCell::new(Vec::new()));
    let p = plans.clone();
    (Rc::new(move |_, plan| p.borrow_mut().push(plan)), plans)
}

fn request(cwd: &Path, args: &[&str]) -> Request {
    Request {
        cwd: cwd.to_path_buf(),
        args: args.iter().map(OsString::from).collect(),
    }
}

fn forward(cx: &mut TestAppContext, req: Request, open: &OpenWindow) {
    let open = open.clone();
    cx.update(|cx| open_request(&req, &*open, cx));
    settle(cx);
}

fn user_settings(cx: &mut TestAppContext, json: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    settle(cx);
    dir
}

#[gpui::test]
fn a_second_launchs_file_opens_in_the_last_active_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let (open, plans) = recorder();
    // `notvscode a.txt` run in the folder that holds it.
    forward(cx, request(&h.dir, &["a.txt"]), &open);
    assert_eq!(names(h.window, cx), ["a.txt"]);
    assert!(plans.borrow().is_empty(), "a new window opened");
}

#[gpui::test]
fn a_second_launchs_file_goes_to_the_window_whose_folder_holds_it(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let proj = h.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("f.txt"), "f\n").unwrap();
    open_folder_in(h.window, cx, &proj);
    let other = new_window(cx);
    let (open, plans) = recorder();
    forward(cx, request(&proj, &["f.txt"]), &open);
    assert_eq!(names(h.window, cx), ["f.txt"]);
    assert!(names(other, cx).is_empty());
    assert!(plans.borrow().is_empty());
}

#[gpui::test]
fn a_second_launchs_folder_that_a_window_has_brings_that_window_forward_with_the_files(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let proj = h.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("f.txt"), "f\n").unwrap();
    open_folder_in(h.window, cx, &proj);
    let other = new_window(cx);
    activate(other, cx);
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["proj", "proj/f.txt"]), &open);
    assert_eq!(names(h.window, cx), ["f.txt"]);
    assert!(
        names(other, cx).is_empty(),
        "the files went to another window"
    );
    assert_eq!(
        active_window(cx),
        Some(h.window.into()),
        "not brought forward"
    );
    assert!(plans.borrow().is_empty(), "a second window on the folder");
}

#[gpui::test]
fn a_second_launchs_folder_no_window_has_opens_a_new_window_for_it(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let proj = h.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["proj", "proj/new.txt"]), &open);
    let plans = plans.borrow();
    assert_eq!(plans.len(), 1, "{plans:?}");
    assert_eq!(plans[0].open_folder, Some(proj.canonicalize().unwrap()));
    assert_eq!(plans[0].open_files, [proj.join("new.txt")]);
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap(),
        None
    );
}

#[gpui::test]
fn with_open_folders_in_new_window_off_the_folder_opens_in_the_last_active_window(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    let _settings = user_settings(cx, r#"{"window.openFoldersInNewWindow": "off"}"#);
    let proj = h.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["proj"]), &open);
    assert!(plans.borrow().is_empty());
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap(),
        Some(proj.canonicalize().unwrap())
    );
}

#[gpui::test]
fn with_open_files_in_new_window_on_a_file_opens_a_new_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let _settings = user_settings(cx, r#"{"window.openFilesInNewWindow": "on"}"#);
    h.file("a.txt", "a\n");
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["a.txt"]), &open);
    assert!(names(h.window, cx).is_empty());
    assert_eq!(plans.borrow().len(), 1);
    assert_eq!(plans.borrow()[0].open_files, [h.dir.join("a.txt")]);
}

#[gpui::test]
fn a_second_launch_without_paths_brings_the_last_window_forward(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let other = new_window(cx);
    // The launch comes from a terminal: no notvscode window is active.
    let mut visual = gpui::VisualTestContext::from_window(other.into(), cx);
    visual.deactivate_window();
    assert_eq!(active_window(cx), None);
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &[]), &open);
    assert!(plans.borrow().is_empty(), "a new window opened");
    assert!(active_window(cx).is_some(), "no window came forward");
    assert!(names(other, cx).is_empty());
}

#[gpui::test]
fn with_no_window_left_a_second_launch_opens_one(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    settle(cx);
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &[]), &open);
    assert_eq!(*plans.borrow(), [WindowPlan::default()]);
}

#[gpui::test]
fn the_workspace_trust_flag_of_a_second_launch_is_not_a_path(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let (open, plans) = recorder();
    forward(
        cx,
        request(&h.dir, &["--disable-workspace-trust", "a.txt"]),
        &open,
    );
    assert_eq!(names(h.window, cx), ["a.txt"]);
    assert!(plans.borrow().is_empty());
}

#[gpui::test]
fn a_second_launch_hands_its_paths_through_the_socket_to_the_running_instance(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let user_data = tempfile::tempdir().unwrap();
    let first = match claim(user_data.path(), "0.1.0", &request(&h.dir, &[])) {
        Ok(Claim::Primary(instance)) => instance,
        _ => panic!("the first launch is the instance"),
    };
    // The listener's thread wakes this one, as the fake agent's threads do in the chat tests.
    cx.executor().allow_parking();
    let (open, plans) = recorder();
    cx.update(|cx| serve(first, open, cx));
    // The second launch runs in its own process; here, on its own thread, while the
    // instance's UI thread keeps going.
    let dir: PathBuf = user_data.path().to_path_buf();
    let req = request(&h.dir, &["a.txt"]);
    let second =
        std::thread::spawn(move || matches!(claim(&dir, "0.1.0", &req), Ok(Claim::Forwarded)));
    let started = Instant::now();
    while !second.is_finished() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the second launch hangs"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        second.join().unwrap(),
        "the second launch did not hand its paths over"
    );
    settle(cx);
    assert_eq!(names(h.window, cx), ["a.txt"]);
    assert!(plans.borrow().is_empty());
}

#[gpui::test]
fn a_second_launch_whose_request_arrives_while_the_app_is_busy_still_opens(
    cx: &mut TestAppContext,
) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let user_data = tempfile::tempdir().unwrap();
    let first = match claim(user_data.path(), "0.1.0", &request(&h.dir, &[])) {
        Ok(Claim::Primary(instance)) => instance,
        _ => panic!("the first launch is the instance"),
    };
    cx.executor().allow_parking();
    let (open, plans) = recorder();
    cx.update(|cx| serve(first, open, cx));
    let dir: PathBuf = user_data.path().to_path_buf();
    let req = request(&h.dir, &["a.txt"]);
    let second =
        std::thread::spawn(move || matches!(claim(&dir, "0.1.0", &req), Ok(Claim::Forwarded)));
    // The request is taken while the app is busy (an update of the window runs).
    let started = Instant::now();
    loop {
        h.window
            .update(cx, |_, _, cx| cx.background_executor().run_until_parked())
            .unwrap();
        if cx.update(|cx| nv_shell::instance::requests_received(cx)) > 0 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the request never came"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    while !second.is_finished() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the second launch hangs"
        );
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(second.join().unwrap());
    settle(cx);
    assert_eq!(names(h.window, cx), ["a.txt"]);
    assert!(plans.borrow().is_empty());
}

/// G-02 (3): the running instance reads a later launch's words with the launch's parser, so an
/// option never becomes a file named `-n`; T4-05: `-n` opens the files in a new window.
#[gpui::test]
fn a_forwarded_option_is_never_a_path(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["-n", "a.txt"]), &open);
    assert!(names(h.window, cx).is_empty(), "not in the open window");
    assert_eq!(
        *plans.borrow(),
        vec![WindowPlan {
            open_files: vec![h.dir.join("a.txt")],
            ..WindowPlan::default()
        }]
    );
    assert!(!h.dir.join("-n").exists());
}

/// T4-05: `-r` puts a folder in the last active window, over the command line's preference.
#[gpui::test]
fn reuse_window_opens_a_folder_in_the_last_active_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let proj = h.dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["-r", "proj"]), &open);
    assert!(plans.borrow().is_empty(), "no new window");
    let folder = h.window.update(cx, |wb, _, _| wb.folder.clone()).unwrap();
    assert_eq!(folder, Some(proj.canonicalize().unwrap()));
}

/// T4-05: with no paths, `-n` opens an empty window and `-r` brings the last one forward.
#[gpui::test]
fn new_window_with_no_paths_opens_an_empty_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (open, plans) = recorder();
    forward(cx, request(&h.dir, &["-n"]), &open);
    assert_eq!(*plans.borrow(), vec![WindowPlan::default()]);
    plans.borrow_mut().clear();
    let _s = user_settings(cx, r#"{ "window.openWithoutArgumentsInNewWindow": "on" }"#);
    forward(cx, request(&h.dir, &["-r"]), &open);
    assert!(plans.borrow().is_empty(), "-r wins over the setting");
}

fn cursor_position(
    window: WindowHandle<Workbench>,
    cx: &mut TestAppContext,
) -> Option<(String, (u32, u32))> {
    window
        .update(cx, |wb, _, cx| {
            let name = wb.active_document().map(|d| d.file_name())?;
            let pos = wb.active_view()?.read(cx).editor().cursor_position();
            Some((name, pos))
        })
        .unwrap()
}

/// R1: a forwarded `-g a.txt:2:3` opens the file and puts the cursor at line 2, column 3.
#[gpui::test]
fn a_forwarded_goto_reveals_the_line(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "one\ntwo\nthree\n");
    let (open, _plans) = recorder();
    forward(cx, request(&h.dir, &["-g", "a.txt:2:3"]), &open);
    assert_eq!(
        cursor_position(h.window, cx),
        Some(("a.txt".to_string(), (2, 3)))
    );
}

/// `-d a b`: one compare editor, not two plain ones (`filesToDiff`).
#[gpui::test]
fn a_forwarded_diff_opens_one_compare_editor(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "one\n");
    h.file("b.txt", "two\n");
    let (open, _plans) = recorder();
    forward(
        cx,
        request(&h.dir, &["-d", "a.txt", "b.txt", "c.txt"]),
        &open,
    );
    let (diffs, plain) = h
        .window
        .update(cx, |wb, _, _| {
            (
                wb.documents.iter().filter(|d| d.diff.is_some()).count(),
                wb.documents.iter().filter(|d| d.diff.is_none()).count(),
            )
        })
        .unwrap();
    assert_eq!((diffs, plain), (1, 0));
}

fn marker(h: &support::Harness) -> PathBuf {
    let m = h.dir.join("wait-marker");
    std::fs::write(&m, "").unwrap();
    m
}

/// T5-06: `--wait`'s marker goes when the file it opened closes, not before.
#[gpui::test]
fn the_wait_marker_goes_when_the_files_close(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let m = marker(&h);
    let (open, _plans) = recorder();
    let marker_arg = m.to_str().unwrap().to_string();
    forward(
        cx,
        request(
            &h.dir,
            &["-w", "--waitMarkerFilePath", &marker_arg, "a.txt"],
        ),
        &open,
    );
    assert_eq!(names(h.window, cx), ["a.txt"]);
    assert!(m.exists(), "the file is still open");
    h.window
        .update(cx, |wb, window, cx| {
            let id = wb.documents[0].id;
            let group = wb.groups.active_index();
            wb.close(group, id, window, cx);
        })
        .unwrap();
    settle(cx);
    assert!(names(h.window, cx).is_empty());
    assert!(!m.exists(), "the waiting launch can return");
}

/// With no files, the marker goes with the window (`whenClosedOrLoaded`).
#[gpui::test]
fn the_wait_marker_goes_with_the_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let m = marker(&h);
    let (open, _plans) = recorder();
    let marker_arg = m.to_str().unwrap().to_string();
    forward(
        cx,
        request(&h.dir, &["-w", "--waitMarkerFilePath", &marker_arg]),
        &open,
    );
    assert!(m.exists());
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    settle(cx);
    assert!(!m.exists());
}

#[gpui::test]
fn quitting_deletes_every_waiting_marker(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let m = marker(&h);
    let (open, _plans) = recorder();
    let marker_arg = m.to_str().unwrap().to_string();
    forward(
        cx,
        request(
            &h.dir,
            &["-w", "--waitMarkerFilePath", &marker_arg, "a.txt"],
        ),
        &open,
    );
    assert!(m.exists());
    cx.update(nv_shell::open_paths::delete_wait_markers);
    assert!(!m.exists());
}
