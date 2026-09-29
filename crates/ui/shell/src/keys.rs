use crate::{
    globals::{ContextKeysGlobal, KeymapGlobal, dispatch_command},
    workbench::{ActiveWorkbench, Workbench},
};
use gpui::{App, BorrowAppContext, Keystroke, KeystrokeEvent, Window};
use nv_keymap::{KeyChord, Resolution};
use std::time::{Duration, Instant};

pub const CHORD_TIMEOUT: Duration = Duration::from_millis(500);

/// gpui keystroke → VS Code chord. Pure-modifier keystrokes ("shift", "platform"…) → None.
pub fn to_chord(ks: &Keystroke) -> Option<KeyChord> {
    if matches!(
        ks.key.as_str(),
        "shift" | "control" | "alt" | "platform" | "function" | ""
    ) {
        return None;
    }
    Some(KeyChord {
        ctrl: ks.modifiers.control,
        alt: ks.modifiers.alt,
        shift: ks.modifiers.shift,
        cmd: ks.modifiers.platform,
        key: ks.key.to_ascii_lowercase(),
    })
}

/// Installed via `cx.intercept_keystrokes`. Runs before gpui's own binding/action dispatch
/// (and, on macOS, before the input handler receives a printable key unless IME composition
/// is active — the platform layer sends composing keys to the IME first).
pub fn handle_keystroke(ev: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let Some(chord) = to_chord(&ev.keystroke) else {
        return;
    };
    // Follow the user's focus: commands act on the workbench of the window that got the key.
    if let Some(Some(root)) = window.root::<Workbench>() {
        cx.set_global(ActiveWorkbench {
            window: window.window_handle(),
            workbench: root.downgrade(),
        });
    }

    let (resolution, had_pending) = cx.update_global::<KeymapGlobal, _>(|km, cx| {
        let ctx = &cx.global::<ContextKeysGlobal>().0;
        if km
            .pending_since
            .is_some_and(|t| t.elapsed() > CHORD_TIMEOUT)
        {
            km.pending.clear();
            km.pending_since = None;
        }
        let had_pending = !km.pending.is_empty();
        let r = km.keymap.resolve(&km.pending, &chord, ctx);
        match &r {
            Resolution::Pending => {
                km.pending.push(chord.clone());
                km.pending_since = Some(Instant::now());
            }
            _ => {
                km.pending.clear();
                km.pending_since = None;
            }
        }
        (r, had_pending)
    });

    match resolution {
        Resolution::Match { command, args } => {
            cx.stop_propagation();
            dispatch_command(&command, &args, window, cx);
        }
        Resolution::Pending => {
            cx.stop_propagation();
            window.refresh(); // status bar shows the pending chord
        }
        Resolution::NoMatch => {
            if had_pending {
                // VS Code swallows the second key of an unknown chord.
                cx.stop_propagation();
                window.refresh();
            }
        }
    }
}
