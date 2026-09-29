//! App shell: globals, keystroke interception, command dispatch, Workbench layout.
pub mod commands;
pub mod documents;
pub mod editor_commands;
pub mod globals;
pub mod keyboard;
pub mod keys;
pub mod theme_ext;
pub mod user;
pub mod workbench;

pub use globals::{
    AppHandler, Commands, ContextKeysGlobal, KeymapGlobal, ThemeExt, ThemeGlobal, dispatch_command,
    set_context_key,
};
pub use user::{load_user_keybindings, user_keybindings_path};
pub use workbench::Workbench;

use gpui::{App, Menu, MenuItem, actions};
use nv_command::Registry;
use nv_keymap::{ContextKeys, Keymap};
use nv_theme::Theme;
use std::sync::Arc;

actions!(notvscode, [Quit]);

pub fn init(cx: &mut App) {
    cx.set_global(ThemeGlobal(Arc::new(Theme::dark_2026())));

    let mut ctx = ContextKeys::new();
    ctx.set_bool("isMac", true);
    // Native macOS build with folder support: cmd+o resolves to `openFileFolder`.
    ctx.set_bool("isMacNative", true);
    ctx.set_bool("openFolderWorkspaceSupport", true);
    cx.set_global(ContextKeysGlobal(ctx));

    let mut reg: Registry<AppHandler> = Registry::new();
    commands::register_workbench_commands(&mut reg);
    editor_commands::register_editor_commands(&mut reg);
    let mut keymap = Keymap::new();
    let report = keymap.load_layer(Keymap::default_macos_json(), &|id| reg.contains(id));
    tracing::info!(?report, registered = reg.len(), "default keymap loaded");
    cx.set_global(Commands(reg));
    cx.set_global(KeymapGlobal {
        keymap,
        pending: Vec::new(),
        pending_since: None,
    });

    cx.set_global(keyboard::KeyboardLayoutGlobal(
        nv_keymap::KeyboardLayout::us(),
    ));
    cx.intercept_keystrokes(keys::handle_keystroke).detach();

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus([Menu::new("notvscode").items([MenuItem::action("Quit notvscode", Quit)])]);
}
