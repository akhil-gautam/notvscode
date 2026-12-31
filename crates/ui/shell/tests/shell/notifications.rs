//! Notifications in the workbench: toasts, the center, the bell, do-not-disturb, the
//! commands and where errors go (P7B-T12).
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use nv_shell::{
    notifications::{
        bell_text, bell_tooltip, center_row_separator, center_size, shadow_lg, toast_width,
    },
    statusbar::StatusEntry,
};
use nv_workspace::notifications::{
    Action, Actions, NotificationId, NotificationSpec, Progress, Severity, Source,
};
use std::time::Duration;
use support::{Harness, setup};

// ---- pure ----

#[test]
fn the_bell_icon_follows_new_notifications_progress_and_do_not_disturb() {
    assert_eq!(bell_text(false, false), "$(bell)");
    assert_eq!(bell_text(true, false), "$(bell-dot)");
    assert_eq!(bell_text(false, true), "$(bell-slash)");
    assert_eq!(bell_text(true, true), "$(bell-slash-dot)");
}

#[test]
fn the_bell_tooltip_covers_every_combination() {
    // (center visible, total, new, in progress, dnd)
    let t = bell_tooltip;
    assert_eq!(t(false, 0, 0, 0, false), "No Notifications");
    assert_eq!(t(false, 2, 0, 0, false), "No New Notifications");
    assert_eq!(t(false, 2, 1, 0, false), "1 New Notification");
    assert_eq!(t(false, 4, 3, 0, false), "3 New Notifications");
    assert_eq!(
        t(false, 2, 0, 2, false),
        "No New Notifications (2 in progress)"
    );
    assert_eq!(
        t(false, 3, 1, 2, false),
        "1 New Notification (2 in progress)"
    );
    assert_eq!(
        t(false, 5, 3, 2, false),
        "3 New Notifications (2 in progress)"
    );
    assert_eq!(t(true, 5, 3, 2, false), "Hide Notifications");
    for (total, new, progress) in [(0, 0, 0), (2, 1, 0), (5, 3, 2)] {
        assert_eq!(
            t(false, total, new, progress, true),
            "Do Not Disturb Mode is Enabled"
        );
    }
}

#[test]
fn the_center_and_toast_sizes_follow_the_window() {
    assert_eq!(center_size((1440., 900.), true, true), (450., 400.));
    assert_eq!(center_size((300., 200.), true, true), (284., 97.));
    assert_eq!(center_size((300., 200.), false, false), (284., 141.));
    assert_eq!(toast_width(1440.), 450.);
    assert_eq!(toast_width(300.), 284.);
    assert_eq!(toast_width(10.), 0.);
}

// ---- helpers ----

/// Draws a frame (the workbench takes pending notification changes while it renders).
fn draw(h: &Harness, cx: &mut TestAppContext) {
    h.bounds(cx, "status-bar");
}

fn visible(h: &Harness, cx: &mut TestAppContext) -> Vec<NotificationId> {
    draw(h, cx);
    h.window.update(cx, |wb, _, _| wb.visible_toasts()).unwrap()
}

fn total(h: &Harness, cx: &mut TestAppContext) -> usize {
    draw(h, cx);
    h.window
        .update(cx, |wb, _, _| wb.notifications().items().len())
        .unwrap()
}

fn texts(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    draw(h, cx);
    h.window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.text().to_string())
                .collect()
        })
        .unwrap()
}

fn notify(
    h: &Harness,
    cx: &mut TestAppContext,
    severity: Severity,
    text: &str,
) -> Option<NotificationId> {
    let spec = NotificationSpec {
        severity: Some(severity),
        message: text.to_string(),
        ..NotificationSpec::default()
    };
    let id = h
        .window
        .update(cx, |wb, _, cx| wb.notify(spec, cx))
        .unwrap();
    cx.run_until_parked();
    id
}

fn info(h: &Harness, cx: &mut TestAppContext, text: &str) -> NotificationId {
    notify(h, cx, Severity::Info, text).unwrap()
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
    draw(h, cx);
}

fn center_visible(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.notification_center_visible())
        .unwrap()
}

fn bell(h: &Harness, cx: &mut TestAppContext) -> StatusEntry {
    draw(h, cx);
    h.window.update(cx, |wb, _, _| wb.bell_entry()).unwrap()
}

fn advance(cx: &mut TestAppContext, by: Duration) {
    cx.executor().advance_clock(by);
    cx.run_until_parked();
}

// ---- toasts ----

#[gpui::test]
fn an_error_from_a_failed_open_shows_a_toast_with_the_message(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("gone").join("a.txt");
    h.open(cx, &missing);
    let ids = visible(&h, cx);
    assert_eq!(ids.len(), 1);
    let all = texts(&h, cx);
    assert!(all[0].contains("a.txt"), "{all:?}");
    let severity = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications().get(ids[0]).unwrap().severity()
        })
        .unwrap();
    assert_eq!(severity, Severity::Error);
    assert!(h.bounds(cx, "notification-toast-0").is_some(), "drawn");
}

#[gpui::test]
fn a_toast_is_removed_after_ten_seconds_when_the_window_is_active(cx: &mut TestAppContext) {
    let h = setup(cx);
    info(&h, cx, "hello");
    assert_eq!(visible(&h, cx).len(), 1);
    advance(cx, Duration::from_secs(9));
    assert_eq!(visible(&h, cx).len(), 1);
    advance(cx, Duration::from_secs(2));
    assert!(visible(&h, cx).is_empty());
    assert_eq!(total(&h, cx), 1, "the notification stays in the center");
}

#[gpui::test]
fn an_error_toast_stays_fifteen_seconds(cx: &mut TestAppContext) {
    let h = setup(cx);
    notify(&h, cx, Severity::Error, "bad");
    advance(cx, Duration::from_secs(14));
    assert_eq!(visible(&h, cx).len(), 1);
    advance(cx, Duration::from_secs(2));
    assert!(visible(&h, cx).is_empty());
    assert_eq!(total(&h, cx), 1);
}

#[gpui::test]
fn a_toast_with_the_mouse_over_it_stays(cx: &mut TestAppContext) {
    let h = setup(cx);
    info(&h, cx, "hover me");
    draw(&h, cx);
    let bounds = h.bounds(cx, "notification-toast-0").expect("a toast");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    vcx.run_until_parked();
    advance(cx, Duration::from_secs(25));
    assert_eq!(visible(&h, cx).len(), 1, "hovered toasts are re-armed");
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(
        gpui::point(gpui::px(1.), gpui::px(1.)),
        None,
        Modifiers::none(),
    );
    vcx.run_until_parked();
    advance(cx, Duration::from_secs(25));
    assert!(visible(&h, cx).is_empty());
}

#[gpui::test]
fn four_notifications_within_800ms_show_three_toasts_and_all_four_in_the_center(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    for n in 0..4 {
        info(&h, cx, &format!("note {n}"));
    }
    assert_eq!(visible(&h, cx).len(), 3);
    assert_eq!(total(&h, cx), 4);
}

#[gpui::test]
fn the_same_error_twice_shows_one_toast_and_one_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    notify(&h, cx, Severity::Error, "boom");
    notify(&h, cx, Severity::Error, "boom");
    assert_eq!(visible(&h, cx).len(), 1);
    assert_eq!(total(&h, cx), 1);
}

// ---- the center ----

#[gpui::test]
fn show_notifications_opens_the_center_with_the_newest_first_and_sets_the_context_key(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    info(&h, cx, "first");
    info(&h, cx, "second");
    assert!(!h.context_true(cx, "notificationCenterVisible"));
    run(&h, cx, "notifications.showList");
    assert!(center_visible(&h, cx));
    assert!(h.context_true(cx, "notificationCenterVisible"));
    assert_eq!(texts(&h, cx), ["second", "first"]);
    assert!(visible(&h, cx).is_empty(), "the toasts went away");
    assert!(h.bounds(cx, "notification-center").is_some());
    assert!(h.bounds(cx, "notification-row-0").is_some());
}

#[gpui::test]
fn escape_closes_the_center_and_returns_focus_to_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "abc");
    h.open(cx, &path);
    info(&h, cx, "hi");
    run(&h, cx, "notifications.showList");
    assert!(center_visible(&h, cx));
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!center_visible(&h, cx));
    assert!(!h.context_true(cx, "notificationCenterVisible"));
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn escape_hides_toasts_without_dismissing_the_notifications(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "abc");
    h.open(cx, &path);
    info(&h, cx, "hi");
    draw(&h, cx);
    assert!(h.context_true(cx, "notificationToastsVisible"));
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(visible(&h, cx).is_empty());
    assert_eq!(total(&h, cx), 1);
    assert!(!h.context_true(cx, "notificationToastsVisible"));
}

#[gpui::test]
fn opening_the_center_hides_the_toasts_and_resets_the_bell_count(cx: &mut TestAppContext) {
    let h = setup(cx);
    info(&h, cx, "one");
    info(&h, cx, "two");
    assert_eq!(bell(&h, cx).text, "$(bell-dot)");
    assert_eq!(bell(&h, cx).tooltip.as_deref(), Some("2 New Notifications"));
    run(&h, cx, "notifications.showList");
    assert_eq!(bell(&h, cx).text, "$(bell)");
    assert_eq!(bell(&h, cx).tooltip.as_deref(), Some("Hide Notifications"));
    run(&h, cx, "notifications.hideList");
    assert_eq!(
        bell(&h, cx).tooltip.as_deref(),
        Some("No New Notifications")
    );
    info(&h, cx, "three");
    assert_eq!(bell(&h, cx).tooltip.as_deref(), Some("1 New Notification"));
}

#[gpui::test]
fn clearing_the_last_notification_closes_the_center(cx: &mut TestAppContext) {
    let h = setup(cx);
    let id = info(&h, cx, "only");
    run(&h, cx, "notifications.showList");
    assert!(center_visible(&h, cx));
    h.window
        .update(cx, |wb, window, cx| wb.close_notification(id, window, cx))
        .unwrap();
    cx.run_until_parked();
    draw(&h, cx);
    assert!(!center_visible(&h, cx));
    assert_eq!(total(&h, cx), 0);
}

#[gpui::test]
fn clear_all_removes_everything_except_active_progress(cx: &mut TestAppContext) {
    let h = setup(cx);
    info(&h, cx, "a");
    info(&h, cx, "b");
    let spec = NotificationSpec {
        message: "working".into(),
        progress: Some(Progress::Infinite),
        ..NotificationSpec::default()
    };
    h.window
        .update(cx, |wb, _, cx| wb.notify(spec, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(total(&h, cx), 3);
    run(&h, cx, "notifications.clearAll");
    assert_eq!(texts(&h, cx), ["working"]);
}

// ---- the bell ----

#[gpui::test]
fn the_bell_shows_a_dot_for_new_notifications_and_opens_and_closes_the_center_on_click(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let e = bell(&h, cx);
    assert_eq!(
        (e.text.as_str(), e.tooltip.as_deref(), e.command),
        (
            "$(bell)",
            Some("No Notifications"),
            Some("notifications.showList")
        )
    );
    info(&h, cx, "ping");
    let e = bell(&h, cx);
    assert_eq!(e.text, "$(bell-dot)");
    h.click(cx, "status.notifications");
    assert!(center_visible(&h, cx));
    assert_eq!(bell(&h, cx).command, Some("notifications.hideList"));
    h.click(cx, "status.notifications");
    assert!(!center_visible(&h, cx));
}

#[gpui::test]
fn the_remote_entry_click_shows_the_unavailable_info_notification(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.click(cx, "status.host");
    let all = texts(&h, cx);
    assert_eq!(all, ["Remote development is not available in notvscode."]);
    let severity = h
        .window
        .update(cx, |wb, _, _| wb.notifications().items()[0].severity())
        .unwrap();
    assert_eq!(severity, Severity::Info);
}

// ---- do not disturb ----

#[gpui::test]
fn do_not_disturb_turns_the_bell_into_bell_slash_and_silences_toasts_but_not_errors(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    run(&h, cx, "notifications.toggleDoNotDisturbMode");
    let e = bell(&h, cx);
    assert_eq!(e.text, "$(bell-slash)");
    assert_eq!(e.tooltip.as_deref(), Some("Do Not Disturb Mode is Enabled"));
    info(&h, cx, "quiet");
    assert!(visible(&h, cx).is_empty());
    assert_eq!(bell(&h, cx).text, "$(bell-slash-dot)");
    notify(&h, cx, Severity::Error, "loud");
    assert_eq!(visible(&h, cx).len(), 1);
    run(&h, cx, "notifications.toggleDoNotDisturbMode");
    assert!(
        h.window
            .update(cx, |wb, _, _| !wb.notifications().do_not_disturb())
            .unwrap()
    );
}

#[gpui::test]
fn do_not_disturb_survives_a_new_window_via_storage(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "notifications.toggleDoNotDisturbMode");
    h.window
        .update(cx, |wb, _, cx| {
            wb.set_source_do_not_disturb("ext.noisy", true, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.update(|cx| nv_shell::folder::storage(cx).unwrap().notifications_dnd));
    let second = cx.add_window(nv_shell::Workbench::new);
    second.update(cx, |_, w, _| w.activate_window()).unwrap();
    cx.run_until_parked();
    let (dnd, silenced) = second
        .update(cx, |wb, _, _| {
            let n = wb.notifications();
            (
                n.do_not_disturb(),
                n.sources()
                    .into_iter()
                    .filter(|(_, silenced)| *silenced)
                    .map(|(s, _)| s.id)
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap();
    assert!(dnd);
    assert_eq!(silenced, ["ext.noisy"]);
}

#[gpui::test]
fn toggle_do_not_disturb_by_source_silences_only_that_sources_notifications(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let from = |id: &str, label: &str, text: &str| NotificationSpec {
        message: text.to_string(),
        source: Some(Source {
            id: id.into(),
            label: label.into(),
        }),
        ..NotificationSpec::default()
    };
    for spec in [
        from("ext.a", "Alpha", "a one"),
        from("ext.b", "Beta", "b one"),
    ] {
        h.window
            .update(cx, |wb, _, cx| wb.notify(spec, cx))
            .unwrap();
    }
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.set_source_do_not_disturb("ext.a", true, cx)
        })
        .unwrap();
    // 800 ms later, so the spam counter starts over.
    advance(cx, Duration::from_secs(1));
    advance(cx, Duration::from_secs(30));
    for spec in [
        from("ext.a", "Alpha", "a two"),
        from("ext.b", "Beta", "b two"),
    ] {
        h.window
            .update(cx, |wb, _, cx| wb.notify(spec, cx))
            .unwrap();
    }
    cx.run_until_parked();
    let shown: Vec<String> = h
        .window
        .update(cx, |wb, _, _| {
            wb.visible_toasts()
                .into_iter()
                .map(|id| wb.notifications().get(id).unwrap().text().to_string())
                .collect()
        })
        .unwrap();
    assert_eq!(shown, ["b two"]);
    let stored = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .unwrap()
            .notifications_silenced
            .clone()
    });
    assert_eq!(stored, ["ext.a"]);
}

// ---- keyboard ----

#[gpui::test]
fn keyboard_navigation_moves_between_toasts_expands_and_clears(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "abc");
    h.open(cx, &path);
    let a = info(&h, cx, "alpha");
    let b = info(&h, cx, "beta");
    let c = info(&h, cx, "gamma");
    assert_eq!(visible(&h, cx), [c, b, a]);
    assert!(!h.context_true(cx, "notificationFocus"));
    run(&h, cx, "notifications.focusToasts");
    assert!(h.context_true(cx, "notificationFocus"));
    let focused = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.focused_notification())
            .unwrap()
    };
    assert_eq!(focused(&h, cx), Some(c));
    cx.simulate_keystrokes(h.any, "down");
    cx.run_until_parked();
    assert_eq!(focused(&h, cx), Some(b));
    cx.simulate_keystrokes(h.any, "right");
    cx.run_until_parked();
    let expanded = |h: &Harness, cx: &mut TestAppContext, id| {
        h.window
            .update(cx, |wb, _, _| {
                wb.notifications().get(id).unwrap().expanded()
            })
            .unwrap()
    };
    assert!(expanded(&h, cx, b));
    cx.simulate_keystrokes(h.any, "space");
    cx.run_until_parked();
    assert!(!expanded(&h, cx, b));
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.run_until_parked();
    draw(&h, cx);
    assert_eq!(texts(&h, cx), ["gamma", "alpha"]);
}

// ---- links, actions, keys ----

#[gpui::test]
fn a_link_in_a_message_opens_its_target_and_a_command_link_runs_the_command(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_notification_link("https://example.com/docs", window, cx)
        })
        .unwrap();
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/docs"));
    let before = h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_notification_link(
                "command:workbench.action.toggleSidebarVisibility",
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    let after = h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    assert_ne!(before, after);
}

#[gpui::test]
fn a_notification_action_button_runs_its_command_and_closes_a_non_sticky_notification(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let spec = NotificationSpec {
        message: "Do it?".into(),
        actions: Actions {
            primary: vec![Action {
                id: "toggle".into(),
                label: "Toggle".into(),
                command: Some("workbench.action.toggleSidebarVisibility".into()),
                run: None,
            }],
            secondary: Vec::new(),
        },
        ..NotificationSpec::default()
    };
    let id = h
        .window
        .update(cx, |wb, _, cx| wb.notify(spec, cx))
        .unwrap()
        .unwrap();
    cx.run_until_parked();
    let before = h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_notification_action(id, 0, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_ne!(
        before,
        h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap()
    );
    assert_eq!(total(&h, cx), 0);
}

// ---- error routing ----

#[gpui::test]
fn an_open_failure_notification_closes_when_that_file_later_opens(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("later").join("b.txt");
    h.open(cx, &missing);
    assert_eq!(total(&h, cx), 1);
    // An unrelated open does not close it.
    let other = h.file("other.txt", "o");
    h.open(cx, &other);
    assert_eq!(total(&h, cx), 1);
    std::fs::create_dir_all(missing.parent().unwrap()).unwrap();
    std::fs::write(&missing, "b").unwrap();
    h.open(cx, &missing);
    assert_eq!(total(&h, cx), 0);
}

#[gpui::test]
fn a_save_failure_notification_closes_when_the_save_succeeds(cx: &mut TestAppContext) {
    let h = setup(cx);
    let folder = h.dir.join("sub");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("a.txt");
    std::fs::write(&file, "a").unwrap();
    h.open(cx, &file);
    cx.simulate_input(h.any, "x");
    // The folder vanishes: the save fails and says so.
    std::fs::remove_dir_all(&folder).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(total(&h, cx), 1, "{:?}", texts(&h, cx));
    // Another document saving does not close it.
    let good = h.file("good.txt", "g");
    h.open(cx, &good);
    cx.simulate_input(h.any, "y");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(total(&h, cx), 1);
    // The folder is back: saving the first document again closes it.
    std::fs::create_dir(&folder).unwrap();
    h.open(cx, &file);
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert_eq!(total(&h, cx), 0, "{:?}", texts(&h, cx));
}

#[gpui::test]
fn lsp_show_message_warning_becomes_a_warning_notification_with_the_server_as_source(
    cx: &mut TestAppContext,
) {
    use nv_lsp::lsp::MessageType;
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.lsp_show_message(
                "rust-analyzer",
                MessageType::WARNING,
                "cargo check failed",
                cx,
            );
            wb.lsp_show_message("rust-analyzer", MessageType::LOG, "just a log line", cx);
        })
        .unwrap();
    cx.run_until_parked();
    draw(&h, cx);
    let (count, severity, source, text) = h
        .window
        .update(cx, |wb, _, _| {
            let n = &wb.notifications().items()[0];
            (
                wb.notifications().items().len(),
                n.severity(),
                n.source_label().map(str::to_string),
                n.text().to_string(),
            )
        })
        .unwrap();
    assert_eq!(count, 1, "LOG is only logged");
    assert_eq!(severity, Severity::Warning);
    assert_eq!(source.as_deref(), Some("rust-analyzer"));
    assert_eq!(text, "cargo check failed");
}

// ---- layering and sizes ----

#[gpui::test]
fn the_quick_input_and_context_menus_draw_above_notifications(cx: &mut TestAppContext) {
    let h = setup(cx);
    info(&h, cx, "under");
    draw(&h, cx);
    assert!(h.bounds(cx, "notification-toast-0").is_some());
    run(&h, cx, "workbench.action.showCommands");
    draw(&h, cx);
    // The palette is open and took the keyboard; the toast is still there beneath it.
    assert!(h.context_true(cx, "inQuickOpen"));
    assert_eq!(visible(&h, cx).len(), 1);
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "inQuickOpen"));
}

#[gpui::test]
fn a_tiny_window_clamps_the_toast_width_without_panicking(cx: &mut TestAppContext) {
    let h = setup(cx);
    let vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_resize(gpui::size(gpui::px(120.), gpui::px(200.)));
    info(
        &h,
        cx,
        "a fairly long message that cannot fit in a tiny window at all",
    );
    run(&h, cx, "notifications.showList");
    run(&h, cx, "notifications.hideList");
    info(&h, cx, "another one");
    let bounds = h.bounds(cx, "notification-toast-0").expect("a toast");
    assert!(bounds.size.width.as_f32() <= 120. - 16. + 0.5, "{bounds:?}");
}

#[gpui::test]
fn status_message_returns_the_newest_error_text_for_older_tests(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert_eq!(h.status_message(cx), None);
    info(&h, cx, "not an error");
    assert_eq!(h.status_message(cx), None);
    notify(&h, cx, Severity::Error, "older");
    notify(&h, cx, Severity::Error, "newer");
    assert_eq!(h.status_message(cx).as_deref(), Some("newer"));
}

// ---- the same errors the in-bar text used to carry ----

#[gpui::test]
fn show_error_keeps_its_signature_and_adds_an_error_notification(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| wb.show_error("plain failure"))
        .unwrap();
    assert_eq!(texts(&h, cx), ["plain failure"]);
    assert_eq!(visible(&h, cx).len(), 1);
}

#[gpui::test]
fn copy_text_copies_the_raw_message_with_its_lines_and_full_length(cx: &mut TestAppContext) {
    let h = setup(cx);
    let long = format!("first line\nsecond line\n{}", "x".repeat(1200));
    let id = notify(&h, cx, Severity::Error, &long).unwrap();
    // The display text is flattened and cut; the clipboard gets what was given.
    let shown = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications().get(id).unwrap().text().to_string()
        })
        .unwrap();
    assert_ne!(shown, long);
    h.window
        .update(cx, |wb, _, cx| wb.copy_notification_text(id, cx))
        .unwrap();
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some(long.as_str()));
}

#[test]
fn center_rows_are_separated_except_after_the_last() {
    // `.monaco-list-row:not(:last-child)>.notification-list-item{border-bottom:1px solid
    // notifications.border}`
    assert!(center_row_separator(0, 3));
    assert!(center_row_separator(1, 3));
    assert!(!center_row_separator(2, 3));
    assert!(!center_row_separator(0, 1));
}

#[gpui::test]
fn stacked_toasts_are_four_pixels_apart(cx: &mut TestAppContext) {
    // `.notification-toast{margin:4px}` and, in the modern layout,
    // `.notification-toast-container:not(:last-child)>.notification-toast{margin-bottom:0}`.
    let h = setup(cx);
    info(&h, cx, "one");
    info(&h, cx, "two");
    let upper = h.bounds(cx, "notification-toast-0").unwrap();
    let lower = h.bounds(cx, "notification-toast-1").unwrap();
    assert_eq!((lower.top() - upper.bottom()).as_f32(), 4.);
}

#[gpui::test]
fn a_toast_that_expired_while_the_window_was_inactive_goes_ten_seconds_after_focus_returns(
    cx: &mut TestAppContext,
) {
    // The bundle's purge timer, fired without window focus, waits for `onDidChangeFocus(true)`
    // and then starts a whole new `PURGE_TIMEOUT`.
    let h = setup(cx);
    info(&h, cx, "while you were away");
    assert_eq!(visible(&h, cx).len(), 1);
    VisualTestContext::from_window(h.any, cx).deactivate_window();
    advance(cx, Duration::from_secs(11));
    assert_eq!(
        visible(&h, cx).len(),
        1,
        "an inactive window keeps its toasts"
    );
    h.window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    advance(cx, Duration::from_secs(9));
    assert_eq!(visible(&h, cx).len(), 1, "the timeout starts over");
    advance(cx, Duration::from_secs(2));
    assert!(visible(&h, cx).is_empty(), "then the toast goes");
    assert_eq!(total(&h, cx), 1);
}

#[gpui::test]
fn a_center_with_many_notifications_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    for n in 0..500 {
        info(&h, cx, &format!("notification number {n}"));
    }
    run(&h, cx, "notifications.showList");
    assert_eq!(total(&h, cx), 500);
    assert!(
        h.bounds(cx, "notification-row-0").is_some(),
        "the newest row shows"
    );
    let built = h
        .window
        .update(cx, |wb, _, _| wb.notification_rows_built())
        .unwrap();
    assert!(built > 0 && built < 60, "built {built} of 500 rows");
}

/// The labels the palette lists for `text`.
fn palette_labels(h: &Harness, cx: &mut TestAppContext, text: &str) -> Vec<String> {
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, text);
    let labels = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| {
                    q.picker
                        .read(cx)
                        .items()
                        .iter()
                        .map(|i| i.label.clone())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "escape");
    labels
}

#[gpui::test]
fn the_palette_lists_the_notifications_commands_and_gates_two_of_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    let mut idle = palette_labels(&h, cx, "notifications:");
    idle.sort();
    assert_eq!(
        idle,
        [
            "Notifications: Accept Notification Primary Action",
            "Notifications: Clear All Notifications",
            "Notifications: Show Notifications",
            "Notifications: Toggle Do Not Disturb Mode",
            "Notifications: Toggle Do Not Disturb Mode By Source...",
        ]
    );
    info(&h, cx, "a toast");
    draw(&h, cx);
    let with_toast = palette_labels(&h, cx, "focus notification toast");
    assert_eq!(with_toast, ["Notifications: Focus Notification Toast"]);
    run(&h, cx, "notifications.showList");
    let with_center = palette_labels(&h, cx, "hide notifications");
    assert_eq!(with_center, ["Notifications: Hide Notifications"]);
}

#[gpui::test]
fn accept_notification_primary_action_runs_from_the_palette(cx: &mut TestAppContext) {
    let h = setup(cx);
    let spec = NotificationSpec {
        message: "Do it?".into(),
        actions: Actions {
            primary: vec![Action {
                id: "toggle".into(),
                label: "Toggle".into(),
                command: Some("workbench.action.toggleSidebarVisibility".into()),
                run: None,
            }],
            secondary: Vec::new(),
        },
        ..NotificationSpec::default()
    };
    h.window
        .update(cx, |wb, _, cx| wb.notify(spec, cx))
        .unwrap();
    cx.run_until_parked();
    draw(&h, cx);
    let before = h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "accept notification primary");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_ne!(
        before,
        h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap()
    );
    assert_eq!(total(&h, cx), 0);
}

#[test]
fn the_toast_and_center_shadow_is_the_bundles_shadow_lg() {
    // `--vscode-shadow-lg: 0 0 12px rgba(0, 0, 0, .14)`, applied by
    // `.notifications-toasts .notifications-list-container` and `.notifications-center`.
    let shadows = shadow_lg();
    assert_eq!(shadows.len(), 1);
    let s = &shadows[0];
    assert_eq!((s.offset.x.as_f32(), s.offset.y.as_f32()), (0., 0.));
    assert_eq!(s.blur_radius.as_f32(), 12.);
    assert_eq!(s.spread_radius.as_f32(), 0.);
    assert!(!s.inset);
    let c = gpui::Rgba::from(s.color);
    assert_eq!((c.r, c.g, c.b), (0., 0., 0.));
    assert!((c.a - 0.14).abs() < 1e-4, "{}", c.a);
}

#[gpui::test]
fn arrowing_down_the_center_past_the_viewport_scrolls_to_the_focused_row_which_then_acts(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    for n in 0..200 {
        info(&h, cx, &format!("notification number {n}"));
    }
    run(&h, cx, "notifications.showList");
    // 40 rows down is far below the 400 px list: row 40 is not built to begin with.
    assert!(h.bounds(cx, "notification-row-40").is_none());
    for _ in 0..40 {
        cx.simulate_keystrokes(h.any, "down");
    }
    cx.run_until_parked();
    let focused_text = h
        .window
        .update(cx, |wb, _, _| {
            wb.focused_notification()
                .and_then(|id| wb.notifications().get(id).map(|n| n.text().to_string()))
        })
        .unwrap();
    // The list is newest first: index 40 is the 41st newest.
    assert_eq!(focused_text.as_deref(), Some("notification number 159"));
    assert!(
        h.bounds(cx, "notification-row-40").is_some(),
        "the focused row was scrolled into view and built"
    );
    // Its key context is live: space toggles it.
    let id = h
        .window
        .update(cx, |wb, _, _| wb.focused_notification())
        .unwrap()
        .unwrap();
    cx.simulate_keystrokes(h.any, "space");
    cx.run_until_parked();
    let expanded = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications().get(id).unwrap().expanded()
        })
        .unwrap();
    assert!(expanded);
}

#[gpui::test]
fn replacing_notifications_with_the_same_net_count_measures_the_rows_again(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    info(&h, cx, "older");
    let b = info(&h, cx, "newer");
    run(&h, cx, "notifications.showList");
    let before = h.bounds(cx, "notification-row-0").unwrap().size.height;
    // One pump later the count is 2 again, but row 0 is a different, taller (it has an action
    // button, so it is expanded) notification.
    let with_action = NotificationSpec {
        message: "Needs you".into(),
        actions: Actions {
            primary: vec![Action {
                id: "go".into(),
                label: "Go".into(),
                command: None,
                run: None,
            }],
            secondary: Vec::new(),
        },
        ..NotificationSpec::default()
    };
    h.window
        .update(cx, |wb, window, cx| {
            wb.close_notification(b, window, cx);
            wb.notify(with_action, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(total(&h, cx), 2);
    let after = h.bounds(cx, "notification-row-0").unwrap().size.height;
    assert!(
        after > before,
        "{after:?} vs {before:?}: the new row is taller"
    );
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.notif_list_is_fresh())
            .unwrap()
    );
}

// ---- the center's list keys (`list.focus*` under `listFocus`) ----

fn many(h: &Harness, cx: &mut TestAppContext, n: usize) {
    for i in 0..n {
        info(h, cx, &format!("notification number {i}"));
    }
    run(h, cx, "notifications.showList");
}

/// Index (in the center's list, newest first) of the focused row.
fn focused_index(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    h.window
        .update(cx, |wb, _, _| {
            let id = wb.focused_notification()?;
            wb.notifications().items().iter().position(|n| n.id() == id)
        })
        .unwrap()
}

/// Draws a few frames (a page move scrolls first and looks at the rows the next frame).
fn settle(h: &Harness, cx: &mut TestAppContext) {
    for _ in 0..4 {
        draw(h, cx);
    }
}

fn press(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    settle(h, cx);
}

#[gpui::test]
fn page_down_in_the_center_focuses_the_last_fully_visible_row_then_pages(cx: &mut TestAppContext) {
    // `focusNextPage`: first the last row fully in view; at that edge, scroll one page and take
    // the new last row in view.
    let h = setup(cx);
    many(&h, cx, 200);
    for _ in 0..3 {
        press(&h, cx, "down");
    }
    assert_eq!(focused_index(&h, cx), Some(3));
    press(&h, cx, "pagedown");
    let edge = focused_index(&h, cx).unwrap();
    assert!(
        (8..=14).contains(&edge),
        "last row of the first page, got {edge}"
    );
    assert!(
        h.bounds(cx, "notification-row-0").is_some(),
        "no scrolling yet"
    );
    press(&h, cx, "pagedown");
    let next = focused_index(&h, cx).unwrap();
    assert!(
        next >= edge + 6 && next <= edge + 16,
        "one page further: {edge} -> {next}"
    );
    assert!(
        h.bounds(cx, "notification-row-0").is_none(),
        "the list scrolled"
    );
}

#[gpui::test]
fn page_up_in_the_center_focuses_the_first_fully_visible_row_then_pages(cx: &mut TestAppContext) {
    let h = setup(cx);
    many(&h, cx, 200);
    press(&h, cx, "end");
    assert_eq!(focused_index(&h, cx), Some(199));
    press(&h, cx, "pageup");
    let top = focused_index(&h, cx).unwrap();
    assert!(
        (184..=195).contains(&top),
        "first row of the last page, got {top}"
    );
    press(&h, cx, "pageup");
    let before = focused_index(&h, cx).unwrap();
    assert!(
        before <= top - 6 && before >= top - 16,
        "one page up: {top} -> {before}"
    );
}

#[gpui::test]
fn ctrl_n_ctrl_p_alt_home_and_alt_end_move_the_focus_like_the_list_keys(cx: &mut TestAppContext) {
    let h = setup(cx);
    many(&h, cx, 30);
    press(&h, cx, "ctrl-n");
    press(&h, cx, "ctrl-n");
    assert_eq!(focused_index(&h, cx), Some(2));
    press(&h, cx, "ctrl-p");
    assert_eq!(focused_index(&h, cx), Some(1));
    press(&h, cx, "alt-end");
    assert_eq!(focused_index(&h, cx), Some(29));
    press(&h, cx, "alt-home");
    assert_eq!(focused_index(&h, cx), Some(0));
}

#[test]
fn the_center_and_toast_radii_are_the_modern_large_radius() {
    // `.modern-ui-notifications-dialogs.monaco-workbench>.notifications-center{border-radius:
    // var(--vscode-cornerRadius-large)}` and the `:last-child` row rule `0 0 large large`;
    // `workbench.experimental.modernUI` defaults to true in 1.141.0.
    assert_eq!(nv_shell::layout::NOTIFICATION_CENTER_RADIUS, 8.);
    assert_eq!(nv_shell::layout::NOTIFICATION_TOAST_RADIUS, 8.);
}

/// The corner radii (top left, top right, bottom right, bottom left; logical pixels) of the
/// fills painted exactly over the element tagged `selector`.
fn fill_radii(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> Vec<[f32; 4]> {
    let b = h.bounds(cx, selector).expect(selector);
    h.window
        .update(cx, |_, window, _| {
            let s = window.scale_factor();
            let near =
                |a: gpui::ScaledPixels, b: gpui::Pixels| (a.as_f32() / s - b.as_f32()).abs() < 0.5;
            window
                .painted_quads()
                .into_iter()
                .filter(|q| {
                    !q.background.is_transparent()
                        && near(q.bounds.origin.x, b.origin.x)
                        && near(q.bounds.origin.y, b.origin.y)
                        && near(q.bounds.size.width, b.size.width)
                        && near(q.bounds.size.height, b.size.height)
                })
                .map(|q| {
                    let r = q.corner_radii;
                    [r.top_left, r.top_right, r.bottom_right, r.bottom_left].map(|c| c.as_f32() / s)
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn the_centers_last_row_fills_with_rounded_bottom_corners_and_the_others_square(
    cx: &mut TestAppContext,
) {
    // gpui clips to rectangles, so the last row rounds its own fill: `.monaco-list-row:
    // last-child{border-radius:0 0 large large}` in the modern layout.
    let h = setup(cx);
    many(&h, cx, 3);
    for selector in ["notification-row-0", "notification-row-1"] {
        let radii = fill_radii(&h, cx, selector);
        assert!(!radii.is_empty(), "{selector} paints its background");
        assert!(radii.iter().all(|r| *r == [0.; 4]), "{selector}: {radii:?}");
    }
    let last = fill_radii(&h, cx, "notification-row-2");
    assert!(!last.is_empty(), "the last row paints its background");
    assert!(
        last.iter().all(|r| *r == [0., 0., 8., 8.]),
        "last row: {last:?}"
    );
}

#[gpui::test]
fn a_toast_fills_with_its_large_corner_radius(cx: &mut TestAppContext) {
    // `.notification-toast-container>.notification-toast .monaco-list-row{border-radius:
    // var(--vscode-cornerRadius-large)}` in the modern layout.
    let h = setup(cx);
    info(&h, cx, "hi");
    let radii = fill_radii(&h, cx, "notification-toast-0");
    assert!(!radii.is_empty(), "the toast paints its background");
    assert!(radii.iter().all(|r| *r == [8.; 4]), "toast: {radii:?}");
}

#[gpui::test]
fn closing_the_center_while_a_page_move_waits_drops_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file("a.txt", "abc");
    h.open(cx, &path);
    many(&h, cx, 200);
    press(&h, cx, "pagedown");
    // The second page move scrolls and waits for the frames that measure the new rows; the
    // center closes before they come.
    cx.simulate_keystrokes(h.any, "pagedown escape");
    settle(&h, cx);
    assert!(!center_visible(&h, cx));
    assert_eq!(focused_index(&h, cx), None, "no row took the focus back");
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn another_key_while_a_page_move_waits_drops_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    many(&h, cx, 200);
    press(&h, cx, "pagedown");
    cx.simulate_keystrokes(h.any, "pagedown home");
    settle(&h, cx);
    assert_eq!(
        focused_index(&h, cx),
        Some(0),
        "home wins over the waiting page move"
    );
    // A click moves the focus too: on the row the page move put at the top, before the frames
    // the move waits for to take the new last row.
    press(&h, cx, "pagedown");
    let edge = focused_index(&h, cx).unwrap();
    let slot = h.bounds(cx, "notification-row-0").expect("row 0 in view");
    cx.simulate_keystrokes(h.any, "pagedown");
    VisualTestContext::from_window(h.any, cx).simulate_click(slot.center(), Modifiers::none());
    settle(&h, cx);
    assert_eq!(
        focused_index(&h, cx),
        Some(edge + 1),
        "the clicked row keeps the focus"
    );
}

#[gpui::test]
fn a_toast_purge_that_finds_the_app_busy_purges_right_after(cx: &mut TestAppContext) {
    let h = setup(cx);
    info(&h, cx, "hello");
    assert_eq!(visible(&h, cx).len(), 1);
    crate::busy_app::elapse_while_busy(&h, cx, Duration::from_secs(11));
    crate::busy_app::next_frame(cx);
    assert!(visible(&h, cx).is_empty(), "purged once the app was free");
}

/// A click on a toast or in the center is not also a click in the editor behind it.
#[gpui::test]
fn a_click_on_a_notification_does_not_reach_the_editor(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let file = h.file("long.txt", &"some words\n".repeat(300));
    h.open(cx, &file);
    let hide = "workbench.action.closeAuxiliaryBar";
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command(hide, window, cx);
            wb.notify_error("Something broke", cx);
        })
        .unwrap();
    cx.run_until_parked();
    let press = |cx: &mut TestAppContext, on: &'static str| {
        let bounds = h.bounds(cx, on).unwrap_or_else(|| panic!("{on} shows"));
        // By its left edge, off the buttons and the minimap behind.
        let at = gpui::point(bounds.left() + gpui::px(12.), bounds.center().y);
        let text = h.bounds(cx, "editor-text").expect("the editor");
        assert!(text.contains(&at), "{on}: {at:?} is over the text {text:?}");
        VisualTestContext::from_window(h.any, cx).simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        let view = h.window.update(cx, |wb, _, _| wb.active_view()).unwrap();
        let cursor = view
            .unwrap()
            .read_with(cx, |v, _| v.editor().cursor_position());
        assert_eq!(cursor, (1, 1), "{on}");
    };
    press(cx, "notification-toasts");
    h.window
        .update(cx, |wb, window, cx| wb.show_notification_center(window, cx))
        .unwrap();
    cx.run_until_parked();
    press(cx, "notification-center");
}
