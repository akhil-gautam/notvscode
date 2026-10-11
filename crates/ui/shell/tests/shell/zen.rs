//! Zen Mode and the activity bar's visibility. Behaviour from VS Code 1.141.0's
//! `Layout.toggleZenMode` and `ZEN_MODE_EXIT_INFO` (`workbench.desktop.main.js`).
use crate::support;

use gpui::{TestAppContext, VisualTestContext, px, size};
use nv_settings::SettingsStore;
use nv_shell::{
    layout::{ACTIVITY_BAR_WIDTH, ActivityBarLocation},
    tab_modes::ShowTabs,
    zen::ZenSettings,
};
use serde_json::json;
use support::{Harness, setup};

#[test]
fn zen_settings_default_to_the_bundle_values() {
    let z = ZenSettings::read(&SettingsStore::new());
    assert!(z.full_screen && z.center_layout && z.hide_status_bar && z.hide_activity_bar);
    assert!(z.hide_line_numbers && z.restore && z.silent_notifications);
    assert_eq!(z.show_tabs, ShowTabs::Multiple);
}

fn store(text: &str) -> SettingsStore {
    let mut s = SettingsStore::new();
    s.set_user(Some(text)).unwrap();
    s
}

#[test]
fn a_wrong_type_falls_back_to_the_default() {
    let z = ZenSettings::read(&store(
        r#"{"zenMode.fullScreen": "yes", "zenMode.showTabs": 5, "zenMode.hideStatusBar": false}"#,
    ));
    assert!(z.full_screen);
    assert_eq!(z.show_tabs, ShowTabs::Multiple);
    assert!(!z.hide_status_bar);
}

#[test]
fn the_old_hide_tabs_setting_migrates_to_single() {
    let z = ZenSettings::read(&store(r#"{"zenMode.hideTabs": true}"#));
    assert_eq!(z.show_tabs, ShowTabs::Single);
    let z = ZenSettings::read(&store(
        r#"{"zenMode.hideTabs": true, "zenMode.showTabs": "none"}"#,
    ));
    assert_eq!(z.show_tabs, ShowTabs::None);
}

#[test]
fn show_tabs_parses_strings_and_the_old_booleans() {
    let p = |v: serde_json::Value| ShowTabs::parse(Some(&v));
    assert_eq!(p(json!("single")), ShowTabs::Single);
    assert_eq!(p(json!("none")), ShowTabs::None);
    assert_eq!(p(json!("multiple")), ShowTabs::Multiple);
    assert_eq!(p(json!(true)), ShowTabs::Multiple);
    assert_eq!(p(json!(false)), ShowTabs::Single);
    assert_eq!(p(json!("bogus")), ShowTabs::Multiple);
    assert_eq!(ShowTabs::parse(None), ShowTabs::Multiple);
    for mode in [ShowTabs::Multiple, ShowTabs::Single, ShowTabs::None] {
        assert_eq!(ShowTabs::parse(Some(&json!(mode.as_str()))), mode);
    }
}

#[test]
fn activity_bar_location_parses_the_four_values_and_defaults() {
    let p = |v: serde_json::Value| ActivityBarLocation::parse(Some(&v));
    assert_eq!(p(json!("default")), ActivityBarLocation::Default);
    assert_eq!(p(json!("top")), ActivityBarLocation::Top);
    assert_eq!(p(json!("bottom")), ActivityBarLocation::Bottom);
    assert_eq!(p(json!("hidden")), ActivityBarLocation::Hidden);
    assert_eq!(p(json!("left")), ActivityBarLocation::Default);
    assert_eq!(p(json!(null)), ActivityBarLocation::Default);
    assert_eq!(p(json!(3)), ActivityBarLocation::Default);
    assert_eq!(
        ActivityBarLocation::parse(None),
        ActivityBarLocation::Default
    );
    for l in [
        ActivityBarLocation::Default,
        ActivityBarLocation::Top,
        ActivityBarLocation::Bottom,
        ActivityBarLocation::Hidden,
    ] {
        assert_eq!(ActivityBarLocation::parse(Some(&json!(l.as_str()))), l);
    }
}

// ---- window tests ----

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn set(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_a(h: &Harness, cx: &mut TestAppContext) {
    let path = h.file("a.txt", "a");
    h.open(cx, &path);
}

fn full(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |_, window, _| window.is_fullscreen())
        .unwrap()
}

fn dnd(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.notifications().do_not_disturb())
        .unwrap()
}

/// (side bar, panel, secondary side bar) visible.
fn parts(h: &Harness, cx: &mut TestAppContext) -> (bool, bool, bool) {
    h.window
        .update(cx, |wb, _, _| {
            (wb.sidebar_visible, wb.panel_visible, wb.aux_visible)
        })
        .unwrap()
}

fn centered(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window.update(cx, |wb, _, _| wb.centered_flag()).unwrap()
}

fn drawn(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> bool {
    h.bounds(cx, selector).is_some()
}

fn status_shown(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.status_bar_shown())
        .unwrap()
}

fn card_height(h: &Harness, cx: &mut TestAppContext) -> f32 {
    f32::from(h.bounds(cx, "editor-card").unwrap().size.height)
}

fn card_width(h: &Harness, cx: &mut TestAppContext) -> f32 {
    f32::from(h.bounds(cx, "editor-card").unwrap().size.width)
}

fn show_all_parts(h: &Harness, cx: &mut TestAppContext) {
    run(h, cx, "workbench.action.togglePanel");
    assert_eq!(parts(h, cx), (true, true, true));
}

#[gpui::test]
fn cmd_k_z_enters_zen_mode_and_hides_every_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    show_all_parts(&h, cx);
    assert!(drawn(&h, cx, "activity-bar") && drawn(&h, cx, "status-bar"));
    // (The terminal that opened with the panel has the focus and keeps Cmd+K for itself.)
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    cx.simulate_keystrokes(h.any, "cmd-k z");
    assert!(h.context_true(cx, "inZenMode"));
    assert_eq!(parts(&h, cx), (false, false, false));
    assert!(!drawn(&h, cx, "activity-bar"));
    assert!(!drawn(&h, cx, "status-bar"));
    assert!(full(&h, cx));
    assert!(centered(&h, cx));
    assert!(dnd(&h, cx));
}

#[gpui::test]
fn escape_escape_leaves_zen_mode_and_restores_exactly_what_was_visible(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleAuxiliaryBar");
    assert_eq!(parts(&h, cx), (true, false, false));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(h.context_true(cx, "inZenMode"));
    // A single escape does not leave.
    cx.simulate_keystrokes(h.any, "escape");
    assert!(h.context_true(cx, "inZenMode"));
    cx.simulate_keystrokes(h.any, "escape escape");
    assert!(!h.context_true(cx, "inZenMode"));
    assert_eq!(parts(&h, cx), (true, false, false));
    assert!(drawn(&h, cx, "activity-bar") && drawn(&h, cx, "status-bar"));
    assert!(!full(&h, cx));
    assert!(!centered(&h, cx));
    assert!(!dnd(&h, cx));
}

#[gpui::test]
fn zen_mode_leaves_a_layout_that_was_already_centered_centered(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    h.window
        .update(cx, |wb, _, _| {
            wb.centered_layout.left_ratio = 0.25;
            wb.centered_layout.right_ratio = 0.25;
        })
        .unwrap();
    let before = h.window.update(cx, |wb, _, _| wb.centered_layout).unwrap();
    run(&h, cx, "workbench.action.toggleZenMode");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(centered(&h, cx), "still centered");
    let after = h.window.update(cx, |wb, _, _| wb.centered_layout).unwrap();
    assert_eq!(before, after, "the margins did not change");
}

#[gpui::test]
fn zen_mode_does_not_leave_full_screen_when_it_was_not_the_one_that_entered_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleFullScreen");
    assert!(full(&h, cx));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(full(&h, cx), "already full screen: zen does not toggle it");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(full(&h, cx), "and does not leave it");
}

/// The window's own fullscreen change (the green button, the OS): the platform toggles and
/// reports a resize, as macOS does.
fn leave_full_screen_from_the_os(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |_, window, _| window.toggle_fullscreen())
        .unwrap();
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(1200.), px(800.)));
    cx.run_until_parked();
}

#[gpui::test]
fn leaving_full_screen_while_zen_entered_it_leaves_zen_mode(cx: &mut TestAppContext) {
    // Bundle `onFullscreenChanged`: `transitionedToFullScreen && isZenModeActive() &&
    // toggleZenMode()`.
    let h = setup(cx);
    open_a(&h, cx);
    let before = parts(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(full(&h, cx) && h.context_true(cx, "inZenMode"));
    run(&h, cx, "workbench.action.toggleFullScreen");
    assert!(!full(&h, cx));
    assert!(!h.context_true(cx, "inZenMode"), "Zen Mode is left");
    assert_eq!(parts(&h, cx), before, "and the parts are back");
    assert!(!centered(&h, cx), "and the layout is not centered");
}

#[gpui::test]
fn the_os_leaving_full_screen_also_leaves_zen_mode(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    let before = parts(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(full(&h, cx));
    leave_full_screen_from_the_os(&h, cx);
    assert!(!full(&h, cx));
    assert!(!h.context_true(cx, "inZenMode"));
    assert_eq!(parts(&h, cx), before);
    assert!(!h.context_true(cx, "isFullscreen"));
}

#[gpui::test]
fn leaving_full_screen_keeps_zen_mode_that_did_not_enter_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleFullScreen");
    run(&h, cx, "workbench.action.toggleZenMode");
    leave_full_screen_from_the_os(&h, cx);
    assert!(!full(&h, cx));
    assert!(h.context_true(cx, "inZenMode"), "full screen was not Zen's");
}

#[gpui::test]
fn zen_mode_keeps_do_not_disturb_that_was_already_on(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    h.window
        .update(cx, |wb, _, cx| wb.set_do_not_disturb(true, cx))
        .unwrap();
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(dnd(&h, cx));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(dnd(&h, cx), "it was the user's, not zen's");
    // With silentNotifications off zen leaves the filter alone.
    h.window
        .update(cx, |wb, _, cx| wb.set_do_not_disturb(false, cx))
        .unwrap();
    set(&h, cx, r#"{"zenMode.silentNotifications": false}"#);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!dnd(&h, cx));
    run(&h, cx, "workbench.action.toggleZenMode");
}

#[gpui::test]
fn a_status_bar_the_user_hid_stays_hidden_after_zen_mode(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleStatusbarVisibility");
    assert!(!status_shown(&h, cx));
    let before = card_height(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!status_shown(&h, cx));
    assert!(!drawn(&h, cx, "status-bar"));
    assert!((card_height(&h, cx) - before).abs() < 0.5);
}

#[gpui::test]
fn each_zen_setting_off_keeps_its_part_visible(cx: &mut TestAppContext) {
    type Check = fn(&Harness, &mut TestAppContext) -> bool;
    let table: [(&str, Check); 5] = [
        ("zenMode.hideStatusBar", |h, cx| drawn(h, cx, "status-bar")),
        ("zenMode.hideActivityBar", |h, cx| {
            drawn(h, cx, "activity-bar")
        }),
        ("zenMode.fullScreen", |h, cx| !full(h, cx)),
        ("zenMode.centerLayout", |h, cx| !centered(h, cx)),
        ("zenMode.silentNotifications", |h, cx| !dnd(h, cx)),
    ];
    for (key, check) in table {
        let h = setup(cx);
        open_a(&h, cx);
        set(&h, cx, &format!(r#"{{"{key}": false}}"#));
        run(&h, cx, "workbench.action.toggleZenMode");
        assert!(h.context_true(cx, "inZenMode"), "{key}");
        assert!(check(&h, cx), "{key} = false keeps its part");
        run(&h, cx, "workbench.action.toggleZenMode");
    }
}

#[gpui::test]
fn changing_a_zen_setting_while_in_zen_mode_applies_at_once(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!drawn(&h, cx, "status-bar"));
    set(&h, cx, r#"{"zenMode.hideStatusBar": false}"#);
    assert!(drawn(&h, cx, "status-bar"), "the status bar returns");
    set(
        &h,
        cx,
        r#"{"zenMode.hideStatusBar": false, "zenMode.centerLayout": false}"#,
    );
    assert!(!h.window.update(cx, |wb, _, _| wb.is_centered()).unwrap());
    set(
        &h,
        cx,
        r#"{"zenMode.hideStatusBar": false, "zenMode.centerLayout": false, "zenMode.hideActivityBar": false}"#,
    );
    assert!(drawn(&h, cx, "activity-bar"), "the activity bar returns");
    set(&h, cx, "{}");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!h.context_true(cx, "inZenMode"));
    assert_eq!(parts(&h, cx), (true, false, true));
    assert!(drawn(&h, cx, "activity-bar") && drawn(&h, cx, "status-bar"));
}

#[gpui::test]
fn toggling_the_status_bar_inside_zen_mode_shows_it_and_exit_keeps_the_users_choice(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!drawn(&h, cx, "status-bar"));
    run(&h, cx, "workbench.action.toggleStatusbarVisibility");
    assert!(drawn(&h, cx, "status-bar"));
    assert!(status_shown(&h, cx));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(drawn(&h, cx, "status-bar"), "the user's choice is shown");
    // Inside zen again, showing it and hiding it again by the toggle is the user's choice.
    run(&h, cx, "workbench.action.toggleZenMode");
    run(&h, cx, "workbench.action.toggleStatusbarVisibility");
    assert!(status_shown(&h, cx));
    run(&h, cx, "workbench.action.toggleStatusbarVisibility");
    assert!(!status_shown(&h, cx));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!status_shown(&h, cx), "the user hid it last");
}

#[gpui::test]
fn zen_mode_hides_line_numbers_through_the_seam(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    let seam = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.zen_hides_line_numbers())
            .unwrap()
    };
    assert!(!seam(cx));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(seam(cx));
    set(&h, cx, r#"{"zenMode.hideLineNumbers": false}"#);
    assert!(!seam(cx));
    set(&h, cx, "{}");
    assert!(seam(cx));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!seam(cx));
}

/// `toggleZenMode`: `hideLineNumbers && n("off")`; the editors' gutters lose their line numbers
/// while Zen Mode is on, follow `zenMode.hideLineNumbers` live, and get them back on leave.
#[gpui::test]
fn zen_mode_turns_the_line_numbers_of_every_editor_off(cx: &mut TestAppContext) {
    use nv_settings::LineNumbers;
    let h = setup(cx);
    open_a(&h, cx);
    let numbers = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.documents
                    .iter()
                    .flat_map(|d| d.views().map(|(_, v)| v.clone()).collect::<Vec<_>>())
                    .map(|v| v.read(cx).style().display.line_numbers)
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    assert!(numbers(cx).iter().all(|n| *n == LineNumbers::On));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(numbers(cx).iter().all(|n| *n == LineNumbers::Off));
    set(&h, cx, r#"{"zenMode.hideLineNumbers": false}"#);
    assert!(numbers(cx).iter().all(|n| *n == LineNumbers::On));
    set(&h, cx, "{}");
    assert!(numbers(cx).iter().all(|n| *n == LineNumbers::Off));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(numbers(cx).iter().all(|n| *n == LineNumbers::On));
}

/// A workbench made in a window that is already full screen starts with `isFullscreen` set.
#[gpui::test]
fn a_workbench_created_in_a_full_screen_window_knows_it(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    let h = setup(cx);
    h.window
        .update(cx, |_, window, _| window.toggle_fullscreen())
        .unwrap();
    let fresh = h
        .window
        .update(cx, |_, window, cx| {
            let wb = cx.new(|cx| nv_shell::Workbench::new(window, cx));
            wb.read(cx).context(cx).is_true("isFullscreen")
        })
        .unwrap();
    assert!(fresh);
}

#[gpui::test]
fn the_focused_part_is_focused_again_after_zen_mode(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-e");
    assert!(h.context_true(cx, "sideBarFocus"));
    run(&h, cx, "workbench.action.toggleZenMode");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(h.context_true(cx, "sideBarFocus"), "the Explorer again");
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    assert!(h.context_true(cx, "editorTextFocus"));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(h.context_true(cx, "editorTextFocus"), "inside zen too");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(h.context_true(cx, "editorTextFocus"));
    // A part that is hidden when zen ends (a restored zen re-shows nothing) falls back to
    // the editor.
    cx.simulate_keystrokes(h.any, "cmd-shift-e");
    assert!(h.context_true(cx, "sideBarFocus"));
    h.window
        .update(cx, |wb, window, cx| wb.restore_zen_mode(None, window, cx))
        .unwrap();
    cx.run_until_parked();
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!parts(&h, cx).0, "the side bar stayed hidden");
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn restore_zen_mode_without_stored_info_enters_and_exits_re_showing_nothing(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_a(&h, cx);
    h.window
        .update(cx, |wb, window, cx| wb.restore_zen_mode(None, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(h.context_true(cx, "inZenMode"));
    assert_eq!(parts(&h, cx), (false, false, false));
    assert!(full(&h, cx), "full screen is entered");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!h.context_true(cx, "inZenMode"));
    assert_eq!(parts(&h, cx), (false, false, false), "nothing was recorded");
    assert!(centered(&h, cx), "centered stays on");
    assert!(full(&h, cx), "full screen is not toggled back off");
}

#[gpui::test]
fn a_restored_zen_mode_keeps_the_exit_info_and_leaving_it_shows_the_parts_again(
    cx: &mut TestAppContext,
) {
    // Bundle `ZEN_MODE_EXIT_INFO` is persisted in the workspace state and read back by
    // `toggleZenMode(false, true)`: Zen Mode that survives a restart still knows what to show.
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.togglePanel");
    let before = parts(&h, cx);
    assert_eq!(before, (true, true, true));
    run(&h, cx, "workbench.action.toggleZenMode");
    // What the session file would hold: through JSON, as 7C writes it.
    let saved = h.window.update(cx, |wb, _, _| wb.layout_state()).unwrap();
    assert!(saved.zen.is_some(), "the exit info is in the layout state");
    let saved: nv_workspace::session::LayoutSession =
        serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    // A fresh window in the same state.
    run(&h, cx, "workbench.action.toggleZenMode");
    h.window
        .update(cx, |wb, window, cx| {
            let ws = nv_workspace::session::WindowSession {
                layout: saved,
                ..Default::default()
            };
            wb.restore_session(ws, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.context_true(cx, "inZenMode"),
        "the window starts in Zen Mode"
    );
    assert_eq!(parts(&h, cx), (false, false, false));
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.zen_exit_info())
            .unwrap()
            .map(|e| (e.was_sidebar, e.was_panel, e.was_aux)),
        Some((true, true, true)),
        "the stored exit info came back"
    );
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(!h.context_true(cx, "inZenMode"));
    assert_eq!(
        parts(&h, cx),
        before,
        "the parts shown before Zen Mode are back"
    );
}

#[gpui::test]
fn a_saved_zen_mode_with_restore_off_does_not_start_in_it_but_shows_the_parts(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    let saved = h.window.update(cx, |wb, _, _| wb.layout_state()).unwrap();
    run(&h, cx, "workbench.action.toggleZenMode");
    set(&h, cx, r#"{"zenMode.restore": false}"#);
    h.window
        .update(cx, |wb, window, cx| {
            let ws = nv_workspace::session::WindowSession {
                layout: saved,
                ..Default::default()
            };
            wb.restore_session(ws, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!h.context_true(cx, "inZenMode"));
    assert!(parts(&h, cx).0, "the side bar is not left hidden for good");
}

/// `zenMode.restore` off: the saved Zen Mode runs the whole exit (`toggleZenMode` leaving):
/// Do Not Disturb goes off and full screen is left, not only the parts shown again.
#[gpui::test]
fn a_saved_zen_mode_with_restore_off_runs_the_full_exit(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    let saved = h.window.update(cx, |wb, _, _| wb.layout_state()).unwrap();
    assert!(
        saved
            .zen
            .as_ref()
            .is_some_and(|z| z.handle_notification_do_not_disturb && z.transitioned_to_full_screen)
    );
    // What the first session left behind: Do Not Disturb on and the window full screen.
    set(&h, cx, r#"{"zenMode.restore": false}"#);
    assert!(dnd(&h, cx));
    assert!(full(&h, cx));
    h.window
        .update(cx, |wb, window, cx| {
            wb.toggle_zen_mode(window, cx);
            wb.set_do_not_disturb(true, cx);
            window.toggle_fullscreen();
        })
        .unwrap();
    assert!(full(&h, cx));
    h.window
        .update(cx, |wb, window, cx| {
            let ws = nv_workspace::session::WindowSession {
                layout: saved,
                ..Default::default()
            };
            wb.restore_session(ws, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!dnd(&h, cx), "Do Not Disturb is off");
    assert!(!full(&h, cx), "full screen is left");
}

#[gpui::test]
fn toggling_zen_mode_with_a_quick_pick_open_does_not_steal_the_keyboard(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-p");
    assert!(h.context_true(cx, "inQuickOpen"));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(
        h.context_true(cx, "inQuickOpen"),
        "the quick pick keeps the focus"
    );
    assert!(h.context_true(cx, "inZenMode"));
    cx.simulate_keystrokes(h.any, "escape");
    run(&h, cx, "workbench.action.toggleZenMode");
}

#[gpui::test]
fn zen_mode_with_all_bars_already_hidden_round_trips(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleSidebarVisibility");
    run(&h, cx, "workbench.action.toggleAuxiliaryBar");
    run(&h, cx, "workbench.action.toggleStatusbarVisibility");
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert_eq!(parts(&h, cx), (false, false, false));
    run(&h, cx, "workbench.action.toggleZenMode");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(parts(&h, cx), (false, false, false));
    assert!(!drawn(&h, cx, "status-bar") && !drawn(&h, cx, "activity-bar"));
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn the_appearance_menu_item_zen_mode_is_checked_inside_zen_mode(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    let checked = |cx: &mut TestAppContext| {
        support::menus::entries(cx)
            .into_iter()
            .find(|e| e.id == Some("workbench.action.toggleZenMode"))
            .map(|e| e.checked)
    };
    assert_eq!(checked(cx), Some(false));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(checked(cx), Some(true));
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(checked(cx), Some(false));
}

#[gpui::test]
fn zen_mode_keeps_a_maximized_group_and_the_group_sizes(cx: &mut TestAppContext) {
    // The bundle's toggleZenMode never touches the editor part's maximize or sizes
    // (`hasMaximizedGroup`, `enforcePartOptions` only); the groups are laid out again in
    // the new area and keep their proportions.
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.splitEditor");
    // An uneven split: group 0 as narrow as it may be, so the centered Zen row (a narrower
    // area) would clamp it. The clamp is for the drawing only; the shares stay.
    h.window
        .update(cx, |wb, _, _| {
            let w = wb.groups.rect_of(0).unwrap().w * 2.;
            wb.groups.drag_sash(&[], 0, -0.3 * w);
        })
        .unwrap();
    cx.run_until_parked();
    let shares = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.grid().root_shares())
            .unwrap()
    };
    let uneven = shares(&h, cx);
    assert!(uneven[0] < 0.35, "{uneven:?}");
    let shape = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                let r = |i| wb.groups.rect_of(i).unwrap_or_default();
                (r(0).w / (r(0).w + r(1).w), wb.groups.is_maximized())
            })
            .unwrap()
    };
    let before = shape(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    run(&h, cx, "workbench.action.toggleZenMode");
    let after = shape(&h, cx);
    assert!((before.0 - after.0).abs() < 0.01, "{before:?} {after:?}");
    assert_eq!(
        shares(&h, cx),
        uneven,
        "Zen enter and leave keep the shares"
    );
    run(&h, cx, "workbench.action.toggleMaximizeEditorGroup");
    assert!(shape(&h, cx).1);
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(shape(&h, cx).1, "still maximized inside zen");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert!(shape(&h, cx).1, "and after it");
}

#[gpui::test]
fn leaving_zen_mode_into_a_narrower_row_keeps_the_shares_the_user_set(cx: &mut TestAppContext) {
    // Dragged while the bars are hidden (a wide row), the narrow group is under its minimum
    // once they come back: it is drawn at the minimum and the share is not rewritten.
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.splitEditor");
    run(&h, cx, "workbench.action.toggleZenMode");
    h.window
        .update(cx, |wb, _, _| {
            let w = wb.groups.rect_of(0).unwrap().w * 2.;
            wb.groups.drag_sash(&[], 0, -0.4 * w);
        })
        .unwrap();
    cx.run_until_parked();
    let shares = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.grid().root_shares())
            .unwrap()
    };
    let in_zen = shares(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    let out = h
        .window
        .update(cx, |wb, _, _| wb.groups.rect_of(0).unwrap().w)
        .unwrap();
    assert!(out >= 219.5, "drawn at the minimum: {out}");
    assert_eq!(shares(&h, cx), in_zen, "the share is kept");
    run(&h, cx, "workbench.action.toggleZenMode");
    assert_eq!(shares(&h, cx), in_zen, "and still after entering again");
}

// ---- activity bar visibility ----

fn with_user_file(h: &Harness, cx: &mut TestAppContext) {
    let path = h.dir.join("user").join("settings.json");
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn location(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.settings
                .user_value("workbench.activityBar.location")
                .and_then(|v| v.as_str().map(str::to_string))
        })
        .unwrap()
}

#[gpui::test]
fn toggle_activity_bar_visibility_writes_hidden_then_restores_the_remembered_position(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    with_user_file(&h, cx);
    open_a(&h, cx);
    let wide = card_width(&h, cx);
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert_eq!(location(&h, cx).as_deref(), Some("hidden"));
    assert!(!drawn(&h, cx, "activity-bar"));
    assert!((card_width(&h, cx) - wide - ACTIVITY_BAR_WIDTH).abs() < 0.5);
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert_eq!(location(&h, cx).as_deref(), Some("default"));
    assert!(drawn(&h, cx, "activity-bar"));
    assert!((card_width(&h, cx) - wide).abs() < 0.5);
}

#[gpui::test]
fn a_hidden_activity_bar_keeps_the_side_bar_and_its_views(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    set(&h, cx, r#"{"workbench.activityBar.location": "hidden"}"#);
    assert!(!drawn(&h, cx, "activity-bar"));
    assert!(drawn(&h, cx, "sidebar"));
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    cx.simulate_keystrokes(h.any, "cmd-shift-e");
    assert!(h.context_true(cx, "sideBarFocus"));
    assert!(drawn(&h, cx, "sidebar"));
    cx.simulate_keystrokes(h.any, "cmd-shift-f");
    assert!(h.context_true(cx, "searchViewletFocus"));
}

#[gpui::test]
fn activity_bar_location_top_and_bottom_fall_back_to_the_default_bar_until_task_20(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_a(&h, cx);
    for value in ["top", "bottom"] {
        set(
            &h,
            cx,
            &format!(r#"{{"workbench.activityBar.location": "{value}"}}"#),
        );
        assert!(
            drawn(&h, cx, "activity-bar"),
            "{value} draws the default bar"
        );
    }
}

#[gpui::test]
fn the_remembered_position_survives_hiding_twice(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_user_file(&h, cx);
    open_a(&h, cx);
    for _ in 0..2 {
        run(&h, cx, "workbench.action.toggleActivityBarVisibility");
        assert_eq!(location(&h, cx).as_deref(), Some("hidden"));
        run(&h, cx, "workbench.action.toggleActivityBarVisibility");
        assert_eq!(location(&h, cx).as_deref(), Some("default"));
    }
    // From "top" the command returns to "top".
    set(&h, cx, r#"{"workbench.activityBar.location": "top"}"#);
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert_eq!(location(&h, cx).as_deref(), Some("hidden"));
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert_eq!(location(&h, cx).as_deref(), Some("top"));
}

#[gpui::test]
fn the_activity_bar_toggle_works_in_the_window_without_a_settings_file(cx: &mut TestAppContext) {
    // No file is loaded, so the write fails; the window still follows the command.
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert!(!drawn(&h, cx, "activity-bar"));
    set(&h, cx, r#"{"editor.fontSize": 15}"#);
    assert!(
        !drawn(&h, cx, "activity-bar"),
        "an unrelated change keeps it"
    );
    run(&h, cx, "workbench.action.toggleActivityBarVisibility");
    assert!(drawn(&h, cx, "activity-bar"));
}

#[gpui::test]
fn the_card_fits_in_a_resized_window_with_zen_hiding_every_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    for (w, hgt) in [(1440., 900.), (900., 600.), (600., 400.)] {
        VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
        cx.run_until_parked();
        let card = h.bounds(cx, "editor-card").unwrap();
        let (ew, eh) = h
            .window
            .update(cx, |wb, window, _| wb.editor_extent(window))
            .unwrap();
        assert!(
            (ew - (f32::from(card.size.width) - 2.)).abs() < 1.5,
            "{w}: {ew}"
        );
        assert!(
            (eh - (f32::from(card.size.height) - 2.)).abs() < 1.5,
            "{hgt}: {eh}"
        );
    }
}

#[gpui::test]
fn in_zen_mode_the_editor_card_is_four_px_from_both_window_edges(cx: &mut TestAppContext) {
    // Zen hides the activity bar, the side bar, the aux bar and the panel: the empty left card
    // is not laid out, so it leaves no gap and the card is centred.
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleZenMode");
    for w in [1440., 900.] {
        VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(800.)));
        cx.run_until_parked();
        let card = h.bounds(cx, "editor-card").unwrap();
        let x = f32::from(card.origin.x);
        let right = w - x - f32::from(card.size.width);
        assert!((x - 4.).abs() < 0.5, "{w}: left {x}");
        assert!((right - 4.).abs() < 0.5, "{w}: right {right}");
        assert!(!drawn(&h, cx, "left-card"), "no empty card is laid out");
    }
}
