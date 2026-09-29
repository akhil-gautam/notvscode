//! The native menu bar: VS Code's menus, each item a registered command.
mod support;

use gpui::{OwnedMenu, OwnedMenuItem, TestAppContext};
use nv_shell::{Commands, menus::RunCommand};
use support::setup;

/// `(menu path, label, command id)` for every command item, depth first.
fn commands(menu: &OwnedMenu, path: &str, out: &mut Vec<(String, String, &'static str)>) {
    for item in &menu.items {
        match item {
            OwnedMenuItem::Action { name, action, .. } => {
                let run = action
                    .as_any()
                    .downcast_ref::<RunCommand>()
                    .expect("every item is a RunCommand");
                out.push((path.to_string(), name.clone(), run.0));
            }
            OwnedMenuItem::Submenu(sub) => commands(sub, &format!("{path} > {}", sub.name), out),
            _ => {}
        }
    }
}

fn menu_commands(cx: &mut TestAppContext) -> Vec<(String, String, &'static str)> {
    let menus = cx.update(|cx| cx.get_menus()).expect("menus are set");
    let mut out = Vec::new();
    for m in &menus {
        commands(m, &m.name, &mut out);
    }
    out
}

#[gpui::test]
fn the_menu_bar_has_vs_codes_menus(cx: &mut TestAppContext) {
    setup(cx);
    let names: Vec<String> = cx
        .update(|cx| cx.get_menus())
        .unwrap()
        .iter()
        .map(|m| m.name.to_string())
        .collect();
    assert_eq!(
        names,
        [
            "notvscode",
            "File",
            "Edit",
            "Selection",
            "View",
            "Go",
            "Help"
        ]
    );
    let items = menu_commands(cx);
    assert!(items.contains(&(
        "notvscode".into(),
        "Quit notvscode".into(),
        "workbench.action.quit"
    )));
    assert!(items.contains(&(
        "View > Appearance".into(),
        "Primary Side Bar".into(),
        "workbench.action.toggleSidebarVisibility"
    )));
}

#[gpui::test]
fn every_menu_item_runs_a_registered_command(cx: &mut TestAppContext) {
    setup(cx);
    let items = menu_commands(cx);
    assert!(items.len() >= 20);
    cx.update(|cx| {
        let reg = &cx.global::<Commands>().0;
        for (menu, label, id) in &items {
            assert!(
                reg.contains(id),
                "{menu} > {label}: `{id}` is not registered"
            );
        }
    });
}

#[gpui::test]
fn choosing_an_item_runs_its_command(cx: &mut TestAppContext) {
    let h = setup(cx);
    let panel = |cx: &mut TestAppContext| h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap();
    assert!(!panel(cx));
    // What gpui does when the user picks View > Appearance > Panel.
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.togglePanel")));
    cx.run_until_parked();
    assert!(panel(cx));
}

#[gpui::test]
fn next_and_previous_editor_cycle_through_tabs(cx: &mut TestAppContext) {
    let h = setup(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        let path = h.file(name, name);
        h.open(cx, &path);
    }
    let active = |cx: &mut TestAppContext| h.window.update(cx, |wb, _, _| wb.active).unwrap();
    assert_eq!(active(cx), Some(2));
    cx.simulate_keystrokes(h.any, "cmd-}");
    assert_eq!(active(cx), Some(0), "shift+cmd+] wraps to the first tab");
    cx.simulate_keystrokes(h.any, "alt-cmd-left");
    assert_eq!(active(cx), Some(2), "alt+cmd+left wraps back");
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.previousEditor")));
    cx.run_until_parked();
    assert_eq!(active(cx), Some(1));
    assert_eq!(h.title(cx), "b.txt — notvscode");
}
