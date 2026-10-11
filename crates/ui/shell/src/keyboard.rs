//! The keyboard layout keystrokes are mapped through (see `nv_keymap::KeyboardLayout`).
//! `init` installs US so tests are layout-independent; the app calls
//! [`use_system_layout`] to follow the macOS input source, including live switches.
use gpui::{App, Global};
use nv_keymap::KeyboardLayout;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct KeyboardLayoutGlobal(pub KeyboardLayout);
impl Global for KeyboardLayoutGlobal {}

/// Reads the current macOS keyboard layout now and again whenever the user switches input
/// source. Falls back to US where the layout cannot be read (non-macOS, or an input source
/// without key layout data).
///
/// Read besides the plain and shift layers: the ISO key (virtual key code 10, VS Code's
/// `IntlBackslash`) and the option layers (VS Code's `withAltGr` and `withShiftAltGr`).
pub fn use_system_layout(cx: &mut App) {
    cx.set_global(KeyboardLayoutGlobal(system_layout()));
    cx.on_keyboard_layout_change(|cx| {
        cx.set_global(KeyboardLayoutGlobal(system_layout()));
    })
    .detach();
}

/// The current input source's layout, or US (logged once) when it cannot be read.
pub fn system_layout() -> KeyboardLayout {
    if let Some(layout) = current_layout() {
        return layout;
    }
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "keyboard layout unavailable (no key layout data, or not the main thread); \
             keys are mapped as US"
        );
    }
    KeyboardLayout::us()
}

/// The current macOS input source's layout read through `UCKeyTranslate`. `None` off
/// macOS, off the main thread (the Text Input Sources API is main-thread only), or for an
/// input source without `uchr` key layout data.
pub fn current_layout() -> Option<KeyboardLayout> {
    #[cfg(target_os = "macos")]
    return mac::current_layout();
    #[cfg(not(target_os = "macos"))]
    None
}

/// The current input source's id (e.g. `com.apple.keylayout.US`), under the same
/// conditions as [`current_layout`].
pub fn current_layout_id() -> Option<String> {
    #[cfg(target_os = "macos")]
    return mac::current_layout_id();
    #[cfg(not(target_os = "macos"))]
    None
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
        static kTISPropertyInputSourceID: CFTypeRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
        fn CFDataGetLength(data: CFTypeRef) -> isize;
        fn CFStringGetCString(s: CFTypeRef, buf: *mut u8, len: isize, encoding: u32) -> u8;
        fn CFRelease(cf: CFTypeRef);
    }

    unsafe extern "C" {
        fn pthread_main_np() -> i32;
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    fn on_main_thread() -> bool {
        // SAFETY: no arguments, no preconditions.
        unsafe { pthread_main_np() != 0 }
    }

    pub fn current_layout_id() -> Option<String> {
        if !on_main_thread() {
            return None;
        }
        // SAFETY: as in `current_layout`; the id is a CFString owned by the source.
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let id = TISGetInputSourceProperty(source, kTISPropertyInputSourceID);
            let mut buf = [0u8; 256];
            let ok = !id.is_null()
                && CFStringGetCString(
                    id,
                    buf.as_mut_ptr(),
                    buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                ) != 0;
            CFRelease(source);
            if !ok {
                return None;
            }
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8(buf[..end].to_vec()).ok()
        }
    }

    // `EventModifiers >> 8`, as UCKeyTranslate wants them.
    const NO_MOD: u32 = 0;
    const CMD: u32 = 1;
    const SHIFT: u32 = 2;
    const OPTION: u32 = 8;
    const K_UC_KEY_ACTION_DOWN: u16 = 0;
    // No `kUCKeyTranslateNoDeadKeysBit`: a dead key yields its spacing form below.
    const OPTIONS: u32 = 0;
    const SPACE: u16 = 49;

    pub fn current_layout() -> Option<KeyboardLayout> {
        if !on_main_thread() {
            return None;
        }
        // SAFETY: the input source is a +1 CF object released below; the layout data it
        // owns stays valid until then, and UCKeyTranslate writes at most `buf.len()` units.
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            // An empty or pointer-less CFData would hand UCKeyTranslate a NULL layout.
            let layout = if data.is_null() || CFDataGetLength(data) <= 0 {
                std::ptr::null()
            } else {
                CFDataGetBytePtr(data) as *const c_void
            };
            if layout.is_null() {
                CFRelease(source);
                return None;
            }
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
            let plain: Vec<PhysicalKey> = MAC_KEY_CODES
                .iter()
                .map(|(code, name)| PhysicalKey {
                    code: name,
                    value: chars(*code, NO_MOD),
                    with_shift: chars(*code, SHIFT),
                    with_alt_gr: chars(*code, OPTION),
                    with_shift_alt_gr: chars(*code, OPTION | SHIFT),
                })
                .collect();
            // What gpui_macos names a key while cmd is down (`events.rs`): the cmd layer,
            // and for shift the cmd+shift layer only where it differs from the cmd layer
            // (US cmd+shift+1 is "1" there, so gpui reports the plain shift layer's "!").
            let with_cmd: Vec<PhysicalKey> = MAC_KEY_CODES
                .iter()
                .zip(&plain)
                .map(|((code, name), p)| {
                    let cmd = chars(*code, CMD);
                    let both = chars(*code, CMD | SHIFT);
                    let with_shift = if both != cmd {
                        both
                    } else if cmd.to_ascii_uppercase() != cmd {
                        cmd.to_ascii_uppercase()
                    } else {
                        p.with_shift.clone()
                    };
                    PhysicalKey {
                        code: name,
                        value: cmd,
                        with_shift,
                        ..Default::default()
                    }
                })
                .collect();
            CFRelease(source);
            let cmd = (with_cmd != plain).then_some(with_cmd);
            Some(KeyboardLayout::new(plain, cmd))
        }
    }
}
