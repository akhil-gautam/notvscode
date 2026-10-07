//! The native menu bar from its table: VS Code's top-level menus, the application and Window
//! menus, disabled "pending" items, checks and enabled states that follow the context keys.
mod support;

use gpui::{OwnedMenu, OwnedMenuItem, TestAppContext};
use nv_command::Args;
use nv_shell::{
    Commands,
    menu_table::{self, WindowItem},
    menus::{RunCommand, WindowOps, refresh_dynamic},
};
use nv_workspace::OpenMode;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use support::{
    Harness,
    menus::{bar, entries, find, gpui_keys, outline, shown_shortcut},
    setup,
};

const PENDING: &str = "tests/fixtures/menu-pending.txt";

fn run(h: &Harness, cx: &mut TestAppContext, command: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(command, &Args::none(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn refresh(cx: &mut TestAppContext) {
    cx.update(refresh_dynamic);
}

fn open(h: &Harness, cx: &mut TestAppContext, name: &str) {
    let path = h.file(name, &format!("{name}\nline two\nline three\n"));
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, OpenMode::Pinned, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn the_menu_bar_lists_vs_codes_top_level_menus_in_order(cx: &mut TestAppContext) {
    setup(cx);
    let names: Vec<String> = bar(cx).iter().map(|m| m.name.to_string()).collect();
    assert_eq!(
        names,
        [
            "notvscode",
            "File",
            "Edit",
            "Selection",
            "View",
            "Go",
            "Run",
            "Terminal",
            "Window",
            "Help"
        ]
    );
}

#[gpui::test]
fn the_application_menu_has_about_updates_preferences_services_hide_and_quit(
    cx: &mut TestAppContext,
) {
    setup(cx);
    let menus = bar(cx);
    let mut out = Vec::new();
    outline(&menus[0], 0, &mut out);
    let expected = "\
About notvscode → workbench.action.showAboutDialog
Check for Updates... → update.checkForUpdate
---
> Preferences
  Settings → workbench.action.openSettings
  Keyboard Shortcuts → workbench.action.openGlobalKeybindings
  Snippets → workbench.action.openSnippets
  > Themes
    Color Theme → workbench.action.selectTheme
---
[Services]
---
Hide notvscode (app)
Hide Others (app)
Show All (app)
---
Quit notvscode → workbench.action.quit";
    assert_eq!(out.join("\n"), expected);
    assert!(
        find(cx, "notvscode", "Check for Updates...").disabled,
        "there is no updater"
    );
    assert!(!find(cx, "notvscode", "About notvscode").disabled);
}

#[gpui::test]
fn the_window_menu_has_minimize_zoom_switch_window_and_bring_all_to_front(cx: &mut TestAppContext) {
    setup(cx);
    let menus = bar(cx);
    let window = menus.iter().find(|m| m.name == "Window").unwrap();
    let mut out = Vec::new();
    outline(window, 0, &mut out);
    assert_eq!(
        out,
        [
            "Minimize (app)",
            "Zoom (app)",
            "---",
            "Switch Window... → workbench.action.quickSwitchWindow",
            "---",
            "Bring All to Front (app)"
        ]
    );
    assert!(find(cx, "Window", "Switch Window...").disabled, "pending");
    assert!(!find(cx, "Window", "Minimize").disabled);
    // Window sits before Help.
    let names: Vec<_> = menus.iter().map(|m| m.name.to_string()).collect();
    assert_eq!(names[names.len() - 2..], ["Window", "Help"]);
}

#[gpui::test]
fn minimize_and_zoom_call_the_window(cx: &mut TestAppContext) {
    // The test platform's window does not implement minimize or zoom: record the calls.
    let _h = setup(cx);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    cx.update(|cx| {
        cx.set_global(WindowOps(Rc::new(move |item, _window, _cx| {
            seen.borrow_mut().push(item)
        })))
    });
    cx.update(|cx| cx.dispatch_action(&WindowItem::Minimize));
    cx.run_until_parked();
    cx.update(|cx| cx.dispatch_action(&WindowItem::Zoom));
    cx.run_until_parked();
    assert_eq!(*calls.borrow(), [WindowItem::Minimize, WindowItem::Zoom]);
}

/// Items that are registered but disabled while the window's state says so.
const STATEFUL: [&str; 4] = [
    "workbench.action.navigateBack",
    "workbench.action.navigateForward",
    "workbench.action.navigateToLastEditLocation",
    "workbench.action.reopenClosedEditor",
];

#[gpui::test]
fn every_menu_item_is_enabled_or_in_the_pending_set(cx: &mut TestAppContext) {
    setup(cx);
    let registered: Vec<&'static str> = cx.update(|cx| {
        let reg = &cx.global::<Commands>().0;
        menu_table::all_command_ids()
            .into_iter()
            .filter(|id| reg.contains(id))
            .collect()
    });
    let mut pending = BTreeMap::new();
    for e in entries(cx) {
        let Some(id) = e.id else { continue };
        if registered.contains(&id) {
            assert!(
                !e.disabled || STATEFUL.contains(&id),
                "{} > {}: `{id}` is registered but the item is disabled",
                e.path,
                e.name
            );
        } else {
            assert!(
                e.disabled,
                "{} > {}: `{id}` is not registered but the item is enabled",
                e.path, e.name
            );
            pending.insert(id, ());
        }
    }
    let text: String = pending.keys().map(|id| format!("{id}\n")).collect();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(PENDING);
    if std::env::var_os("NV_BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let fixture = std::fs::read_to_string(&path).unwrap_or_default();
    let listed: Vec<&str> = fixture.lines().collect();
    for id in &listed {
        assert!(
            !registered.contains(id),
            "`{id}` is registered now: remove {id} from menu-pending.txt"
        );
    }
    assert_eq!(
        text, fixture,
        "the pending menu items changed; review and re-bless with NV_BLESS=1"
    );
}

fn titles(menu: &OwnedMenu, out: &mut Vec<String>) {
    let mut seen = Vec::new();
    for item in &menu.items {
        match item {
            OwnedMenuItem::Action { name, .. } => seen.push(name.clone()),
            OwnedMenuItem::Submenu(sub) => {
                seen.push(sub.name.to_string());
                titles(sub, out);
            }
            _ => {}
        }
    }
    let mut dup = seen.clone();
    dup.sort();
    dup.dedup();
    if dup.len() != seen.len() {
        out.push(format!("{}: {seen:?}", menu.name));
    }
}

#[gpui::test]
fn no_two_items_in_a_menu_share_a_title(cx: &mut TestAppContext) {
    setup(cx);
    let mut dups = Vec::new();
    for m in &bar(cx) {
        titles(m, &mut dups);
    }
    assert!(dups.is_empty(), "{dups:?}");
}

#[gpui::test]
fn items_with_a_toggled_state_show_a_check_that_follows_the_context_keys(cx: &mut TestAppContext) {
    let h = setup(cx);
    let view = |cx: &mut TestAppContext| {
        (
            find(cx, "View > Appearance", "Primary Side Bar").checked,
            find(cx, "View > Appearance", "Secondary Side Bar").checked,
            find(cx, "View > Appearance", "Panel").checked,
            find(cx, "View > Appearance", "Status Bar").checked,
        )
    };
    refresh(cx);
    assert_eq!(
        view(cx),
        (true, true, false, true),
        "the chat side bar shows at first"
    );
    run(&h, cx, "workbench.action.toggleSidebarVisibility");
    run(&h, cx, "workbench.action.toggleAuxiliaryBar");
    run(&h, cx, "workbench.action.togglePanel");
    refresh(cx);
    assert_eq!(view(cx), (false, false, true, true));
    run(&h, cx, "workbench.action.toggleSidebarVisibility");
    refresh(cx);
    assert!(find(cx, "View > Appearance", "Primary Side Bar").checked);
    // A setting-driven check: Auto Save is on once `files.autoSave` is not `off`.
    assert!(!find(cx, "File", "Auto Save").checked);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{ "files.autoSave": "afterDelay", "editor.wordWrap": "on" }"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    refresh(cx);
    assert!(find(cx, "File", "Auto Save").checked);
    assert!(find(cx, "View", "Word Wrap").checked);
}

#[gpui::test]
fn go_back_and_forward_are_enabled_only_when_history_allows(cx: &mut TestAppContext) {
    let h = setup(cx);
    refresh(cx);
    let state = |cx: &mut TestAppContext| {
        (
            find(cx, "Go", "Back").disabled,
            find(cx, "Go", "Forward").disabled,
        )
    };
    assert_eq!(state(cx), (true, true), "a fresh window");
    for n in ["a.txt", "b.txt", "c.txt"] {
        open(&h, cx, n);
    }
    refresh(cx);
    assert_eq!(state(cx), (false, true), "three files visited");
    run(&h, cx, "workbench.action.navigateBack");
    refresh(cx);
    assert_eq!(state(cx), (false, false), "back made forward possible");
}

#[gpui::test]
fn the_menu_states_refresh_by_themselves_after_a_frame(cx: &mut TestAppContext) {
    let h = setup(cx);
    for n in ["a.txt", "b.txt"] {
        open(&h, cx, n);
    }
    // No explicit refresh: the workbench notices the changed facts when it renders.
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!find(cx, "Go", "Back").disabled);
}

#[gpui::test]
fn reopen_closed_editor_is_enabled_only_after_a_close(cx: &mut TestAppContext) {
    let h = setup(cx);
    refresh(cx);
    let item = |cx: &mut TestAppContext| find(cx, "File > Open Recent", "Reopen Closed Editor");
    assert!(item(cx).disabled);
    open(&h, cx, "a.txt");
    refresh(cx);
    assert!(item(cx).disabled, "nothing closed yet");
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    refresh(cx);
    assert!(!item(cx).disabled);
    cx.simulate_keystrokes(h.any, "cmd-shift-t");
    cx.run_until_parked();
    refresh(cx);
    assert!(item(cx).disabled, "the only closed editor came back");
}

#[gpui::test]
fn menu_items_show_vs_codes_keybindings(cx: &mut TestAppContext) {
    setup(cx);
    for (id, keys) in [
        ("workbench.action.closeActiveEditor", "cmd-w"),
        ("workbench.action.navigateBack", "ctrl--"),
        ("workbench.action.reopenClosedEditor", "shift-cmd-t"),
    ] {
        assert_eq!(
            shown_shortcut(cx, &RunCommand(id)),
            Some(gpui_keys(keys)),
            "{id}"
        );
    }
    assert_eq!(
        shown_shortcut(cx, &WindowItem::Minimize),
        Some(gpui_keys("cmd-m"))
    );
    assert_eq!(
        shown_shortcut(cx, &RunCommand("workbench.action.toggleZenMode")),
        None,
        "a chord has no key equivalent"
    );
}
