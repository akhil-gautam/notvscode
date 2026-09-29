use crate::{
    editor_commands::is_editor_command,
    globals::{ContextKeysGlobal, KeymapGlobal, dispatch_command},
    workbench::{ActiveWorkbench, Workbench},
};
use gpui::{App, BorrowAppContext, Keystroke, KeystrokeEvent, Window};
use nv_keymap::{KeyChord, Resolution};
use std::time::{Duration, Instant};

/// VS Code (`AbstractKeybindingService`) leaves chord mode after 5 s without a second key.
pub const CHORD_TIMEOUT: Duration = Duration::from_millis(5000);

/// VS Code's macOS label for one chord: modifiers as ⌃ ⇧ ⌥ ⌘ (in that order), then the key.
pub fn chord_label(chord: &KeyChord) -> String {
    let mut out = String::new();
    for (on, glyph) in [
        (chord.ctrl, '⌃'),
        (chord.shift, '⇧'),
        (chord.alt, '⌥'),
        (chord.cmd, '⌘'),
    ] {
        if on {
            out.push(glyph);
        }
    }
    let key = chord.key.as_str();
    match key {
        "left" => out.push('←'),
        "right" => out.push('→'),
        "up" => out.push('↑'),
        "down" => out.push('↓'),
        "pageup" => out.push_str("PageUp"),
        "pagedown" => out.push_str("PageDown"),
        _ => {
            let mut chars = key.chars();
            if let Some(first) = chars.next() {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    out
}

/// Status-bar text while a chord is pending, in VS Code's wording; `None` when none is.
pub fn pending_chord_status(pending: &[KeyChord]) -> Option<String> {
    if pending.is_empty() {
        return None;
    }
    let keys = pending
        .iter()
        .map(chord_label)
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!(
        "({keys}) was pressed. Waiting for second key of chord..."
    ))
}

/// Leaves chord mode. Returns whether a chord was pending (the caller should refresh).
pub fn clear_pending_chord(cx: &mut App) -> bool {
    let km = cx.global_mut::<KeymapGlobal>();
    let had = !km.pending.is_empty();
    km.pending.clear();
    km.pending_since = None;
    had
}

/// After `CHORD_TIMEOUT`, clears the chord that started at `since` if it is still the pending
/// one, so the status bar stops waiting for a second key nobody will press.
fn schedule_chord_expiry(since: Instant, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(CHORD_TIMEOUT).await;
        cx.update(|cx| {
            let expired = cx
                .try_global::<KeymapGlobal>()
                .is_some_and(|km| km.pending_since == Some(since) && !km.pending.is_empty());
            if expired && clear_pending_chord(cx) {
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// US-layout shifted character → the key it is typed with.
fn unshift_us(key: &str) -> Option<&'static str> {
    Some(match key {
        "~" => "`",
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        "_" => "-",
        "+" => "=",
        "{" => "[",
        "}" => "]",
        "|" => "\\",
        ":" => ";",
        "\"" => "'",
        "<" => ",",
        ">" => ".",
        "?" => "/",
        _ => return None,
    })
}

/// gpui keystroke → VS Code chord. Pure-modifier keystrokes ("shift", "platform"…) → None.
///
/// gpui_macos reports shift+`[` as key `"{"` with `shift == false`; VS Code bindings name the
/// base key (`shift+cmd+[`). So a US-layout shifted character, or an uppercase ASCII letter,
/// becomes its base key with `shift` set.
pub fn to_chord(ks: &Keystroke) -> Option<KeyChord> {
    if matches!(
        ks.key.as_str(),
        "shift" | "control" | "alt" | "platform" | "function" | ""
    ) {
        return None;
    }
    let mut shift = ks.modifiers.shift;
    let key = if let Some(base) = unshift_us(&ks.key) {
        shift = true;
        base.to_string()
    } else if ks.key.len() == 1 && ks.key.as_bytes()[0].is_ascii_uppercase() {
        shift = true;
        ks.key.to_ascii_lowercase()
    } else {
        ks.key.to_ascii_lowercase()
    };
    Some(KeyChord {
        ctrl: ks.modifiers.control,
        alt: ks.modifiers.alt,
        shift,
        cmd: ks.modifiers.platform,
        key,
    })
}

/// Installed via `cx.intercept_keystrokes`. Runs before gpui's own binding/action dispatch
/// (and, on macOS, before the input handler receives a printable key unless IME composition
/// is active — the platform layer sends composing keys to the IME first).
pub fn handle_keystroke(ev: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let Some(chord) = to_chord(&ev.keystroke) else {
        return;
    };
    // Follow the user's focus: commands act on the workbench of the window that got the key,
    // and `when` clauses see that window's context keys.
    let ctx = match window.root::<Workbench>() {
        Some(Some(root)) => {
            cx.set_global(ActiveWorkbench {
                window: window.window_handle(),
                workbench: root.downgrade(),
            });
            root.read(cx).context(cx)
        }
        _ => cx.global::<ContextKeysGlobal>().0.clone(),
    };

    let (resolution, had_pending, since) = cx.update_global::<KeymapGlobal, _>(|km, _| {
        if km
            .pending_since
            .is_some_and(|t| t.elapsed() > CHORD_TIMEOUT)
        {
            km.pending.clear();
            km.pending_since = None;
        }
        let had_pending = !km.pending.is_empty();
        let r = km.keymap.resolve(&km.pending, &chord, &ctx);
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
        (r, had_pending, km.pending_since)
    });

    // Editor commands only claim their keys while an editor has text focus; otherwise the
    // key goes on to the focused widget (the palette's text field handles cmd+a/c/v/x).
    let resolution = match resolution {
        Resolution::Match { command, .. }
            if is_editor_command(&command) && !ctx.is_true("editorTextFocus") =>
        {
            Resolution::NoMatch
        }
        r => r,
    };

    match resolution {
        Resolution::Match { command, args } => {
            cx.stop_propagation();
            dispatch_command(&command, &args, window, cx);
        }
        Resolution::Pending => {
            cx.stop_propagation();
            if let Some(since) = since {
                schedule_chord_expiry(since, cx);
            }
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
