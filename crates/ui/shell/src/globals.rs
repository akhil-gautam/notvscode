use gpui::{App, Global, Window};
use nv_command::{Args, Registry};
use nv_keymap::{ContextKeys, KeyChord, Keymap};
use nv_theme::Theme;
use std::{rc::Rc, sync::Arc, time::Instant};

pub type AppHandler = Rc<dyn Fn(&Args, &mut Window, &mut App)>;

pub struct Commands(pub Registry<AppHandler>);
impl Global for Commands {}

pub struct ThemeGlobal(pub Arc<Theme>);
impl Global for ThemeGlobal {}

pub struct ContextKeysGlobal(pub ContextKeys);
impl Global for ContextKeysGlobal {}

pub struct KeymapGlobal {
    pub keymap: Keymap,
    pub pending: Vec<KeyChord>,
    pub pending_since: Option<Instant>,
}
impl Global for KeymapGlobal {}

pub trait ThemeExt {
    fn theme(&self) -> &Theme;
}
impl ThemeExt for App {
    fn theme(&self) -> &Theme {
        &self.global::<ThemeGlobal>().0
    }
}

pub fn set_context_key(cx: &mut App, key: &str, value: bool) {
    cx.global_mut::<ContextKeysGlobal>().0.set_bool(key, value);
}

/// Look up a handler and run it. Returns false when the id is unknown.
pub fn dispatch_command(id: &str, args: &Args, window: &mut Window, cx: &mut App) -> bool {
    let handler = cx.global::<Commands>().0.get(id).map(|e| e.handler.clone());
    match handler {
        Some(h) => {
            tracing::debug!(command = id, "dispatch");
            h(args, window, cx);
            window.refresh();
            true
        }
        None => {
            tracing::debug!(command = id, "no handler registered");
            false
        }
    }
}
