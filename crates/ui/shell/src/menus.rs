//! The native macOS menu bar. Every item runs a registered command by its VS Code id through
//! [`RunCommand`], so the menus and the keymap share one dispatch path (Quit runs
//! `workbench.action.quit`). Items follow VS Code's macOS menus, limited to implemented
//! commands, plus the standard application menu (About, Services, Hide, Hide Others, Show
//! All, Quit).
//!
//! Items show the command's keybinding from our keymap, as VS Code's do. gpui takes a menu
//! item's shortcut from its own keymap, so each shown binding is also a gpui binding in a
//! context that never matches: it labels the item but gpui never dispatches it. The key
//! still reaches our `when`-aware interceptor first; only a key the interceptor declined
//! can come back as the item's key equivalent, and [`run`] drops that (VS Code's menu
//! accelerators are labels too; the keybinding service owns the keys).
use crate::{
    globals::{KeymapGlobal, dispatch_command},
    keys::DeclinedKeystroke,
    workbench::ActiveWorkbench,
};
use gpui::{App, KeyBinding, Menu, MenuItem, SystemMenuType};
use nv_command::Args;
use nv_keymap::parse_key_sequence;
use std::time::{Duration, Instant};

/// Run the command with this VS Code id against the active workbench window.
#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = notvscode, no_json)]
pub struct RunCommand(pub &'static str);

/// The application menu's standard macOS items (`NSApplication` hide/unhide).
#[derive(Clone, Copy, Debug, PartialEq, gpui::Action)]
#[action(namespace = notvscode, no_json)]
pub enum AppMenuAction {
    Hide,
    HideOthers,
    ShowAll,
}

/// One menu entry: a command, a standard application item, the Services menu, a separator,
/// or a submenu.
pub enum Entry {
    Command(&'static str, &'static str),
    App(&'static str, AppMenuAction, Option<&'static str>),
    Services,
    Separator,
    Submenu(&'static str, &'static [Entry]),
}

use Entry::{App as A, Command as C, Separator as Sep, Services, Submenu as Sub};

/// Top-level menus in menu-bar order. The first is the application menu (macOS titles it
/// with the app name), laid out like VS Code's (`About {0}`, Services, `Hide {0}`, Hide
/// Others, Show All, `Quit {0}`), without the items we have no command for.
pub const MENUS: &[(&str, &[Entry])] = &[
    (
        "notvscode",
        &[
            C("About notvscode", "workbench.action.showAboutDialog"),
            Sep,
            Services,
            Sep,
            A("Hide notvscode", AppMenuAction::Hide, Some("cmd-h")),
            A("Hide Others", AppMenuAction::HideOthers, Some("alt-cmd-h")),
            A("Show All", AppMenuAction::ShowAll, None),
            Sep,
            C("Quit notvscode", "workbench.action.quit"),
        ],
    ),
    (
        "File",
        &[
            C("New Text File", "workbench.action.files.newUntitledFile"),
            Sep,
            C("Open...", "workbench.action.files.openFileFolder"),
            Sep,
            C("Save", "workbench.action.files.save"),
            C("Save As...", "workbench.action.files.saveAs"),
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
            Entry::App(label, action, _) => MenuItem::action(*label, *action),
            Entry::Services => MenuItem::os_submenu("Services", SystemMenuType::Services),
            Entry::Separator => MenuItem::separator(),
            Entry::Submenu(name, sub) => MenuItem::submenu(Menu::new(*name).items(items(sub))),
        })
        .collect()
}

/// A gpui key context no element sets: bindings in it label menu items without ever being
/// dispatched by gpui.
pub const MENU_LABEL_CONTEXT: &str = "notvscode_menu_label";

/// The shortcut a command's menu item shows: its highest-precedence binding, as gpui
/// keystroke text (`shift+cmd+[` → `shift-cmd-[`). Chord sequences have no macOS key
/// equivalent, so they are not shown (VS Code shows none for them either).
pub fn menu_shortcut(binding: &str) -> Option<String> {
    let chords = parse_key_sequence(binding).ok()?;
    let [chord] = chords.as_slice() else {
        return None;
    };
    let mut s = String::new();
    for (on, m) in [
        (chord.ctrl, "ctrl-"),
        (chord.alt, "alt-"),
        (chord.shift, "shift-"),
        (chord.cmd, "cmd-"),
    ] {
        if on {
            s.push_str(m);
        }
    }
    s.push_str(&chord.key);
    Some(s)
}

fn command_ids(entries: &'static [Entry], out: &mut Vec<&'static str>) {
    for e in entries {
        match e {
            Entry::Command(_, id) => out.push(id),
            Entry::Submenu(_, sub) => command_ids(sub, out),
            _ => {}
        }
    }
}

/// Installs the menu bar and its handlers; call again after the keymap changes so the
/// shortcuts follow it.
pub fn install(cx: &mut App) {
    cx.on_action(|action: &RunCommand, cx| run(action.0, cx));
    cx.on_action(|action: &AppMenuAction, cx| match action {
        AppMenuAction::Hide => cx.hide(),
        AppMenuAction::HideOthers => cx.hide_other_apps(),
        AppMenuAction::ShowAll => cx.unhide_other_apps(),
    });
    refresh(cx);
}

/// Re-reads every menu item's shortcut from the keymap and sets the menu bar.
pub fn refresh(cx: &mut App) {
    let mut ids = Vec::new();
    let mut bindings = Vec::new();
    let mut bind = |keys: &str, action: Box<dyn gpui::Action>, label_only: bool| {
        let context = label_only
            .then(|| gpui::KeyBindingContextPredicate::parse(MENU_LABEL_CONTEXT).ok())
            .flatten()
            .map(std::rc::Rc::new);
        match KeyBinding::load(
            keys,
            action,
            context,
            false,
            None,
            &gpui::DummyKeyboardMapper,
        ) {
            Ok(b) => bindings.push(b),
            Err(err) => tracing::warn!(keys, %err, "menu shortcut not shown"),
        }
    };
    for (_, entries) in MENUS {
        command_ids(entries, &mut ids);
        for e in entries.iter() {
            if let Entry::App(_, action, Some(keys)) = e {
                bind(keys, Box::new(*action), false);
            }
        }
    }
    let keymap = &cx.global::<KeymapGlobal>().keymap;
    for id in ids {
        if let Some(keys) = keymap
            .bindings_for(id)
            .first()
            .and_then(|b| menu_shortcut(b))
        {
            bind(&keys, Box::new(RunCommand(id)), true);
        }
    }
    // The shell owns gpui's keymap; nothing else binds gpui keys.
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    cx.set_menus(
        MENUS
            .iter()
            .map(|(name, entries)| Menu::new(*name).items(items(entries))),
    );
}

/// How long after the interceptor declines a key its menu key equivalent may arrive.
const KEY_EQUIVALENT_WINDOW: Duration = Duration::from_millis(250);

/// Whether a menu action for `command` is the key equivalent of a key the interceptor just
/// declined (its `when` was false), which must not run the command.
pub fn is_declined_key_equivalent(
    declined: &DeclinedKeystroke,
    command_binding: Option<&str>,
    now: Instant,
) -> bool {
    let Some(binding) = command_binding else {
        return false;
    };
    now.saturating_duration_since(declined.at) <= KEY_EQUIVALENT_WINDOW
        && declined.chords.iter().any(|c| c.to_string() == binding)
}

/// Whether `id` is one of the Edit menu's clipboard and history items (and Select All).
fn is_edit_item(id: &str) -> bool {
    matches!(
        id,
        "undo"
            | "redo"
            | "editor.action.clipboardCutAction"
            | "editor.action.clipboardCopyAction"
            | "editor.action.clipboardPasteAction"
            | "editor.action.selectAll"
    )
}

/// The Edit menu's items act on what has the focus, as their keys do (VS Code's
/// `MultiCommand`s run the implementation of the focused thing, and fall back to the DOM
/// focus, xterm's textarea included): a text field (the Search view's inputs, the find
/// widget, the palette), the chat input, the focused terminal, else the editor, and only
/// when it has the focus. With the focus elsewhere (the Explorer, the Problems list, the
/// chat transcript) they do nothing. Whether the item was handled here; `false` means
/// the editor's command runs.
fn act_on_focus(id: &str, window: &mut gpui::Window, cx: &mut App) -> bool {
    if !is_edit_item(id) {
        return false;
    }
    if let Some(input) = nv_widgets::TextInput::focused(window, cx) {
        input.update(cx, |i, cx| match id {
            "undo" => i.undo(cx),
            "redo" => i.redo(cx),
            "editor.action.clipboardCutAction" => i.cut(cx),
            "editor.action.clipboardCopyAction" => i.copy(cx),
            "editor.action.clipboardPasteAction" => i.paste(cx),
            _ => i.select_all(cx),
        });
        return true;
    }
    let Some(Some(root)) = window.root::<crate::Workbench>() else {
        return false;
    };
    let wb = root.read(cx);
    let chat = wb.agent_panel.read(cx).input().clone();
    if gpui::Focusable::focus_handle(&chat, cx).is_focused(window) {
        chat.update(cx, |i, cx| match id {
            "undo" => i.undo(cx),
            "redo" => i.redo(cx),
            "editor.action.clipboardCutAction" => i.cut(cx),
            "editor.action.clipboardCopyAction" => i.copy(cx),
            "editor.action.clipboardPasteAction" => i.paste(cx),
            _ => i.select_all(cx),
        });
        return true;
    }
    let wb = root.read(cx);
    if wb.terminals.focused(cx).is_some() {
        let command = match id {
            "editor.action.clipboardCopyAction" => Some("workbench.action.terminal.copySelection"),
            "editor.action.clipboardPasteAction" => Some("workbench.action.terminal.paste"),
            "editor.action.selectAll" => Some("workbench.action.terminal.selectAll"),
            // A terminal has no undo history and cannot be cut from.
            _ => None,
        };
        if let Some(command) = command {
            dispatch_command(command, &Args::none(), window, cx);
        }
        return true;
    }
    !wb.focused_view(cx)
        .is_some_and(|view| view.read(cx).contains_focus())
}

/// Deferred: gpui delivers menu actions from inside the active window's update
/// (`Window::dispatch_action`, window.rs), where that window cannot be updated again.
fn run(id: &'static str, cx: &mut App) {
    let binding = cx
        .global::<KeymapGlobal>()
        .keymap
        .bindings_for(id)
        .into_iter()
        .next();
    if let Some(declined) = cx.try_global::<DeclinedKeystroke>()
        && is_declined_key_equivalent(declined, binding.as_deref(), Instant::now())
    {
        tracing::debug!(
            command = id,
            "menu key equivalent of a declined key: ignored"
        );
        return;
    }
    cx.defer(move |cx| {
        let window = cx.try_global::<ActiveWorkbench>().map(|a| a.window);
        let ran = window.is_some_and(|w| {
            w.update(cx, |_, window, cx| {
                if !act_on_focus(id, window, cx) {
                    dispatch_command(id, &Args::none(), window, cx);
                }
            })
            .is_ok()
        });
        // With no window left, Quit still quits (writing storage first).
        if !ran && id == "workbench.action.quit" {
            crate::documents::quit(cx);
        }
    });
}
