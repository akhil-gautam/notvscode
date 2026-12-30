//! The native macOS menu bar. Every item runs a registered command by its VS Code id through
//! [`RunCommand`], so the menus and the keymap share one dispatch path (Quit runs
//! `workbench.action.quit`). The menus are the table of [`crate::menu_table`], VS Code's
//! macOS menu bar; an item whose command is not registered is disabled, never hidden, and
//! items with a state (Back, Reopen Closed Editor, Zen Mode, ...) follow the active
//! workbench's context keys ([`refresh_dynamic`]).
//!
//! Items show the command's keybinding from our keymap, as VS Code's do. gpui takes a menu
//! item's shortcut from its own keymap, so each shown binding is also a gpui binding in a
//! context that never matches: it labels the item but gpui never dispatches it. The key
//! still reaches our `when`-aware interceptor first; only a key the interceptor declined
//! can come back as the item's key equivalent, and [`run`] drops that (VS Code's menu
//! accelerators are labels too; the keybinding service owns the keys).
use crate::{
    globals::{Commands, KeymapGlobal, dispatch_command},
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

pub use crate::menu_table::{Item, MENUS, WindowItem, all_command_ids};
use nv_keymap::ContextKeys;

/// What decides a menu item's enabled and checked state: the commands that are registered
/// and the active workbench's context keys.
struct MenuState {
    registered: std::collections::HashSet<&'static str>,
    ctx: ContextKeys,
}

impl MenuState {
    fn read(cx: &App) -> Self {
        let registry = &cx.global::<Commands>().0;
        let registered = all_command_ids()
            .into_iter()
            .filter(|id| registry.contains(id))
            .collect();
        let ctx = cx
            .try_global::<ActiveWorkbench>()
            .and_then(|a| a.workbench.upgrade())
            .map(|wb| wb.read(cx).menu_context(cx))
            .unwrap_or_default();
        MenuState { registered, ctx }
    }

    fn holds(&self, expr: &str) -> bool {
        nv_keymap::WhenExpr::parse(expr).is_ok_and(|e| e.eval(&self.ctx))
    }
}

/// A group whose items are all hidden leaves no separator behind: the separators that would
/// lead, trail or sit side by side are dropped (VS Code draws a separator between groups
/// that have items).
fn collapse_separators(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
    for item in items {
        let separator = matches!(item, MenuItem::Separator);
        if separator
            && out
                .last()
                .is_none_or(|last| matches!(last, MenuItem::Separator))
        {
            continue;
        }
        out.push(item);
    }
    while matches!(out.last(), Some(MenuItem::Separator)) {
        out.pop();
    }
    out
}

fn items(entries: &'static [Item], state: &MenuState) -> Vec<MenuItem> {
    let built = entries
        .iter()
        .filter(|e| match e {
            Item::Command {
                shown_when: Some(w),
                ..
            }
            | Item::Submenu {
                shown_when: Some(w),
                ..
            } => state.holds(w),
            _ => true,
        })
        .filter_map(|e| {
            Some(match e {
                Item::Command {
                    title,
                    id,
                    toggled,
                    enabled_when,
                    ..
                } => MenuItem::action(*title, RunCommand(id))
                    .disabled(
                        !state.registered.contains(id)
                            || enabled_when.is_some_and(|w| !state.holds(w)),
                    )
                    .checked(toggled.is_some_and(|w| state.holds(w))),
                Item::App { title, action, .. } => MenuItem::action(*title, *action),
                Item::Window(item) => MenuItem::action(item.title(), *item),
                Item::Services => MenuItem::os_submenu("Services", SystemMenuType::Services),
                Item::Separator => MenuItem::separator(),
                Item::Submenu {
                    title, items: sub, ..
                } => {
                    let inner = items(sub, state);
                    // The bundle drops a submenu whose items are all hidden.
                    if inner.is_empty() {
                        return None;
                    }
                    MenuItem::submenu(Menu::new(*title).items(inner))
                }
            })
        })
        .collect();
    collapse_separators(built)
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

/// Installs the menu bar and its handlers; call again after the keymap changes so the
/// shortcuts follow it.
pub fn install(cx: &mut App) {
    cx.on_action(|action: &RunCommand, cx| run(action.0, cx));
    cx.on_action(|action: &AppMenuAction, cx| match action {
        AppMenuAction::Hide => cx.hide(),
        AppMenuAction::HideOthers => cx.hide_other_apps(),
        AppMenuAction::ShowAll => cx.unhide_other_apps(),
    });
    cx.on_action(|item: &WindowItem, cx| run_window_item(*item, cx));
    refresh(cx);
}

/// Re-reads every menu item's shortcut from the keymap and sets the menu bar.
pub fn refresh(cx: &mut App) {
    let ids = all_command_ids();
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
    fn app_items(
        entries: &'static [Item],
        bind: &mut impl FnMut(&str, Box<dyn gpui::Action>, bool),
    ) {
        for e in entries {
            match e {
                Item::App {
                    action,
                    keys: Some(keys),
                    ..
                } => bind(keys, Box::new(*action), false),
                Item::Window(item) => {
                    if let Some(keys) = item.keys() {
                        bind(keys, Box::new(*item), false)
                    }
                }
                Item::Submenu { items, .. } => app_items(items, bind),
                _ => {}
            }
        }
    }
    for (_, entries) in MENUS {
        app_items(entries, &mut bind);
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
    refresh_dynamic(cx);
}

/// Recomputes which items are disabled or checked from the commands that are registered and
/// the active workbench's context keys, and sets the menu bar. Call it outside an update of
/// that workbench; [`Workbench::sync_menu_state`](crate::Workbench) does, deferred.
pub fn refresh_dynamic(cx: &mut App) {
    let state = MenuState::read(cx);
    cx.set_menus(
        MENUS
            .iter()
            .map(|(name, entries)| Menu::new(*name).items(items(entries, &state))),
    );
}

/// Runs a Window-menu item against the window.
pub type WindowOpFn = std::rc::Rc<dyn Fn(WindowItem, &mut gpui::Window, &mut App)>;

/// How the Window menu's items act on the window. A test replaces it to record them: the
/// test platform window does not implement minimize or zoom.
#[doc(hidden)]
pub struct WindowOps(pub WindowOpFn);
impl gpui::Global for WindowOps {}

fn run_window_item(item: WindowItem, cx: &mut App) {
    // Deferred like `run`: the active window is being updated while gpui delivers the action.
    cx.defer(move |cx| {
        if item == WindowItem::BringAllToFront {
            cx.activate(true);
            return;
        }
        let ops = cx.try_global::<WindowOps>().map(|o| o.0.clone());
        let window = cx.try_global::<ActiveWorkbench>().map(|a| a.window);
        if let Some(window) = window {
            window
                .update(cx, |_, window, cx| match &ops {
                    Some(ops) => ops(item, window, cx),
                    None => match item {
                        WindowItem::Minimize => window.minimize_window(),
                        WindowItem::Zoom => window.zoom_window(),
                        WindowItem::BringAllToFront => {}
                    },
                })
                .ok();
        }
    });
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
    !wb.focused_view(window, cx).is_some_and(|view| {
        gpui::Focusable::focus_handle(view.read(cx), cx).contains_focused(window, cx)
    })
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

/// A setting's value when no layer sets it.
pub(crate) enum SettingDefault {
    Bool(bool),
    Str(&'static str),
}

/// The settings the menu table's expressions read, as `config.<key>`, with VS Code's
/// defaults.
pub(crate) const MENU_SETTINGS: &[(&str, SettingDefault)] = &[
    ("files.autoSave", SettingDefault::Str("off")),
    ("editor.wordWrap", SettingDefault::Str("off")),
    ("editor.stickyScroll.enabled", SettingDefault::Bool(true)),
    ("editor.minimap.enabled", SettingDefault::Bool(true)),
    ("editor.renderControlCharacters", SettingDefault::Bool(true)),
    ("editor.renderWhitespace", SettingDefault::Str("selection")),
    ("breadcrumbs.enabled", SettingDefault::Bool(true)),
    ("workbench.sideBar.location", SettingDefault::Str("left")),
    ("workbench.editor.showTabs", SettingDefault::Str("multiple")),
    ("zenMode.showTabs", SettingDefault::Str("multiple")),
    // Read by the palette's `when` clauses.
    (
        "security.workspace.trust.enabled",
        SettingDefault::Bool(true),
    ),
    ("workbench.editor.enablePreview", SettingDefault::Bool(true)),
    ("workbench.localHistory.enabled", SettingDefault::Bool(true)),
    (
        "workbench.activityBar.location",
        SettingDefault::Str("default"),
    ),
    (
        "workbench.editor.editorActionsLocation",
        SettingDefault::Str("default"),
    ),
];

impl crate::Workbench {
    /// The window's visible parts: `sideBarVisible`, `auxiliaryBarVisible`, `panelVisible`
    /// and `statusBarVisible`.
    pub(crate) fn write_part_context(&self, ctx: &mut ContextKeys) {
        ctx.set_bool("sideBarVisible", self.sidebar_visible);
        ctx.set_bool("auxiliaryBarVisible", self.aux_visible);
        ctx.set_bool("auxiliaryBarMaximized", self.aux_maximized());
        ctx.set_bool("panelVisible", self.panel_visible);
        ctx.set_bool("statusBarVisible", self.status_bar_shown());
        ctx.set("panelPosition", self.panel_position.as_str());
        ctx.set("panelAlignment", "center");
    }

    /// The context the menu items' `toggled`, `enabled_when` and `shown_when` expressions
    /// see: the window's context keys and the settings they name as `config.<key>`
    /// ([`MENU_SETTINGS`], with the value VS Code defaults them to when no layer sets one).
    pub fn menu_context(&self, cx: &App) -> ContextKeys {
        let mut ctx = self.context(cx);
        for (key, default) in MENU_SETTINGS {
            let name = format!("config.{key}");
            match self.settings.value(key) {
                Some(serde_json::Value::Bool(b)) => ctx.set_bool(name, b),
                Some(serde_json::Value::String(s)) => ctx.set(name, s),
                _ => match default {
                    SettingDefault::Bool(b) => ctx.set_bool(name, *b),
                    SettingDefault::Str(s) => ctx.set(name, *s),
                },
            }
        }
        // The window's own side bar side wins over the file's: a command moves the window
        // even when the setting could not be written, and the menu names what the window does.
        ctx.set(
            "config.workbench.sideBar.location",
            self.sidebar_position.as_str(),
        );
        ctx.set(
            "config.workbench.activityBar.location",
            self.activity_bar_location.as_str(),
        );
        ctx
    }

    /// The menu bar's disabled and checked states depend on a few facts; when one of them
    /// changed since the last frame the menus are set again, once, after this update.
    pub(crate) fn sync_menu_state(&mut self, cx: &mut gpui::Context<Self>) {
        let mask = u32::from(self.sidebar_visible)
            | u32::from(self.aux_visible) << 1
            | u32::from(self.panel_visible) << 2
            | u32::from(self.nav.selections.can_go_back()) << 3
            | u32::from(self.nav.selections.can_go_forward()) << 4
            | u32::from(self.recently_closed.can_reopen()) << 5
            | u32::from(self.nav.edits.can_go_last()) << 6
            | u32::from(self.status_bar_shown()) << 7
            | u32::from(self.is_centered()) << 8
            | u32::from(self.fullscreen) << 9
            | u32::from(self.zen_mode_active()) << 10
            | u32::from(self.panel_position.index()) << 11
            | u32::from(self.sidebar_position == crate::layout::SideBarPosition::Right) << 13
            | u32::from(self.activity_bar_shown()) << 14
            | u32::from(self.activity_bar_location as u8) << 15;
        // Every value `menu_context` reads that is not a window fact is a setting: the
        // settings revision covers all of them without reading any.
        let fingerprint = (mask, self.settings.revision());
        if fingerprint != self.menu_mask {
            self.menu_mask = fingerprint;
            cx.defer(refresh_dynamic);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDDEN: &[Item] = &[
        Item::Command {
            title: "A",
            id: "a",
            toggled: None,
            enabled_when: None,
            shown_when: Some("never"),
        },
        Item::Command {
            title: "B",
            id: "b",
            toggled: None,
            enabled_when: None,
            shown_when: Some("never"),
        },
    ];
    const SHOWN: &[Item] = &[Item::Command {
        title: "C",
        id: "c",
        toggled: None,
        enabled_when: None,
        shown_when: None,
    }];
    const TABLE: &[Item] = &[
        Item::Submenu {
            title: "Empty",
            items: HIDDEN,
            shown_when: None,
        },
        Item::Separator,
        Item::Submenu {
            title: "Off",
            items: SHOWN,
            shown_when: Some("never"),
        },
        Item::Submenu {
            title: "On",
            items: SHOWN,
            shown_when: Some("always"),
        },
    ];

    /// The bundle drops a submenu whose items are all hidden, and the separator it leaves
    /// behind; `when` on the submenu hides it as well.
    #[test]
    fn a_submenu_is_dropped_when_it_or_all_its_items_are_hidden() {
        let mut ctx = ContextKeys::new();
        ctx.set_bool("always", true);
        let state = MenuState {
            registered: Default::default(),
            ctx,
        };
        let names: Vec<String> = items(TABLE, &state)
            .iter()
            .map(|i| match i {
                MenuItem::Submenu(menu) => menu.name.to_string(),
                _ => "-".into(),
            })
            .collect();
        assert_eq!(names, ["On"]);
    }
}
