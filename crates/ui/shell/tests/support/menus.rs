//! Reading the native menu bar the app set (`App::get_menus`).
use gpui::{OwnedMenu, OwnedMenuItem, TestAppContext};
use nv_shell::menus::{AppMenuAction, RunCommand, WindowItem};

/// One action item of the bar.
#[derive(Clone, Debug)]
pub struct Entry {
    /// `File > Open Recent`: the menus above the item.
    pub path: String,
    pub name: String,
    /// The command id of a [`RunCommand`] item.
    pub id: Option<&'static str>,
    pub checked: bool,
    pub disabled: bool,
}

pub fn bar(cx: &mut TestAppContext) -> Vec<OwnedMenu> {
    cx.update(|cx| cx.get_menus()).expect("menus are set")
}

fn walk(menu: &OwnedMenu, path: &str, out: &mut Vec<Entry>) {
    for item in &menu.items {
        match item {
            OwnedMenuItem::Action {
                name,
                action,
                checked,
                disabled,
                ..
            } => {
                let id = action
                    .as_any()
                    .downcast_ref::<RunCommand>()
                    .map(|run| run.0);
                assert!(
                    id.is_some()
                        || action.as_any().downcast_ref::<AppMenuAction>().is_some()
                        || action.as_any().downcast_ref::<WindowItem>().is_some(),
                    "{name}: neither a command, an application item nor a window item"
                );
                out.push(Entry {
                    path: path.to_string(),
                    name: name.clone(),
                    id,
                    checked: *checked,
                    disabled: *disabled,
                });
            }
            OwnedMenuItem::Submenu(sub) => walk(sub, &format!("{path} > {}", sub.name), out),
            _ => {}
        }
    }
}

/// Every action item of the bar, depth first.
pub fn entries(cx: &mut TestAppContext) -> Vec<Entry> {
    let mut out = Vec::new();
    for m in &bar(cx) {
        walk(m, &m.name, &mut out);
    }
    out
}

/// The item `Menu > Sub > Title` (a path as `entries` writes it, then the name).
pub fn find(cx: &mut TestAppContext, path: &str, name: &str) -> Entry {
    entries(cx)
        .into_iter()
        .find(|e| e.path == path && e.name == name)
        .unwrap_or_else(|| panic!("no menu item {path} > {name}"))
}

/// Every entry as text, depth first: `label → id`, `label (app)`, `---`, `[Services]`,
/// `> Submenu`.
pub fn outline(menu: &OwnedMenu, depth: usize, out: &mut Vec<String>) {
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

/// The shortcut gpui shows next to the item for `action`, as gpui writes it.
pub fn shown_shortcut(cx: &mut TestAppContext, action: &dyn gpui::Action) -> Option<String> {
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

pub fn gpui_keys(s: &str) -> String {
    gpui::Keystroke::parse(s).unwrap().unparse()
}
