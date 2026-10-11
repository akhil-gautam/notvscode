use gpui::{AnyWindowHandle, Keystroke, Modifiers, TestAppContext};
use nv_keymap::parse_key_sequence;
use nv_shell::{
    Workbench,
    keys::{chord_label, pending_chord_status, to_chord},
};

fn ks(key: &str, shift: bool, cmd: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            shift,
            platform: cmd,
            ..Modifiers::default()
        },
        key: key.into(),
        key_char: None,
    }
}

fn chord(k: &Keystroke) -> String {
    to_chord(k).map(|c| c.to_string()).unwrap_or_default()
}

#[test]
fn shifted_us_characters_map_to_shift_plus_base_key() {
    let table = [
        ("~", "`"),
        ("!", "1"),
        ("@", "2"),
        ("#", "3"),
        ("$", "4"),
        ("%", "5"),
        ("^", "6"),
        ("&", "7"),
        ("*", "8"),
        ("(", "9"),
        (")", "0"),
        ("_", "-"),
        ("+", "="),
        ("{", "["),
        ("}", "]"),
        ("|", "\\"),
        (":", ";"),
        ("\"", "'"),
        ("<", ","),
        (">", "."),
        ("?", "/"),
    ];
    for (shifted, base) in table {
        let want = format!("shift+cmd+{base}");
        // macOS form: the shifted character with shift=false.
        assert_eq!(chord(&ks(shifted, false, true)), want, "{shifted:?}");
        // Some platforms report both the shifted character and shift=true.
        assert_eq!(chord(&ks(shifted, true, true)), want, "{shifted:?} + shift");
        // The already-normalized form.
        assert_eq!(chord(&ks(base, true, true)), want, "{base:?} + shift");
    }
}

#[test]
fn unshifted_keys_and_named_keys_are_unchanged() {
    assert_eq!(chord(&ks("[", false, true)), "cmd+[");
    assert_eq!(chord(&ks("p", true, true)), "shift+cmd+p");
    assert_eq!(chord(&ks("escape", false, false)), "escape");
    assert_eq!(chord(&ks("f1", false, false)), "f1");
    assert_eq!(chord(&ks("-", false, true)), "cmd+-");
    assert_eq!(to_chord(&ks("shift", true, false)), None);
}

#[test]
fn uppercase_letter_maps_to_shift_plus_lowercase() {
    assert_eq!(chord(&ks("P", false, true)), "shift+cmd+p");
    assert_eq!(chord(&ks("P", true, true)), "shift+cmd+p");
}

#[gpui::test]
fn shift_cmd_bracket_binding_resolves_from_both_keystroke_forms(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    cx.update(|cx| {
        let report = cx.global_mut::<nv_shell::KeymapGlobal>().keymap.load_layer(
            nv_keymap::Layer::User,
            r#"[{ "key": "shift+cmd+[", "command": "workbench.action.togglePanel" }]"#,
            &|_| true,
        );
        assert_eq!(report.loaded, 1);
    });
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    let panel = |cx: &mut TestAppContext| window.update(cx, |wb, _, _| wb.panel_visible).unwrap();
    assert!(!panel(cx));

    // What gpui_macos reports for shift+cmd+[.
    cx.simulate_keystrokes(any, "cmd-{");
    assert!(panel(cx), "cmd-{{ (macOS form) matches shift+cmd+[");

    cx.simulate_keystrokes(any, "cmd-shift-[");
    assert!(!panel(cx), "cmd-shift-[ matches shift+cmd+[");
}

#[test]
fn chord_labels_use_mac_glyphs() {
    let label = |s: &str| chord_label(&parse_key_sequence(s).unwrap()[0]);
    assert_eq!(label("cmd+k"), "⌘K");
    assert_eq!(label("shift+cmd+["), "⇧⌘[");
    assert_eq!(label("ctrl+shift+alt+cmd+p"), "⌃⇧⌥⌘P");
    assert_eq!(label("alt+cmd+left"), "⌥⌘←");
    assert_eq!(label("ctrl+escape"), "⌃Escape");
    assert_eq!(label("f1"), "F1");
}

#[test]
fn pending_chord_status_matches_vs_code_sentence() {
    assert_eq!(pending_chord_status(&[]), None);
    assert_eq!(
        pending_chord_status(&parse_key_sequence("cmd+k").unwrap()).as_deref(),
        Some("(⌘K) was pressed. Waiting for second key of chord...")
    );
}

#[gpui::test]
fn keystrokes_map_through_the_current_layout(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    cx.update(|cx| {
        cx.global_mut::<nv_shell::KeymapGlobal>().keymap.load_layer(
            nv_keymap::Layer::User,
            r#"[{ "key": "cmd+1", "command": "workbench.action.togglePanel" }]"#,
            &|_| true,
        );
    });
    let window = cx.add_window(Workbench::new);
    let any: AnyWindowHandle = window.into();
    let panel = |cx: &mut TestAppContext| window.update(cx, |wb, _, _| wb.panel_visible).unwrap();

    // US: cmd+& is shift+cmd+7, which is not bound.
    cx.simulate_keystrokes(any, "cmd-&");
    assert!(!panel(cx));

    // French AZERTY: the same keystroke is the physical 1 key, so it runs cmd+1.
    cx.update(|cx| {
        cx.set_global(nv_shell::keyboard::KeyboardLayoutGlobal(
            nv_keymap::KeyboardLayout::from_rows(&[("1", "&", "1"), ("7", "è", "7")]),
        ))
    });
    cx.simulate_keystrokes(any, "cmd-&");
    assert!(panel(cx), "AZERTY cmd+& runs the cmd+1 binding");
}

#[test]
fn off_the_main_thread_the_layout_is_not_read() {
    // libtest runs this on a worker thread; the live read is `tests/keyboard_ffi.rs`.
    assert!(nv_shell::keyboard::current_layout().is_none());
    assert!(nv_shell::keyboard::current_layout_id().is_none());
    let us = nv_keymap::KeyboardLayout::us();
    assert_eq!(nv_shell::keyboard::system_layout().keys(), us.keys());
}
