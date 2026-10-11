//! The Welcome page (`gettingStarted`), the startup editor and the Help menu entry.
use crate::support;

use gpui::TestAppContext;
use nv_shell::welcome::{
    RECENT_LIMIT, StartupAction, find_readme, recent_rows, should_open_welcome, start_entries,
    start_tooltip, strings,
};
use std::path::PathBuf;

#[test]
fn the_start_list_is_new_file_then_the_open_entries_of_the_platform() {
    let mac: Vec<_> = start_entries(true).iter().map(|e| e.title).collect();
    assert_eq!(mac, ["New File...", "Open..."]);
    let other: Vec<_> = start_entries(false).iter().map(|e| e.title).collect();
    assert_eq!(other, ["New File...", "Open File...", "Open Folder..."]);
    assert_eq!(
        start_entries(true)[1].description,
        "Open a file or folder to start working"
    );
}

#[test]
fn a_start_tooltip_is_the_description_then_the_keybinding() {
    assert_eq!(
        start_tooltip("Open a file", Some("\u{2318}O")),
        "Open a file \u{2318}O"
    );
    assert_eq!(start_tooltip("Open a file", None), "Open a file ");
}

#[test]
fn the_startup_editor_setting_decides_what_a_bare_window_opens() {
    use StartupAction::*;
    let f = should_open_welcome;
    assert_eq!(f("welcomePage", true, false, false), Welcome);
    assert_eq!(f("welcomePage", false, false, false), Welcome);
    assert_eq!(
        f("welcomePageInEmptyWorkbench", false, false, false),
        Welcome
    );
    assert_eq!(f("welcomePageInEmptyWorkbench", true, false, false), None);
    assert_eq!(f("readme", true, false, true), Readme);
    assert_eq!(f("readme", true, false, false), Welcome);
    assert_eq!(f("newUntitledFile", false, false, false), NewUntitled);
    assert_eq!(f("newUntitledFile", true, false, false), None);
    assert_eq!(f("none", false, false, false), None);
    assert_eq!(f("terminal", false, false, false), None);
    // A restored editor always wins.
    assert_eq!(f("welcomePage", false, true, false), None);
}

#[test]
fn the_readme_is_found_by_name_ignoring_case() {
    let dir = std::env::temp_dir().join(format!("nv-welcome-readme-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(find_readme(&dir), None);
    std::fs::write(dir.join("readme.txt"), "").unwrap();
    assert_eq!(find_readme(&dir), Some(dir.join("readme.txt")));
    std::fs::write(dir.join("ReadMe.md"), "").unwrap();
    assert_eq!(find_readme(&dir), Some(dir.join("ReadMe.md")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn recent_rows_skip_the_open_folder_and_stop_at_the_limit() {
    let all: Vec<PathBuf> = (0..9)
        .map(|i| PathBuf::from(format!("/work/p{i}")))
        .collect();
    let rows = recent_rows(&all, Some(std::path::Path::new("/work/p1")));
    assert_eq!(rows.len(), RECENT_LIMIT);
    assert_eq!(rows[0].name, "p0");
    assert_eq!(rows[1].name, "p2");
    assert_eq!(rows[0].parent, "/work");
}

#[gpui::test]
fn help_welcome_opens_one_pinned_tab_and_a_second_run_focuses_it(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let run = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("workbench.action.openWalkthrough", window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    };
    run(cx);
    assert_eq!(h.tabs(cx), 1);
    assert!(h.bounds(cx, "welcome-page").is_some());
    run(cx);
    assert_eq!(h.tabs(cx), 1);
    assert!(h.title(cx).contains(strings::TITLE), "{}", h.title(cx));
}

#[test]
fn the_help_menu_lists_welcome_first() {
    let (_, items) = nv_shell::menu_table::MENUS
        .iter()
        .find(|(n, _)| *n == "Help")
        .unwrap();
    assert!(matches!(
        items[0],
        nv_shell::menu_table::Item::Command {
            id: "workbench.action.openWalkthrough",
            ..
        }
    ));
}

#[gpui::test]
fn with_no_recent_folders_the_page_says_so(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.window
        .update(cx, |wb, window, cx| wb.show_welcome(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "welcome-empty-recent").is_some());
    assert!(h.bounds(cx, "welcome-start-0").is_some());
}

#[gpui::test]
fn removing_a_recent_folder_drops_it_from_the_list_and_the_store(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let (a, b) = (h.dir.join("proj-a"), h.dir.join("proj-b"));
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| {
            s.add_recent_folder(a.clone());
            s.add_recent_folder(b.clone());
        })
    });
    h.window
        .update(cx, |wb, window, cx| wb.show_welcome(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "welcome-recent-1").is_some());
    h.click(cx, "welcome-recent-remove-0");
    let left = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .unwrap()
            .recent_folders
            .clone()
    });
    assert_eq!(left, [a]);
    assert!(h.bounds(cx, "welcome-recent-1").is_none());
}

#[gpui::test]
fn the_checkbox_writes_workbench_startup_editor(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{}").unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path.clone()));
    h.window
        .update(cx, |wb, window, cx| wb.show_welcome(window, cx))
        .unwrap();
    cx.run_until_parked();
    let value = |cx: &mut TestAppContext| {
        cx.update(|cx| nv_shell::settings::app_settings(cx).startup_editor)
    };
    assert_eq!(value(cx), nv_settings::StartupEditor::WelcomePage);
    h.click(cx, "welcome-startup-checkbox");
    cx.run_until_parked();
    assert_eq!(value(cx), nv_settings::StartupEditor::None);
    h.click(cx, "welcome-startup-checkbox");
    cx.run_until_parked();
    assert_eq!(value(cx), nv_settings::StartupEditor::WelcomePage);
    // Unchecked, the file says "none"; checked again, the default leaves the file.
    h.click(cx, "welcome-startup-checkbox");
    cx.run_until_parked();
    assert!(std::fs::read_to_string(&path).unwrap().contains("\"none\""));
}

fn page(
    h: &support::Harness,
    cx: &mut TestAppContext,
) -> gpui::Entity<nv_shell::welcome::WelcomePage> {
    h.window
        .update(cx, |wb, _, _| {
            wb.documents
                .iter()
                .filter_map(|d| d.pane.as_ref())
                .find_map(|p| p.view.clone().downcast().ok())
                .expect("a Welcome pane")
        })
        .unwrap()
}

#[gpui::test]
fn the_page_looks_its_data_up_once_until_the_recents_or_keymap_change(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let a = h.dir.join("proj-a");
    cx.update(|cx| nv_shell::folder::update_storage(cx, |s| s.add_recent_folder(a.clone())));
    h.window
        .update(cx, |wb, window, cx| wb.show_welcome(window, cx))
        .unwrap();
    cx.run_until_parked();
    let view = page(&h, cx);
    for _ in 0..10 {
        assert!(h.bounds(cx, "welcome-page").is_some());
    }
    assert_eq!(
        view.read_with(cx, |p, _| p.lookups()),
        1,
        "drawn many times, looked up once"
    );
    cx.update(nv_shell::watermark::bump_keymap_revision);
    assert!(h.bounds(cx, "welcome-page").is_some());
    assert_eq!(
        view.read_with(cx, |p, _| p.lookups()),
        2,
        "a keymap change looks up again"
    );
    cx.update(|cx| nv_shell::folder::update_storage(cx, |s| s.remove_recent(&a)));
    assert!(h.bounds(cx, "welcome-page").is_some());
    assert_eq!(
        view.read_with(cx, |p, _| p.lookups()),
        3,
        "so does the recent list"
    );
}

#[test]
fn a_recent_rows_tooltip_is_its_full_path_not_the_aria_text() {
    let tip = nv_shell::welcome::recent_tooltip(std::path::Path::new("/work/proj"));
    assert_eq!(tip, "/work/proj");
    assert!(!tip.contains("Open folder"));
}

#[gpui::test]
fn the_startup_welcome_is_a_preview_tab_and_help_welcome_is_pinned(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let preview = |h: &support::Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.active_group().tabs()[0].preview)
            .unwrap()
    };
    h.window
        .update(cx, |wb, window, cx| wb.apply_startup_editor(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(
        preview(&h, cx),
        "the startup runner opens it with pinned: false"
    );
    // Help > Welcome pins the open one.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.openWalkthrough", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!preview(&h, cx));
}

#[gpui::test]
fn active_editor_and_resource_scheme_follow_the_kind_of_the_active_tab(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let holds = |h: &support::Harness, cx: &mut TestAppContext, when: &str| {
        let ctx = h.context(cx);
        nv_keymap::WhenExpr::parse(when).unwrap().eval(&ctx)
    };
    let p = h.file("a.rs", "x\n");
    h.open(cx, &p);
    assert!(holds(
        &h,
        cx,
        "activeEditor == 'workbench.editors.files.textFileEditor' && resourceScheme == 'file'"
    ));
    // A pane is not a text file: Compare with Saved and Revert are not enabled on Welcome.
    h.window
        .update(cx, |wb, window, cx| wb.show_welcome(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(holds(
        &h,
        cx,
        "activeEditor == 'gettingStartedPage' && !resourceScheme"
    ));
    assert!(!holds(
        &h,
        cx,
        "activeEditor == 'workbench.editors.files.textFileEditor'"
    ));
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.files.action.compareWithSaved", window, cx)
        })
        .unwrap();
    // A diff tab has its own editor id.
    h.window
        .update(cx, |wb, window, cx| {
            let at = wb
                .groups
                .active_group()
                .tabs()
                .iter()
                .position(|t| wb.doc(t.doc).is_some_and(|d| d.pane.is_none()))
                .unwrap();
            let g = wb.groups.active_index();
            wb.activate(g, at, window, cx);
            wb.run_command("workbench.files.action.compareWithSaved", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(holds(
        &h,
        cx,
        "activeEditor == 'workbench.editors.textDiffEditor'"
    ));
}
