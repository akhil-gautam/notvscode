//! Back, Forward and Last Edit Location: what the history records, what the commands go
//! to, the title bar's arrows and the mouse's back and forward buttons.
use crate::support;

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, NavigationDirection, TestAppContext,
    VisualTestContext,
};
use nv_workspace::OpenMode;
use support::{Harness, setup};

fn open_all(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    for name in names {
        let path = h.file(name, &lines(40));
        h.window
            .update(cx, |wb, window, cx| {
                wb.open_path_with(path, OpenMode::Pinned, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    }
}

fn lines(n: u32) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn active(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .map(|d| d.file_name())
                .unwrap_or_default()
        })
        .unwrap()
}

/// The 1-based line of the active editor's cursor.
fn cursor_line(h: &Harness, cx: &mut TestAppContext) -> u32 {
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view()
                .unwrap()
                .read(cx)
                .editor()
                .cursor_position()
                .0
        })
        .unwrap()
}

/// `(selections, edits, navigations)` lengths.
fn stack_lens(h: &Harness, cx: &mut TestAppContext) -> (usize, usize, usize) {
    h.window
        .update(cx, |wb, _, _| {
            (
                wb.nav.selections.len(),
                wb.nav.edits.len(),
                wb.nav.navigations.len(),
            )
        })
        .unwrap()
}

fn can(h: &Harness, cx: &mut TestAppContext) -> (bool, bool) {
    h.window
        .update(cx, |wb, _, _| (wb.can_go_back(), wb.can_go_forward()))
        .unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn back_goes_to_the_previous_file_and_forward_returns(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "b.txt");
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "a.txt");
    keys(&h, cx, "ctrl-shift--");
    assert_eq!(active(&h, cx), "b.txt");
}

#[gpui::test]
fn back_returns_to_the_cursor_position_it_left(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    // Go to line 30 (a jump), then leave for another file.
    keys(&h, cx, "ctrl-g");
    cx.simulate_input(h.any, "30");
    keys(&h, cx, "enter");
    assert_eq!(cursor_line(&h, cx), 30);
    open_all(&h, cx, &["b.txt"]);
    assert_eq!(cursor_line(&h, cx), 1);
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "a.txt");
    assert_eq!(cursor_line(&h, cx), 30);
}

#[gpui::test]
fn a_jump_keeps_where_it_came_from(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "ctrl-g");
    cx.simulate_input(h.any, "30");
    keys(&h, cx, "enter");
    // One file, two places: back goes to line 1 and forward to line 30.
    keys(&h, cx, "ctrl--");
    assert_eq!(cursor_line(&h, cx), 1);
    keys(&h, cx, "ctrl-shift--");
    assert_eq!(cursor_line(&h, cx), 30);
}

#[gpui::test]
fn back_after_closing_the_file_opens_it_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "cmd-w");
    assert_eq!(active(&h, cx), "b.txt");
    assert_eq!(h.tabs(cx), 2, "c.txt is closed");
    // The history kept c.txt as a file: Back from b.txt goes to it and opens it again.
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "c.txt");
    assert_eq!(h.tabs(cx), 3);
}

/// The Explorer opens files as previews, each replacing the last: the history still has them.
#[gpui::test]
fn back_walks_through_preview_tabs(cx: &mut TestAppContext) {
    let h = setup(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        let p = h.file(name, &lines(40));
        h.window
            .update(cx, |wb, window, cx| {
                wb.open_path_with(p, OpenMode::Preview, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    }
    assert_eq!(h.tabs(cx), 1, "each preview replaced the last");
    assert_eq!(active(&h, cx), "c.txt");
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "b.txt");
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "a.txt");
    keys(&h, cx, "ctrl-shift--");
    assert_eq!(active(&h, cx), "b.txt");
}

#[gpui::test]
fn back_to_a_reopened_file_returns_to_its_cursor_line(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "ctrl-g");
    cx.simulate_input(h.any, "30");
    keys(&h, cx, "enter");
    open_all(&h, cx, &["b.txt"]);
    // Close a.txt without leaving b.txt: click its tab, close it, and come back to b.txt.
    h.click(cx, "tab-0");
    keys(&h, cx, "cmd-w");
    assert_eq!(h.tabs(cx), 1);
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "a.txt");
    assert_eq!(cursor_line(&h, cx), 30);
}

#[gpui::test]
fn a_deleted_file_leaves_the_history(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "cmd-w");
    keys(&h, cx, "cmd-w");
    assert_eq!(active(&h, cx), "a.txt");
    let named = |h: &Harness, cx: &mut TestAppContext, file: &str| {
        h.window
            .update(cx, |wb, _, _| wb.nav_entry_paths())
            .unwrap()
            .iter()
            .any(|p| p.as_ref().is_some_and(|p| p.ends_with(file)))
    };
    assert!(named(&h, cx, "c.txt"), "a closed tab keeps its entries");
    std::fs::remove_file(h.dir.join("c.txt")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[h.dir.join("c.txt")], false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let paths = h
        .window
        .update(cx, |wb, _, _| wb.nav_entry_paths())
        .unwrap();
    assert!(
        paths
            .iter()
            .all(|p| p.as_ref().is_none_or(|p| !p.ends_with("c.txt"))),
        "{paths:?}"
    );
    assert!(
        paths
            .iter()
            .any(|p| p.as_ref().is_some_and(|p| p.ends_with("b.txt")))
    );
}

#[gpui::test]
fn a_renamed_file_keeps_its_entries(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-w");
    let from = h.dir.join("b.txt");
    let key = std::fs::canonicalize(&from).unwrap();
    let to = h.dir.join("renamed.txt");
    std::fs::rename(&from, &to).unwrap();
    h.window
        .update(cx, |wb, _, _| wb.nav_path_renamed(&from, &key, &to))
        .unwrap();
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "renamed.txt");
}

#[gpui::test]
fn back_into_a_group_that_was_closed_skips_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-\\");
    open_all(&h, cx, &["c.txt"]);
    assert_eq!(h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(), 2);
    run(&h, cx, "workbench.action.closeGroup");
    assert_eq!(h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(), 1);
    keys(&h, cx, "ctrl--");
    assert_eq!(active(&h, cx), "a.txt");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(),
        1,
        "no group came back"
    );
}

#[gpui::test]
fn typing_does_not_flood_the_stack(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    cx.simulate_input(h.any, &"x".repeat(200));
    cx.run_until_parked();
    let (selections, edits, _) = stack_lens(&h, cx);
    assert_eq!((selections, edits), (1, 1));
}

#[gpui::test]
fn moving_the_cursor_a_few_lines_replaces_the_entry(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "down down down");
    assert_eq!(cursor_line(&h, cx), 4);
    assert_eq!(stack_lens(&h, cx).0, 1);
    // Far away it adds one.
    keys(&h, cx, "cmd-down");
    assert_eq!(stack_lens(&h, cx).0, 2);
}

#[gpui::test]
fn forward_entries_are_dropped_after_a_new_navigation(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "ctrl--");
    assert_eq!(can(&h, cx), (true, true));
    open_all(&h, cx, &["d.txt"]);
    assert_eq!(can(&h, cx), (true, false));
}

#[gpui::test]
fn go_to_last_edit_location_returns_to_the_edit(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "down down");
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    assert_eq!(cursor_line(&h, cx), 3);
    open_all(&h, cx, &["b.txt", "c.txt"]);
    keys(
        &h,
        cx,
        "down down down down down down down down down down down down down down",
    );
    keys(&h, cx, "cmd-k cmd-q");
    assert_eq!(active(&h, cx), "a.txt");
    assert_eq!(cursor_line(&h, cx), 3);
}

#[gpui::test]
fn the_can_navigate_context_keys_follow_the_stacks(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(!h.context_true(cx, "canNavigateBack"));
    assert!(!h.context_true(cx, "canNavigateForward"));
    open_all(&h, cx, &["a.txt"]);
    assert!(!h.context_true(cx, "canNavigateBack"));
    open_all(&h, cx, &["b.txt"]);
    assert!(h.context_true(cx, "canNavigateBack"));
    assert!(!h.context_true(cx, "canNavigateForward"));
    keys(&h, cx, "ctrl--");
    assert!(h.context_true(cx, "canNavigateForward"));
    assert!(!h.context_true(cx, "canNavigateToLastEditLocation"));
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    assert!(h.context_true(cx, "canNavigateToLastEditLocation"));
    // Every key the history writes is false or true, never missing, so a `when` can test it.
    for key in [
        "canNavigateBackInNavigationLocations",
        "canNavigateForwardInNavigationLocations",
        "canNavigateToLastNavigationLocation",
        "canNavigateBackInEditLocations",
        "canNavigateForwardInEditLocations",
        "canReopenClosedEditor",
    ] {
        assert!(
            h.context(cx).get(key).is_some(),
            "{key} is set by the history"
        );
    }
}

#[gpui::test]
fn the_title_bar_arrows_enable_with_history(cx: &mut TestAppContext) {
    let h = setup(cx);
    let enabled = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.title_nav_enabled())
            .unwrap()
    };
    assert!(h.bounds(cx, "title-back").is_some());
    assert!(h.bounds(cx, "title-forward").is_some());
    assert_eq!(enabled(&h, cx), (false, false));
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    assert_eq!(enabled(&h, cx), (true, false));
    keys(&h, cx, "ctrl--");
    assert_eq!(enabled(&h, cx), (true, true));
    keys(&h, cx, "ctrl--");
    assert_eq!(enabled(&h, cx), (false, true));
}

#[gpui::test]
fn clicking_the_title_bar_arrows_navigates(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    h.click(cx, "title-back");
    assert_eq!(active(&h, cx), "a.txt");
    h.click(cx, "title-forward");
    assert_eq!(active(&h, cx), "b.txt");
    // Disabled, the arrow does nothing.
    h.click(cx, "title-forward");
    assert_eq!(active(&h, cx), "b.txt");
}

fn mouse_press(h: &Harness, cx: &mut TestAppContext, direction: NavigationDirection) {
    let at = h.bounds(cx, "editor-card").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Navigate(direction),
        click_count: 1,
        first_mouse: false,
    });
    vcx.run_until_parked();
}

fn mouse_button(h: &Harness, cx: &mut TestAppContext, direction: NavigationDirection) {
    let at = h.bounds(cx, "editor-card").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Navigate(direction),
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(MouseUpEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Navigate(direction),
        click_count: 1,
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn mouse_back_and_forward_buttons_navigate(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    mouse_button(&h, cx, NavigationDirection::Back);
    assert_eq!(active(&h, cx), "a.txt");
    mouse_button(&h, cx, NavigationDirection::Forward);
    assert_eq!(active(&h, cx), "b.txt");
}

#[gpui::test]
fn the_navigation_control_setting_hides_the_title_bar_arrows(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(h.bounds(cx, "title-back").is_some());
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "workbench.navigationControl.enabled": false }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    assert!(h.bounds(cx, "title-back").is_none());
    assert!(h.bounds(cx, "title-forward").is_none());
    assert!(
        h.bounds(cx, "command-center").is_some(),
        "the rest of the title bar stays"
    );
}

#[gpui::test]
fn the_mouse_buttons_navigate_on_press_and_once(cx: &mut TestAppContext) {
    // The bundle's workbench handles the button's mousedown and stops it; releasing does
    // nothing more.
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    mouse_press(&h, cx, NavigationDirection::Back);
    assert_eq!(active(&h, cx), "b.txt", "pressed, not released");
    mouse_button(&h, cx, NavigationDirection::Back);
    assert_eq!(active(&h, cx), "a.txt", "one step per click");
}

#[gpui::test]
fn mouse_buttons_do_nothing_when_the_setting_is_off(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{ "workbench.editor.mouseBackForwardToNavigate": false }"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    open_all(&h, cx, &["a.txt", "b.txt"]);
    mouse_button(&h, cx, NavigationDirection::Back);
    assert_eq!(active(&h, cx), "b.txt");
}

#[gpui::test]
fn ctrl_minus_and_ctrl_shift_minus_resolve_to_back_and_forward(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert_eq!(h.resolves(cx, "ctrl--"), None, "nowhere to go back to");
    open_all(&h, cx, &["a.txt", "b.txt"]);
    assert_eq!(
        h.resolves(cx, "ctrl--").as_deref(),
        Some("workbench.action.navigateBack")
    );
    keys(&h, cx, "ctrl--");
    assert_eq!(
        h.resolves(cx, "ctrl-shift--").as_deref(),
        Some("workbench.action.navigateForward")
    );
}

#[gpui::test]
fn the_navigation_stack_commands_exist_with_the_bundles_titles(cx: &mut TestAppContext) {
    let _h = setup(cx);
    let registry = cx.update(|cx| {
        [
            "workbench.action.navigateBack",
            "workbench.action.navigateForward",
            "workbench.action.navigateLast",
            "workbench.action.navigateToLastEditLocation",
            "workbench.action.navigateBackInEditLocations",
            "workbench.action.navigateForwardInEditLocations",
            "workbench.action.navigatePreviousInEditLocations",
            "workbench.action.navigateBackInNavigationLocations",
            "workbench.action.navigateForwardInNavigationLocations",
            "workbench.action.navigatePreviousInNavigationLocations",
            "workbench.action.navigateToLastNavigationLocation",
        ]
        .map(|id| cx.global::<nv_shell::Commands>().0.contains(id))
    });
    assert!(registry.iter().all(|r| *r), "{registry:?}");
}

#[gpui::test]
fn a_nearby_goto_line_is_a_jump_that_back_returns_from(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "ctrl-g");
    cx.simulate_input(h.any, "5");
    keys(&h, cx, "enter");
    assert_eq!(cursor_line(&h, cx), 5);
    // Line 5 is near line 1, but a jump still adds an entry and fills the navigations stack.
    let (selections, _, navigations) = stack_lens(&h, cx);
    assert_eq!((selections, navigations), (2, 2));
    keys(&h, cx, "ctrl--");
    assert_eq!(cursor_line(&h, cx), 1);
}

#[gpui::test]
fn a_nearby_file_line_open_is_a_navigation(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("lib.rs"), lines(40)).unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("lib.rs"));
    // `lib.rs:5` is near line 1, but opening a location is a Navigation: it adds an entry.
    keys(&h, cx, "cmd-p");
    cx.simulate_input(h.any, "lib.rs:5");
    keys(&h, cx, "enter");
    assert_eq!(cursor_line(&h, cx), 5);
    let (selections, _, navigations) = stack_lens(&h, cx);
    assert_eq!((selections, navigations), (2, 1));
    keys(&h, cx, "ctrl--");
    assert_eq!(cursor_line(&h, cx), 1);
}

#[gpui::test]
fn a_jump_that_moves_nothing_does_not_taint_the_next_keystroke(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "ctrl-g");
    cx.simulate_input(h.any, "1");
    keys(&h, cx, "enter");
    assert_eq!(stack_lens(&h, cx).0, 1);
    // A plain move of three lines is the user's: it replaces the entry.
    keys(&h, cx, "down down down");
    assert_eq!(stack_lens(&h, cx).0, 1);
}
