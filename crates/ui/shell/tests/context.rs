//! Context keys per window, and the user's keybindings.json.
mod support;

use gpui::TestAppContext;
use nv_shell::{Workbench, load_user_keybindings};
use support::setup;

#[gpui::test]
fn quick_open_state_belongs_to_its_window(cx: &mut TestAppContext) {
    let a = setup(cx);
    let b = cx.add_window(Workbench::new);
    b.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(a.any, "cmd-shift-p");
    assert!(a.context_true(cx, "inQuickOpen"));
    let b_quick_open = |cx: &mut TestAppContext| {
        b.update(cx, |wb, _, cx| wb.context(cx).is_true("inQuickOpen"))
            .unwrap()
    };
    assert!(!b_quick_open(cx), "the other window's palette is closed");

    // Escape in B resolves against B's keys: it closes nothing in A.
    cx.simulate_keystrokes(b.into(), "escape");
    assert!(a.context_true(cx, "inQuickOpen"));
    assert!(
        a.window
            .update(cx, |wb, _, _| wb.palette.is_some())
            .unwrap()
    );

    cx.simulate_keystrokes(a.any, "escape");
    assert!(!a.context_true(cx, "inQuickOpen"));
    // Application keys show through every window.
    assert!(a.context_true(cx, "isMac"));
    assert!(
        b.update(cx, |wb, _, cx| wb.context(cx).is_true("isMac"))
            .unwrap()
    );
}

#[gpui::test]
fn editor_keys_come_from_the_focused_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(!h.context_true(cx, "editorTextFocus"));
    let path = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &path);
    assert!(h.context_true(cx, "editorTextFocus"));
    assert_eq!(
        h.context(cx).get("editorLangId").cloned(),
        Some(nv_keymap::Value::Str("rust".into()))
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(
        !h.context_true(cx, "editorTextFocus"),
        "the palette has focus"
    );
}

#[gpui::test]
fn user_keybindings_override_and_remove_defaults(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file(
        "keybindings.json",
        r#"// Place your key bindings in this file to override the defaults
[
  { "key": "cmd+b", "command": "workbench.action.togglePanel" },
  { "key": "shift+cmd+p", "command": "-workbench.action.showCommands" },
  { "key": "cmd+9", "command": "no.such.command" },
]"#,
    );
    let report = cx.update(|cx| load_user_keybindings(cx, &path)).unwrap();
    assert_eq!(
        (report.loaded, report.removed, report.dropped_unregistered),
        (1, 1, 1)
    );
    cx.simulate_keystrokes(h.any, "cmd-b");
    let (panel, sidebar) = h
        .window
        .update(cx, |wb, _, _| (wb.panel_visible, wb.sidebar_visible))
        .unwrap();
    assert!(
        panel && sidebar,
        "cmd+b now toggles the panel, not the sidebar"
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(
        !h.context_true(cx, "inQuickOpen"),
        "shift+cmd+p was removed"
    );
    cx.simulate_keystrokes(h.any, "f1");
    assert!(
        h.context_true(cx, "inQuickOpen"),
        "F1 still opens the palette"
    );
}

#[gpui::test]
fn a_missing_keybindings_file_is_not_an_error(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing = h.dir.join("nope.json");
    assert!(
        cx.update(|cx| load_user_keybindings(cx, &missing))
            .is_none()
    );
}

#[gpui::test]
fn a_user_removal_only_removes_defaults(cx: &mut TestAppContext) {
    let h = setup(cx);
    // VS Code `handleRemovals`: `-command` never removes a user binding, whatever the order.
    let path = h.file(
        "keybindings.json",
        r#"[
  { "key": "cmd+b", "command": "workbench.action.togglePanel" },
  { "key": "cmd+b", "command": "-workbench.action.togglePanel" },
]"#,
    );
    cx.update(|cx| load_user_keybindings(cx, &path)).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-b");
    assert!(
        h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap(),
        "the user's cmd+b survives the user's own removal"
    );
}

#[gpui::test]
fn a_bom_and_skipped_entries_are_reported(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.file(
        "keybindings.json",
        "\u{feff}[{ \"key\": \"cmd+b\", \"command\": \"workbench.action.togglePanel\" },\n\
         { \"key\": \"cmd+9\", \"command\": \"no.such.command\" },\n\
         { \"key\": 3 }]",
    );
    let report = cx.update(|cx| load_user_keybindings(cx, &path)).unwrap();
    assert_eq!(
        (
            report.loaded,
            report.dropped_unregistered,
            report.dropped_invalid
        ),
        (1, 1, 1)
    );
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.status_message()).unwrap(),
        Some("2 keybindings in keybindings.json were skipped".into())
    );
    // A window opened later shows it too.
    let later = cx.add_window(Workbench::new);
    assert_eq!(
        later.update(cx, |wb, _, _| wb.status_message()).unwrap(),
        Some("2 keybindings in keybindings.json were skipped".into())
    );
    cx.simulate_keystrokes(h.any, "cmd-b");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}
