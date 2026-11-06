//! Workspace work that finishes while the app is busy. AppKit runs the main queue inside
//! nested run loops (an activation, a window animation) while gpui is updating the app; a
//! task's update then finds the app borrowed. It must not panic or be dropped: what it had
//! to do happens a frame later. Each test lets the work finish inside an update of the
//! window, which is exactly that.
use crate::support;

use gpui::TestAppContext;
use nv_shell::{ThemeGlobal, search_view::SEARCH_ON_TYPE_DELAY, theme_picker::PREVIEW_DELAY};
use std::time::Duration;
use support::{Harness, setup};

fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("docs")).unwrap();
    for (f, text) in [("docs/guide.md", "# guide\n"), ("notes.md", "a needle\n")] {
        std::fs::write(ws.join(f), text).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

/// Lets `by` pass inside an update of the window, running what becomes due then.
pub(crate) fn elapse_while_busy(h: &Harness, cx: &mut TestAppContext, by: Duration) {
    h.window
        .update(cx, |_, _, cx| {
            cx.background_executor().advance_clock(by);
            cx.background_executor().run_until_parked();
        })
        .unwrap();
}

/// A frame later, when the app is free again.
pub(crate) fn next_frame(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
}

fn root_rows(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let rows = wb
                .explorer
                .as_ref()
                .map(|e| e.tree.rows())
                .unwrap_or_default();
            rows.iter()
                .filter(|r| r.depth == 0)
                .map(|r| r.name.clone())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_folder_listing_that_finds_the_app_busy_still_shows(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::write(ws.join("new.md"), "").unwrap();
    let changed = vec![ws.join("new.md")];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx);
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    next_frame(cx);
    assert_eq!(root_rows(&h, cx), ["docs", "new.md", "notes.md"]);
}

#[gpui::test]
fn a_delete_confirmed_while_the_app_is_busy_still_deletes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_mut().unwrap();
            let docs = e.tree.root().join("docs");
            e.tree.select(&docs);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "alt-cmd-backspace");
    assert!(cx.pending_prompt().is_some_and(|p| p.0.contains("'docs'")));
    cx.simulate_prompt_answer("Delete");
    elapse_while_busy(&h, cx, Duration::ZERO);
    next_frame(cx);
    assert!(!ws.join("docs").exists());
    assert_eq!(root_rows(&h, cx), ["notes.md"]);
}

#[gpui::test]
fn a_search_on_type_that_finds_the_app_busy_still_searches(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.simulate_input(h.any, "needle");
    elapse_while_busy(&h, cx, SEARCH_ON_TYPE_DELAY);
    next_frame(cx);
    let matches = h
        .window
        .update(cx, |wb, _, _| {
            wb.search.as_ref()?.summary.map(|s| s.matches)
        })
        .unwrap();
    assert_eq!(matches, Some(1));
}

#[gpui::test]
fn a_theme_preview_that_finds_the_app_busy_still_previews(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_keystrokes(h.any, "down");
    elapse_while_busy(&h, cx, PREVIEW_DELAY);
    next_frame(cx);
    let theme = cx.update(|cx| cx.global::<ThemeGlobal>().0.name.clone());
    assert_eq!(theme, "Dark Modern");
}

#[gpui::test]
fn an_auto_save_that_finds_the_app_busy_still_saves(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "files.autoSave": "afterDelay" }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let a = h.file("a.txt", "hello\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "well ");
    elapse_while_busy(&h, cx, Duration::from_secs(1));
    next_frame(cx);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "well hello\n");
}

#[gpui::test]
fn a_settings_change_with_no_window_and_a_busy_app_waits_for_a_window(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "{}").unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    std::fs::write(&path, r#"{ "workbench.colorTheme": "Light Modern" }"#).unwrap();
    // The watch fires while the app is busy and before any window opened (startup).
    cx.update(|cx| {
        nv_shell::settings::simulate_settings_change(cx, nv_shell::reload_user_settings);
        cx.background_executor().run_until_parked();
    });
    next_frame(cx);
    let theme = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ThemeGlobal>().0.name.clone());
    assert_eq!(theme(cx), "Dark 2026");
    // It runs once a window opens.
    let _h = setup(cx);
    next_frame(cx);
    assert_eq!(theme(cx), "Light Modern");
}
