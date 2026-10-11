//! The native menu bar from its table: VS Code's top-level menus, the application and Window
//! menus, disabled "pending" items, checks and enabled states that follow the context keys.
use crate::support;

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

fn write_user_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

/// A frame later, with no explicit `refresh_dynamic`: the workbench notices on its own.
fn next_frame(h: &Harness, cx: &mut TestAppContext) {
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
}

#[gpui::test]
fn setting_driven_checks_follow_a_settings_change_without_a_refresh(cx: &mut TestAppContext) {
    let h = setup(cx);
    next_frame(&h, cx);
    let checks = |cx: &mut TestAppContext| {
        (
            find(cx, "File", "Auto Save").checked,
            find(cx, "View", "Word Wrap").checked,
            find(cx, "View > Appearance", "Sticky Scroll").checked,
            find(cx, "View > Appearance", "Breadcrumbs").checked,
            find(cx, "View > Appearance", "Minimap").checked,
            find(cx, "View > Appearance", "Render Control Characters").checked,
        )
    };
    assert_eq!(
        checks(cx),
        (false, false, true, true, true, true),
        "VS Code's defaults"
    );
    write_user_settings(
        &h,
        cx,
        r#"{ "files.autoSave": "afterDelay", "editor.wordWrap": "on",
             "editor.stickyScroll.enabled": false, "breadcrumbs.enabled": false,
             "editor.minimap.enabled": false, "editor.renderControlCharacters": false }"#,
    );
    next_frame(&h, cx);
    assert_eq!(checks(cx), (true, true, false, false, false, false));
    write_user_settings(&h, cx, "{}");
    next_frame(&h, cx);
    assert_eq!(
        checks(cx),
        (false, false, true, true, true, true),
        "back to the defaults"
    );
}

#[gpui::test]
fn the_side_bar_move_item_names_the_side_it_moves_to(cx: &mut TestAppContext) {
    let h = setup(cx);
    next_frame(&h, cx);
    let appearance = |cx: &mut TestAppContext| -> Vec<String> {
        entries(cx)
            .into_iter()
            .filter(|e| e.path == "View > Appearance" && e.name.starts_with("Move Primary"))
            .map(|e| e.name)
            .collect()
    };
    assert_eq!(appearance(cx), ["Move Primary Side Bar Right"]);
    write_user_settings(&h, cx, r#"{ "workbench.sideBar.location": "right" }"#);
    next_frame(&h, cx);
    assert_eq!(appearance(cx), ["Move Primary Side Bar Left"]);
}

#[gpui::test]
fn tab_bar_and_panel_position_items_show_their_state(cx: &mut TestAppContext) {
    let h = setup(cx);
    next_frame(&h, cx);
    let state = |cx: &mut TestAppContext, path: &str, names: &[&str]| -> Vec<bool> {
        names.iter().map(|n| find(cx, path, n).checked).collect()
    };
    let tabs = |cx: &mut TestAppContext| {
        state(
            cx,
            "View > Appearance > Tab Bar",
            &["Multiple Tabs", "Single Tab", "Hidden"],
        )
    };
    assert_eq!(tabs(cx), [true, false, false]);
    write_user_settings(&h, cx, r#"{ "workbench.editor.showTabs": "none" }"#);
    next_frame(&h, cx);
    assert_eq!(tabs(cx), [false, false, true]);
    assert_eq!(
        state(
            cx,
            "View > Appearance > Panel Position",
            &["Top", "Left", "Right", "Bottom"]
        ),
        [false, false, false, true],
        "the panel is at the bottom"
    );
    assert_eq!(
        state(
            cx,
            "View > Appearance > Align Panel",
            &["Center", "Justify", "Left", "Right"]
        ),
        [true, false, false, false]
    );
}

#[gpui::test]
fn the_render_whitespace_submenu_checks_the_mode_in_effect(cx: &mut TestAppContext) {
    let h = setup(cx);
    next_frame(&h, cx);
    let modes = ["None", "Boundary", "Selection", "Trailing", "All"];
    let checked = |cx: &mut TestAppContext| -> Vec<bool> {
        modes
            .iter()
            .map(|n| find(cx, "View > Appearance > Render Whitespace", n).checked)
            .collect()
    };
    // `editor.renderWhitespace` defaults to selection.
    assert_eq!(checked(cx), [false, false, true, false, false]);
    write_user_settings(&h, cx, r#"{ "editor.renderWhitespace": "boundary" }"#);
    next_frame(&h, cx);
    assert_eq!(checked(cx), [false, true, false, false, false]);
}

#[gpui::test]
fn the_appearance_and_terminal_menus_follow_the_bundle_s_groups(cx: &mut TestAppContext) {
    setup(cx);
    let menus = bar(cx);
    let outline_of = |name: &str| {
        let m = menus.iter().find(|m| m.name == name).unwrap();
        let mut out = Vec::new();
        outline(m, 0, &mut out);
        out
    };
    // 3_workbench_layout_move, 4_editor and 5_zoom end the Appearance submenu.
    let view = outline_of("View");
    let a = view.iter().position(|l| l == "> Appearance").unwrap();
    let tail: Vec<&str> = view[a + 1..]
        .iter()
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.trim_start())
        .filter(|l| !l.starts_with("Left ") && !l.starts_with("Right "))
        .collect();
    let zoom = tail.iter().position(|l| l.starts_with("Zoom In")).unwrap();
    assert_eq!(tail[zoom - 1], "---", "5_zoom is its own group");
    assert_eq!(
        tail[zoom - 12..zoom],
        [
            "---",
            "Minimap → editor.action.toggleMinimap",
            "Breadcrumbs → breadcrumbs.toggle",
            "Sticky Scroll → editor.action.toggleStickyScroll",
            // `EditorRenderWhitespaceSubmenu`: group 1_config, orders 1 to 5.
            "> Render Whitespace",
            "None → editor.action.renderWhitespace.none",
            "Boundary → editor.action.renderWhitespace.boundary",
            "Selection → editor.action.renderWhitespace.selection",
            "Trailing → editor.action.renderWhitespace.trailing",
            "All → editor.action.renderWhitespace.all",
            "Render Control Characters → editor.action.toggleRenderControlCharacter",
            "---",
        ]
    );
    assert!(
        view.iter().all(|l| !l.contains("Overtype")),
        "Toggle Overtype is not a menu bar item"
    );
    let edit = outline_of("Edit");
    assert!(
        edit.iter()
            .all(|l| !l.contains("Copy As") && !l.contains("Syntax Highlighting")),
        "Copy As has no menu bar item, so no submenu"
    );
    assert_eq!(
        outline_of("Terminal"),
        [
            "New Terminal → workbench.action.terminal.new",
            "New Terminal Window → workbench.action.terminal.newInNewWindow",
            "Split Terminal → workbench.action.terminal.split",
            "---",
            "Run Task... → workbench.action.tasks.runTask",
            "Run Build Task... → workbench.action.tasks.build",
            "Run Active File → workbench.action.terminal.runActiveFile",
            "Run Selected Text → workbench.action.terminal.runSelectedText",
        ]
    );
}

#[gpui::test]
fn view_editor_layout_follows_the_bundle_s_layout_menu(cx: &mut TestAppContext) {
    setup(cx);
    let menus = bar(cx);
    let view = menus.iter().find(|m| m.name == "View").unwrap();
    let mut lines = Vec::new();
    outline(view, 0, &mut lines);
    let at = lines
        .iter()
        .position(|l| l == "> Editor Layout")
        .expect("View > Editor Layout");
    let appearance = lines.iter().position(|l| l == "> Appearance").unwrap();
    assert!(
        appearance < at,
        "Editor Layout follows Appearance (group 2_appearance, order 2)"
    );
    let inner: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.trim_start())
        .collect();
    assert_eq!(
        inner,
        [
            "Split Up → workbench.action.splitEditorUp",
            "Split Down → workbench.action.splitEditorDown",
            "Split Left → workbench.action.splitEditorLeft",
            "Split Right → workbench.action.splitEditorRight",
            "---",
            "Move Editor into New Window → workbench.action.moveEditorToNewWindow",
            "Copy Editor into New Window → workbench.action.copyEditorToNewWindow",
            "---",
            "Single → workbench.action.editorLayoutSingle",
            "Two Columns → workbench.action.editorLayoutTwoColumns",
            "Three Columns → workbench.action.editorLayoutThreeColumns",
            "Two Rows → workbench.action.editorLayoutTwoRows",
            "Three Rows → workbench.action.editorLayoutThreeRows",
            "Grid (2x2) → workbench.action.editorLayoutTwoByTwoGrid",
            "Two Rows Right → workbench.action.editorLayoutTwoRowsRight",
            "Two Columns Bottom → workbench.action.editorLayoutTwoColumnsBottom",
            "---",
            "Flip Layout → workbench.action.toggleEditorGroupLayout",
        ]
    );
    // The layouts and the splits are real commands; Flip Layout is enabled.
    for name in ["Flip Layout", "Single", "Grid (2x2)", "Split Right"] {
        assert!(
            !find(cx, "View > Editor Layout", name).disabled,
            "{name} is enabled"
        );
    }
    // The new-window rows have no command yet.
    assert!(find(cx, "View > Editor Layout", "Move Editor into New Window").disabled);
}

/// A frame without a keystroke (two Escapes in a row leave Zen Mode).
fn frame(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |_, window, _| window.refresh())
        .unwrap();
    cx.run_until_parked();
}

fn rows_in(cx: &mut TestAppContext, path: &str) -> Vec<(String, Option<&'static str>, bool)> {
    entries(cx)
        .into_iter()
        .filter(|e| e.path == path)
        .map(|e| (e.name, e.id, e.checked))
        .collect()
}

/// `EditorTabsBarShowTabsSubmenu` is `when: !inZenMode`; `EditorTabsBarShowTabsZenModeSubmenu`
/// is `when: inZenMode` with the zen* commands, toggled from `config.zenMode.showTabs`.
#[gpui::test]
fn in_zen_mode_the_tab_bar_submenu_runs_the_zen_commands(cx: &mut TestAppContext) {
    let h = setup(cx);
    frame(&h, cx);
    let plain = rows_in(cx, "View > Appearance > Tab Bar");
    assert_eq!(plain[1].1, Some("workbench.action.showEditorTab"));
    run(&h, cx, "workbench.action.toggleZenMode");
    frame(&h, cx);
    let zen = rows_in(cx, "View > Appearance > Tab Bar");
    let ids: Vec<_> = zen.iter().map(|r| r.1).collect();
    assert_eq!(
        ids,
        [
            Some("workbench.action.zenShowMultipleEditorTabs"),
            Some("workbench.action.zenShowEditorTab"),
            Some("workbench.action.zenHideEditorTabs"),
        ],
        "{zen:?}"
    );
    let checks: Vec<_> = zen.iter().map(|r| r.2).collect();
    assert_eq!(checks, [true, false, false]);
    write_user_settings(&h, cx, r#"{ "zenMode.showTabs": "single" }"#);
    frame(&h, cx);
    let checks: Vec<_> = rows_in(cx, "View > Appearance > Tab Bar")
        .iter()
        .map(|r| r.2)
        .collect();
    assert_eq!(
        checks,
        [false, true, false],
        "the check follows zenMode.showTabs"
    );
    run(&h, cx, "workbench.action.toggleZenMode");
    frame(&h, cx);
    assert_eq!(
        rows_in(cx, "View > Appearance > Tab Bar")[1].1,
        Some("workbench.action.showEditorTab")
    );
}

/// `workbench.action.activityBarLocation.default` / `.hide` write
/// `workbench.activityBar.location` and are toggled by its value.
#[gpui::test]
fn the_activity_bar_position_rows_are_live_and_checked(cx: &mut TestAppContext) {
    let h = setup(cx);
    write_user_settings(&h, cx, "{}");
    next_frame(&h, cx);
    let path = "View > Appearance > Activity Bar Position";
    let rows = rows_in(cx, path);
    assert_eq!(rows.len(), 4);
    let state = |cx: &mut TestAppContext| {
        entries(cx)
            .into_iter()
            .filter(|e| e.path == path)
            .map(|e| (e.name, e.checked, e.disabled))
            .collect::<Vec<_>>()
    };
    let s = state(cx);
    assert_eq!(s[0], ("Default".to_string(), true, false));
    assert_eq!(s[3], ("Hidden".to_string(), false, false));
    run(&h, cx, "workbench.action.activityBarLocation.hide");
    next_frame(&h, cx);
    let s = state(cx);
    assert_eq!((s[0].1, s[3].1), (false, true));
    run(&h, cx, "workbench.action.activityBarLocation.default");
    next_frame(&h, cx);
    let s = state(cx);
    assert_eq!((s[0].1, s[3].1), (true, false));
}
