//! The native menu bar: VS Code's menus, each item a registered command.
mod support;

use gpui::{OwnedMenu, OwnedMenuItem, TestAppContext};
use nv_shell::{
    Commands,
    keys::DeclinedKeystroke,
    menus::{AppMenuAction, RunCommand, is_declined_key_equivalent, menu_shortcut},
};
use support::setup;

/// `(menu path, label, command id)` for every command item, depth first.
fn commands(menu: &OwnedMenu, path: &str, out: &mut Vec<(String, String, &'static str)>) {
    for item in &menu.items {
        match item {
            OwnedMenuItem::Action { name, action, .. } => {
                if let Some(run) = action.as_any().downcast_ref::<RunCommand>() {
                    out.push((path.to_string(), name.clone(), run.0));
                } else {
                    assert!(
                        action.as_any().downcast_ref::<AppMenuAction>().is_some(),
                        "{name}: neither a RunCommand nor an application item"
                    );
                }
            }
            OwnedMenuItem::Submenu(sub) => commands(sub, &format!("{path} > {}", sub.name), out),
            _ => {}
        }
    }
}

/// Every entry as text, depth first: `label → id`, `label (app)`, `---`, `[Services]`,
/// `> Submenu`.
fn outline(menu: &OwnedMenu, depth: usize, out: &mut Vec<String>) {
    let pad = "  ".repeat(depth);
    for item in &menu.items {
        out.push(match item {
            OwnedMenuItem::Action { name, action, .. } => {
                match action.as_any().downcast_ref::<RunCommand>() {
                    Some(run) => format!("{pad}{name} → {}", run.0),
                    None => format!("{pad}{name} (app)"),
                }
            }
            OwnedMenuItem::Separator => format!("{pad}---"),
            OwnedMenuItem::SystemMenu(m) => format!("{pad}[{}]", m.name),
            OwnedMenuItem::Submenu(sub) => {
                out.push(format!("{pad}> {}", sub.name));
                outline(sub, depth + 1, out);
                continue;
            }
        });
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
fn the_menu_bar_has_vs_codes_menus_in_order(cx: &mut TestAppContext) {
    setup(cx);
    let menus = cx.update(|cx| cx.get_menus()).unwrap();
    let mut out = Vec::new();
    for m in &menus {
        out.push(format!("# {}", m.name));
        outline(m, 1, &mut out);
    }
    let expected = "\
# notvscode
  About notvscode → workbench.action.showAboutDialog
  ---
  [Services]
  ---
  Hide notvscode (app)
  Hide Others (app)
  Show All (app)
  ---
  Quit notvscode → workbench.action.quit
# File
  New Text File → workbench.action.files.newUntitledFile
  ---
  Open... → workbench.action.files.openFileFolder
  ---
  Save → workbench.action.files.save
  Save As... → workbench.action.files.saveAs
  ---
  Close Editor → workbench.action.closeActiveEditor
# Edit
  Undo → undo
  Redo → redo
  ---
  Cut → editor.action.clipboardCutAction
  Copy → editor.action.clipboardCopyAction
  Paste → editor.action.clipboardPasteAction
  ---
  Toggle Line Comment → editor.action.commentLine
# Selection
  Select All → editor.action.selectAll
  ---
  Copy Line Up → editor.action.copyLinesUpAction
  Copy Line Down → editor.action.copyLinesDownAction
  Move Line Up → editor.action.moveLinesUpAction
  Move Line Down → editor.action.moveLinesDownAction
  ---
  Add Cursor Above → editor.action.insertCursorAbove
  Add Cursor Below → editor.action.insertCursorBelow
  Add Next Occurrence → editor.action.addSelectionToNextFindMatch
# View
  Command Palette... → workbench.action.showCommands
  ---
  > Appearance
    Primary Side Bar → workbench.action.toggleSidebarVisibility
    Panel → workbench.action.togglePanel
# Go
  > Switch Editor
    Next Editor → workbench.action.nextEditor
    Previous Editor → workbench.action.previousEditor
# Help
  Show All Commands → workbench.action.showCommands";
    assert_eq!(out.join("\n"), expected);
}

/// The shortcut gpui shows next to the item for `action`, as gpui writes it.
fn shown_shortcut(cx: &mut TestAppContext, action: &dyn gpui::Action) -> Option<String> {
    cx.update(|cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap.bindings_for_action(action).next().map(|b| {
            b.keystrokes()
                .iter()
                .map(|k| k.inner().unparse())
                .collect::<Vec<_>>()
                .join(" ")
        })
    })
}

fn gpui_keys(s: &str) -> String {
    gpui::Keystroke::parse(s).unwrap().unparse()
}

#[gpui::test]
fn menu_items_show_their_resolved_keybindings(cx: &mut TestAppContext) {
    setup(cx);
    for (id, keys) in [
        ("workbench.action.files.save", "cmd-s"),
        ("workbench.action.files.saveAs", "shift-cmd-s"),
        ("workbench.action.quit", "cmd-q"),
        ("workbench.action.showCommands", "shift-cmd-p"),
        ("editor.action.clipboardCopyAction", "cmd-c"),
        ("workbench.action.nextEditor", "alt-cmd-right"),
        ("workbench.action.toggleSidebarVisibility", "cmd-b"),
    ] {
        assert_eq!(
            shown_shortcut(cx, &RunCommand(id)),
            Some(gpui_keys(keys)),
            "{id}"
        );
    }
    assert_eq!(
        shown_shortcut(cx, &AppMenuAction::Hide),
        Some(gpui_keys("cmd-h"))
    );
    // A user binding moves the shortcut.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keybindings.json");
    std::fs::write(
        &path,
        r#"[{ "key": "ctrl+s", "command": "workbench.action.files.save" }]"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_keybindings(cx, &path));
    assert_eq!(
        shown_shortcut(cx, &RunCommand("workbench.action.files.save")),
        Some(gpui_keys("ctrl-s"))
    );
    assert_eq!(
        menu_shortcut("cmd+k cmd+s"),
        None,
        "chords have no key equivalent"
    );
    assert_eq!(menu_shortcut("shift+cmd+["), Some("shift-cmd-[".into()));
}

#[gpui::test]
fn a_menu_key_equivalent_of_a_declined_key_does_not_run(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "");
    h.open(cx, &p);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    // cmd+z with the palette focused: undo is an editor command, so the interceptor lets
    // the key through, and gpui's label-only binding does not dispatch it either.
    cx.simulate_keystrokes(h.any, "cmd-z");
    let declined = cx.update(|cx| cx.global::<DeclinedKeystroke>().clone());
    // AppKit would now hand the key to the Edit > Undo item as its key equivalent.
    cx.update(|cx| cx.dispatch_action(&RunCommand("undo")));
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "escape");
    assert_eq!(h.text(cx), "x");
    // Choosing the item with the mouse later does run it.
    let later = |d: &DeclinedKeystroke| {
        is_declined_key_equivalent(d, Some("cmd+z"), d.at + std::time::Duration::from_secs(1))
    };
    assert!(!later(&declined));
    assert!(is_declined_key_equivalent(
        &declined,
        Some("cmd+z"),
        declined.at
    ));
    assert!(!is_declined_key_equivalent(
        &declined,
        Some("cmd+y"),
        declined.at
    ));
}

#[gpui::test]
fn about_shows_the_version(cx: &mut TestAppContext) {
    let _h = setup(cx);
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.showAboutDialog")));
    cx.run_until_parked();
    let (message, detail) = cx.pending_prompt().expect("the About dialog");
    assert_eq!(message, "notvscode");
    let version = format!("Version: {}", env!("CARGO_PKG_VERSION"));
    assert!(detail.starts_with(&version), "{detail}");
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
}

/// CC-BY-4.0 §3(a)(1): the bundled, modified Codicons font is credited where users see it,
/// with its licence, a pointer to the warranty disclaimer, and the modification.
#[gpui::test]
fn about_credits_the_codicons_font(cx: &mut TestAppContext) {
    let _h = setup(cx);
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.showAboutDialog")));
    cx.run_until_parked();
    let (_, detail) = cx.pending_prompt().expect("the About dialog");
    for part in [
        "Third-party notices",
        "Codicons",
        "Microsoft Corporation",
        "CC-BY-4.0",
        "modified",
        "https://github.com/microsoft/vscode-codicons",
        "https://creativecommons.org/licenses/by/4.0/",
        "without warranties",
    ] {
        assert!(detail.contains(part), "About lacks {part:?}: {detail}");
    }
    // Copy copies the dialog's whole text, as VS Code's copies its detail.
    cx.simulate_prompt_answer("Copy");
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied, Some(detail));
}

/// MIT asks for the notice in every copy: the themes, keybindings, color registry, language
/// table and Seti icon theme copied from VS Code are credited where users see it.
#[gpui::test]
fn about_credits_the_assets_copied_from_vs_code(cx: &mut TestAppContext) {
    let _h = setup(cx);
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.showAboutDialog")));
    cx.run_until_parked();
    let (_, detail) = cx.pending_prompt().expect("the About dialog");
    for part in [
        "Visual Studio Code",
        "https://github.com/microsoft/vscode",
        "Copyright (c) 2015 - present Microsoft Corporation",
        "color themes",
        "keybindings",
        "color registry",
        "language",
        "Seti icon theme",
        "MIT License",
    ] {
        assert!(detail.contains(part), "About lacks {part:?}: {detail}");
    }
    let vscode = &detail[detail.find("Visual Studio Code").unwrap()..];
    assert!(vscode.contains("Permission is hereby granted, free of charge"));
    assert!(vscode.contains("WITHOUT WARRANTY OF ANY KIND"));
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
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
    let active = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.active_group().active_index())
            .unwrap()
    };
    assert_eq!(active(cx), Some(2));
    cx.simulate_keystrokes(h.any, "cmd-}");
    assert_eq!(active(cx), Some(0), "shift+cmd+] wraps to the first tab");
    cx.simulate_keystrokes(h.any, "alt-cmd-left");
    assert_eq!(active(cx), Some(2), "alt+cmd+left wraps back");
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.previousEditor")));
    cx.run_until_parked();
    assert_eq!(active(cx), Some(1));
    assert_eq!(h.title(cx), "b.txt");
}

/// MIT asks for the copyright and permission notice in every copy: the bundled Seti font and
/// icon theme are credited where users see it, next to Codicons.
#[gpui::test]
fn about_credits_the_seti_icons(cx: &mut TestAppContext) {
    let _h = setup(cx);
    cx.update(|cx| cx.dispatch_action(&RunCommand("workbench.action.showAboutDialog")));
    cx.run_until_parked();
    let (_, detail) = cx.pending_prompt().expect("the About dialog");
    for part in [
        "Codicons",
        "Seti UI",
        "Copyright (c) 2014 Jesse Weed",
        "Microsoft Corporation",
        "MIT License",
        "Permission is hereby granted, free of charge",
        "WITHOUT WARRANTY OF ANY KIND",
        "an empty \"m\" glyph is added",
    ] {
        assert!(detail.contains(part), "About lacks {part:?}: {detail}");
    }
    cx.simulate_prompt_answer("OK");
    cx.run_until_parked();
}

/// Quit from the menu with no window left still writes what storage has pending.
#[gpui::test]
fn quit_with_no_window_writes_storage(cx: &mut TestAppContext) {
    let h = setup(cx);
    let storage = h.dir.join("state").join("storage.json");
    let p = storage.clone();
    cx.update(|cx| nv_shell::load_storage(cx, p));
    // The last window closed: none is active, so the menu action reaches the app.
    gpui::VisualTestContext::from_window(h.window.into(), cx).deactivate_window();
    h.window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    let file = h.dir.join("a.md");
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| s.add_recent_file(file.clone()));
        cx.dispatch_action(&RunCommand("workbench.action.quit"));
    });
    // No background write has run yet: only the flush on quit can have written it.
    assert_eq!(
        nv_workspace::Storage::load(&storage).recent_files,
        vec![file]
    );
}

/// Edit > Cut, Copy, Paste, Undo, Redo and Select All (and Selection > Select All) act on
/// the text input that has the focus, not on the editor behind it.
#[gpui::test]
fn the_edit_menu_acts_on_the_focused_text_input(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "editor text");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "needle");
    let menu = |cx: &mut TestAppContext, id: &'static str| {
        cx.update(|cx| cx.dispatch_action(&RunCommand(id)));
        cx.run_until_parked();
    };
    let query = |h: &support::Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.search
                    .as_ref()
                    .unwrap()
                    .query
                    .read(cx)
                    .text()
                    .to_string()
            })
            .unwrap()
    };
    menu(cx, "editor.action.selectAll");
    menu(cx, "editor.action.clipboardCutAction");
    assert_eq!(query(&h, cx), "");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("needle")
    );
    menu(cx, "editor.action.clipboardPasteAction");
    assert_eq!(query(&h, cx), "needle");
    menu(cx, "undo");
    assert_eq!(query(&h, cx), "");
    menu(cx, "redo");
    assert_eq!(query(&h, cx), "needle");
    assert_eq!(h.text(cx), "editor text", "the editor was not touched");
}
