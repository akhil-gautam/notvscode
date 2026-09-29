//! The keyboard layout keystrokes are mapped through (see `nv_keymap::KeyboardLayout`).
//! `init` installs US so tests are layout-independent; the app calls
//! [`use_system_layout`] to follow the macOS input source, including live switches.
use gpui::{App, Global};
use nv_keymap::KeyboardLayout;

pub struct KeyboardLayoutGlobal(pub KeyboardLayout);
impl Global for KeyboardLayoutGlobal {}

/// Reads the current macOS keyboard layout now and again whenever the user switches input
/// source. Falls back to US where the layout cannot be read (non-macOS, or an input source
/// without key layout data).
pub fn use_system_layout(cx: &mut App) {
    cx.set_global(KeyboardLayoutGlobal(system_layout()));
    cx.on_keyboard_layout_change(|cx| {
        cx.set_global(KeyboardLayoutGlobal(system_layout()));
    })
    .detach();
}

pub fn system_layout() -> KeyboardLayout {
    #[cfg(target_os = "macos")]
    if let Some(layout) = mac::current_layout() {
        return layout;
    }
    KeyboardLayout::us()
}

#[cfg(target_os = "macos")]
mod mac {
    //! `UCKeyTranslate` over the current input source's `uchr` data, as gpui_macos does in
    //! `events.rs` (`chars_for_modified_key`).
    use nv_keymap::{KeyboardLayout, MAC_KEY_CODES, PhysicalKey};
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn TISCopyCurrentKeyboardLayoutInputSource() -> CFTypeRef;
        fn TISGetInputSourceProperty(source: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        #[allow(clippy::too_many_arguments)]
        fn UCKeyTranslate(
            layout: *const c_void,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            options: u32,
            dead_key_state: *mut u32,
            max_len: usize,
            actual_len: *mut usize,
            out: *mut u16,
        ) -> i32;
        fn LMGetKbdType() -> u8;
        static kTISPropertyUnicodeKeyLayoutData: CFTypeRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
        fn CFRelease(cf: CFTypeRef);
    }

    // `EventModifiers >> 8`, as UCKeyTranslate wants them.
    const NO_MOD: u32 = 0;
    const CMD: u32 = 1;
    const SHIFT: u32 = 2;
    const K_UC_KEY_ACTION_DOWN: u16 = 0;
    // No `kUCKeyTranslateNoDeadKeysBit`: a dead key yields its spacing form below.
    const OPTIONS: u32 = 0;
    const SPACE: u16 = 49;

    pub fn current_layout() -> Option<KeyboardLayout> {
        // SAFETY: the input source is a +1 CF object released below; the layout data it
        // owns stays valid until then, and UCKeyTranslate writes at most `buf.len()` units.
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            if data.is_null() {
                CFRelease(source);
                return None;
            }
            let layout = CFDataGetBytePtr(data) as *const c_void;
            let kbd = LMGetKbdType() as u32;
            let chars = |code: u16, mods: u32| -> String {
                let mut dead = 0u32;
                let mut buf = [0u16; 4];
                let mut len = 0usize;
                UCKeyTranslate(
                    layout,
                    code,
                    K_UC_KEY_ACTION_DOWN,
                    mods,
                    kbd,
                    OPTIONS,
                    &mut dead,
                    buf.len(),
                    &mut len,
                    buf.as_mut_ptr(),
                );
                if dead != 0 {
                    // A dead key (e.g. ^ on French): follow with space to get its character.
                    UCKeyTranslate(
                        layout,
                        SPACE,
                        K_UC_KEY_ACTION_DOWN,
                        mods,
                        kbd,
                        OPTIONS,
                        &mut dead,
                        buf.len(),
                        &mut len,
                        buf.as_mut_ptr(),
                    );
                }
                String::from_utf16_lossy(&buf[..len.min(buf.len())])
            };
            let table = |base: u32| -> Vec<PhysicalKey> {
                MAC_KEY_CODES
                    .iter()
                    .map(|(code, name)| PhysicalKey {
                        code: name,
                        value: chars(*code, base),
                        with_shift: chars(*code, base | SHIFT),
                    })
                    .collect()
            };
            let plain = table(NO_MOD);
            let with_cmd = table(CMD);
            CFRelease(source);
            let cmd = (with_cmd != plain).then_some(with_cmd);
            Some(KeyboardLayout::new(plain, cmd))
        }
    }
}
