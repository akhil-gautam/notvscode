//! The native macOS menu bar. Every item runs a registered command by its VS Code id through
//! [`RunCommand`], so the menus and the keymap share one dispatch path (Quit runs
//! `workbench.action.quit`). Items follow VS Code's macOS menus, limited to implemented
//! commands.
//!
//! Items show no shortcuts: gpui derives them from its own keymap, and a macOS key
//! equivalent fires before our `when`-aware interceptor sees the key.
use crate::{globals::dispatch_command, workbench::ActiveWorkbench};
use gpui::{App, Menu, MenuItem};
use nv_command::Args;

/// Run the command with this VS Code id against the active workbench window.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = notvscode, no_json)]
pub struct RunCommand(pub &'static str);

/// One menu entry: a command, a separator, or a submenu.
pub enum Entry {
    Command(&'static str, &'static str),
    Separator,
    Submenu(&'static str, &'static [Entry]),
}

use Entry::{Command as C, Separator as Sep, Submenu as Sub};

/// Top-level menus in menu-bar order. The first is the application menu (macOS titles it
/// with the app name).
pub const MENUS: &[(&str, &[Entry])] = &[
    ("notvscode", &[C("Quit notvscode", "workbench.action.quit")]),
    (
        "File",
        &[
            C("Open...", "workbench.action.files.openFileFolder"),
            Sep,
            C("Save", "workbench.action.files.save"),
            Sep,
            C("Close Editor", "workbench.action.closeActiveEditor"),
        ],
    ),
    (
        "Edit",
        &[
            C("Undo", "undo"),
            C("Redo", "redo"),
            Sep,
            C("Cut", "editor.action.clipboardCutAction"),
            C("Copy", "editor.action.clipboardCopyAction"),
            C("Paste", "editor.action.clipboardPasteAction"),
            Sep,
            C("Toggle Line Comment", "editor.action.commentLine"),
        ],
    ),
    (
        "Selection",
        &[
            C("Select All", "editor.action.selectAll"),
            Sep,
            C("Copy Line Up", "editor.action.copyLinesUpAction"),
            C("Copy Line Down", "editor.action.copyLinesDownAction"),
            C("Move Line Up", "editor.action.moveLinesUpAction"),
            C("Move Line Down", "editor.action.moveLinesDownAction"),
            Sep,
            C("Add Cursor Above", "editor.action.insertCursorAbove"),
            C("Add Cursor Below", "editor.action.insertCursorBelow"),
            C(
                "Add Next Occurrence",
                "editor.action.addSelectionToNextFindMatch",
            ),
        ],
    ),
    (
        "View",
        &[
            C("Command Palette...", "workbench.action.showCommands"),
            Sep,
            Sub(
                "Appearance",
                &[
                    C(
                        "Primary Side Bar",
                        "workbench.action.toggleSidebarVisibility",
                    ),
                    C("Panel", "workbench.action.togglePanel"),
                ],
            ),
        ],
    ),
    (
        "Go",
        &[Sub(
            "Switch Editor",
            &[
                C("Next Editor", "workbench.action.nextEditor"),
                C("Previous Editor", "workbench.action.previousEditor"),
            ],
        )],
    ),
    (
        "Help",
        &[C("Show All Commands", "workbench.action.showCommands")],
    ),
];

fn items(entries: &'static [Entry]) -> Vec<MenuItem> {
    entries
        .iter()
        .map(|e| match e {
            Entry::Command(label, id) => MenuItem::action(*label, RunCommand(id)),
            Entry::Separator => MenuItem::separator(),
            Entry::Submenu(name, sub) => MenuItem::submenu(Menu::new(*name).items(items(sub))),
        })
        .collect()
}

/// Installs the menu bar and the [`RunCommand`] handler.
pub fn install(cx: &mut App) {
    cx.on_action(|action: &RunCommand, cx| run(action.0, cx));
    cx.set_menus(
        MENUS
            .iter()
            .map(|(name, entries)| Menu::new(*name).items(items(entries))),
    );
}

/// Deferred: gpui delivers menu actions from inside the active window's update
/// (`Window::dispatch_action`, window.rs), where that window cannot be updated again.
fn run(id: &'static str, cx: &mut App) {
    cx.defer(move |cx| {
        let window = cx.try_global::<ActiveWorkbench>().map(|a| a.window);
        let ran = window.is_some_and(|w| {
            w.update(cx, |_, window, cx| {
                dispatch_command(id, &Args::none(), window, cx)
            })
            .is_ok()
        });
        // With no window left, Quit still quits.
        if !ran && id == "workbench.action.quit" {
            cx.quit();
        }
    });
}
