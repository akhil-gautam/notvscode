use crate::keyboard::KeyboardLayoutGlobal;
use crate::{
    editor_commands::{is_editor_command, is_find_command},
    globals::{ContextKeysGlobal, KeymapGlobal, dispatch_command},
    workbench::{ActiveWorkbench, Workbench},
};
use gpui::{
    AnyWindowHandle, App, BorrowAppContext, Focusable, Global, Keystroke, KeystrokeEvent, Window,
};
use nv_keymap::{KeyChord, KeyboardLayout, Resolution};
use nv_terminal::{KeybindingMatch, SkipShell};
use nv_widgets::busy;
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
/// one, so the status bar stops waiting for a second key nobody will press. The update goes
/// through `window` (the one that got the key) so that a busy app delays it instead of
/// panicking; if that window closed first, the next keystroke drops the stale chord.
fn schedule_chord_expiry(since: Instant, window: AnyWindowHandle, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(CHORD_TIMEOUT).await;
        busy::update_window_when_free(window, cx, |_, cx| {
            let expired = cx
                .try_global::<KeymapGlobal>()
                .is_some_and(|km| km.pending_since == Some(since) && !km.pending.is_empty());
            if expired && clear_pending_chord(cx) {
                cx.refresh_windows();
            }
        })
        .await;
    })
    .detach();
}

/// gpui keystroke → the VS Code chords it can mean on `layout`, best first (see
/// `nv_keymap::KeyboardLayout::chords`). Pure-modifier keystrokes ("shift", "platform"…) → none.
///
/// gpui_macos reports shift+`[` as key `"{"` with `shift == false`; VS Code bindings name the
/// base key (`shift+cmd+[`), and on other layouts the physical key (AZERTY cmd+& is cmd+1).
pub fn to_chords(ks: &Keystroke, layout: &KeyboardLayout) -> Vec<KeyChord> {
    if matches!(
        ks.key.as_str(),
        "shift" | "control" | "alt" | "platform" | "function" | ""
    ) {
        return Vec::new();
    }
    let m = ks.modifiers;
    // gpui names keys in lowercase ("escape", "f1"); `chords` lowercases letters itself.
    let mut chords = layout.chords(&ks.key, m.shift, m.control, m.alt, m.platform);
    // AltGr is the chord ctrl+alt: what the key's option layer types decides first, as in VS
    // Code (ctrl+option+L on German is `@`, which is shift+2 on US, not ctrl+alt+l).
    if m.control && m.alt && !m.platform {
        let mut first = layout.alt_gr_chords(&ks.key, m.shift);
        first.append(&mut chords);
        chords = first;
    }
    chords
}

/// [`to_chords`] on the US layout, best candidate only.
pub fn to_chord(ks: &Keystroke) -> Option<KeyChord> {
    to_chords(ks, &KeyboardLayout::us()).into_iter().next()
}

/// The last keystroke the interceptor let through unclaimed, as its candidate chords. A
/// menu item whose shortcut is that key must not run it (see `menus::run`).
#[derive(Clone, Debug)]
pub struct DeclinedKeystroke {
    pub chords: Vec<KeyChord>,
    pub at: Instant,
}
impl Global for DeclinedKeystroke {}

/// Installed via `cx.intercept_keystrokes`. Runs before gpui's own binding/action dispatch
/// (and, on macOS, before the input handler receives a printable key unless IME composition
/// is active — the platform layer sends composing keys to the IME first).
pub fn handle_keystroke(ev: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let candidates = match cx.try_global::<KeyboardLayoutGlobal>() {
        Some(layout) => to_chords(&ev.keystroke, &layout.0),
        None => to_chords(&ev.keystroke, &KeyboardLayout::us()),
    };
    let capturing = window
        .root::<Workbench>()
        .flatten()
        .is_some_and(|root| root.read(cx).keybindings_capturing(window, cx));
    if candidates.is_empty() && !capturing {
        return;
    }
    // Follow the user's focus: commands act on the workbench of the window that got the key,
    // and `when` clauses see that window's context keys.
    let (ctx, skip_shell, previewing) = match window.root::<Workbench>() {
        Some(Some(root)) => {
            // A modal dialog owns every key: nothing reaches the workbench behind it.
            if root.read(cx).dialog_open() {
                root.update(cx, |wb, cx| wb.dialog_keystroke(&ev.keystroke, cx));
                cx.stop_propagation();
                return;
            }
            // The Keyboard Shortcuts editor's define widget and its Record Keys mode take every
            // key as the chord being typed.
            if capturing {
                root.update(cx, |wb, cx| {
                    wb.keybindings_capture(&ev.keystroke, &candidates, window, cx)
                });
                cx.stop_propagation();
                return;
            }
            // An IME composition in the focused editor, terminal or input owns the keys (VS Code's
            // keybinding dispatch skips composition events), whatever gpui_macos sends here.
            let wb = root.read(cx);
            let composing = wb.documents.iter().any(|d| {
                d.views().any(|(_, v)| {
                    let view = v.read(cx);
                    view.is_focused() && view.marked_range().is_some()
                })
            }) || wb
                .terminals
                .focused(cx)
                .is_some_and(|t| t.view.read(cx).marked_text().is_some())
                // The text inputs (Search, SCM, the find widget, the palette) and the chat
                // input have marked text of their own.
                || wb.scm_input().is_some_and(|v| {
                    let view = v.read(cx);
                    view.is_focused() && view.marked_range().is_some()
                })
                || nv_widgets::TextInput::focused(window, cx)
                    .is_some_and(|i| i.read(cx).is_composing())
                || {
                    let chat = wb.agent_panel.read(cx).input();
                    chat.focus_handle(cx).is_focused(window) && chat.read(cx).is_composing()
                };
            if composing {
                return;
            }
            // A key hides the hover (`ContentHoverController._onKeyDown`).
            root.update(cx, |wb, cx| wb.hover_hide(cx));
            // An open context menu uses the keys of its own (the arrows, Enter, Escape, ...);
            // the others are shortcuts as ever (VS Code's menu leaves them to the
            // keybinding service), with the menu, not the editor, holding the focus.
            if root.read(cx).context_menu_open() {
                if nv_widgets::context_menu::handles_keystroke(&ev.keystroke) {
                    return;
                }
                root.update(cx, |wb, cx| wb.refocus_context_menu(window, cx));
            }
            let wb = root.read(cx);
            // A focused terminal keeps the keys the shell should get, of those it can use.
            let skip_shell = wb.terminals.focused(cx).and_then(|t| {
                t.view
                    .read(cx)
                    .takes_key(&ev.keystroke)
                    .then(|| SkipShell::from_settings(&wb.settings.settings().terminal))
            });
            cx.set_global(ActiveWorkbench {
                window: window.window_handle(),
                workbench: root.downgrade(),
            });
            let wb = root.read(cx);
            let previewing = wb
                .active_markdown_preview()
                .is_some_and(|p| p.focus_handle(cx).is_focused(window));
            (wb.context_in(window, cx), skip_shell, previewing)
        }
        _ => (cx.global::<ContextKeysGlobal>().0.clone(), None, false),
    };
    let escape = ev.keystroke.key == "escape";
    let cmd = ev.keystroke.modifiers.platform;
    // Editor commands only claim their keys (and chord prefixes) while an editor has text
    // focus; otherwise the key goes on to the focused widget (the palette's text field
    // handles cmd+a/c/v/x).
    // The find widget's commands also claim theirs while its inputs have focus (VS Code
    // binds them `when: editorFocus`).
    // From a Markdown preview they go to its source.
    // The focused sticky widget is part of the editor (`editorTextFocus` is false while it
    // has the focus, so only its own bindings match).
    let editor_focus = ctx.is_true("editorTextFocus") || ctx.is_true("stickyScrollFocused");
    let widget_focus = ctx.is_true("editorFocus");
    let keep = |command: &str| {
        editor_focus
            || !is_editor_command(command)
            || ((widget_focus || previewing) && is_find_command(command))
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
        let (r, used) = km
            .keymap
            .resolve_chords_where(&km.pending, &candidates, &ctx, &keep);
        // VS Code's terminal key handler (`attachCustomKeyEventHandler`): unless the
        // workbench takes the key, xterm.js gets it, and no chord starts.
        let found = match &r {
            Resolution::Match { command, .. } => KeybindingMatch::Command(command),
            Resolution::Pending => KeybindingMatch::MoreChordsNeeded,
            Resolution::NoMatch => KeybindingMatch::NoMatch,
        };
        if skip_shell
            .as_ref()
            .is_some_and(|s| !s.workbench_handles(found, had_pending, escape, cmd))
        {
            km.pending.clear();
            km.pending_since = None;
            return (Resolution::NoMatch, had_pending, None);
        }
        match (&r, used) {
            (Resolution::Pending, Some(chord)) => {
                km.pending.push(chord);
                km.pending_since = Some(Instant::now());
            }
            _ => {
                km.pending.clear();
                km.pending_since = None;
            }
        }
        (r, had_pending, km.pending_since)
    });

    if matches!(resolution, Resolution::NoMatch) && !had_pending {
        cx.set_global(DeclinedKeystroke {
            chords: candidates,
            at: Instant::now(),
        });
    } else if cx.has_global::<DeclinedKeystroke>() {
        cx.remove_global::<DeclinedKeystroke>();
    }
    match resolution {
        Resolution::Match { command, args } => {
            cx.stop_propagation();
            // The switcher commands learn which key's release accepts.
            let args =
                crate::editor_picker::keybinding_args(&command, &ev.keystroke.modifiers, &args)
                    .unwrap_or(args);
            dispatch_command(&command, &args, window, cx);
        }
        Resolution::Pending => {
            cx.stop_propagation();
            if let Some(since) = since {
                schedule_chord_expiry(since, window.window_handle(), cx);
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: None,
        }
    }

    fn strings(chords: Vec<KeyChord>) -> Vec<String> {
        chords.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn ctrl_option_l_on_a_german_layout_prepends_the_altgr_chord() {
        let de = KeyboardLayout::from_rows4(&[("l", ["l", "L", "@", ""])]);
        let both = Modifiers {
            control: true,
            alt: true,
            ..Modifiers::none()
        };
        assert_eq!(
            strings(to_chords(&ks("l", both), &de)),
            ["shift+2", "ctrl+alt+l"]
        );
    }

    #[test]
    fn option_alone_is_unchanged() {
        let de = KeyboardLayout::from_rows4(&[("l", ["l", "L", "@", ""])]);
        let alt = Modifiers {
            alt: true,
            ..Modifiers::none()
        };
        assert_eq!(strings(to_chords(&ks("l", alt), &de)), ["alt+l"]);
        // With cmd held the layer is not consulted either.
        let all = Modifiers {
            control: true,
            alt: true,
            platform: true,
            ..Modifiers::none()
        };
        assert_eq!(strings(to_chords(&ks("l", all), &de)), ["ctrl+alt+cmd+l"]);
    }
}
