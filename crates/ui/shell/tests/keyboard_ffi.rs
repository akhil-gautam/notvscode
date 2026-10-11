//! The live `UCKeyTranslate` read of the current input source, on the main thread
//! (`harness = false`: this `main` is the process's main thread, as the Text Input Sources
//! API requires). Skips, loudly, where there is no layout to read.
use nv_keymap::{KeyboardLayout, MAC_KEY_CODES};
use nv_shell::keyboard::{current_layout, current_layout_id};

fn main() {
    if !cfg!(target_os = "macos") {
        eprintln!("keyboard_ffi: SKIPPED (not macOS)");
        return;
    }
    let id = current_layout_id();
    let Some(layout) = current_layout() else {
        // No key layout data: a headless session, or an input source without `uchr`.
        eprintln!("keyboard_ffi: SKIPPED: no uchr layout for input source {id:?}");
        return;
    };
    assert!(layout.keys().iter().any(|k| k.code == "IntlBackslash"));
    // The option layers are read (the `UCKeyTranslate` call must not panic on any key); most
    // keys type something else there on the macOS layouts.
    let optioned = layout
        .keys()
        .iter()
        .filter(|k| !k.with_alt_gr.is_empty())
        .count();
    assert!(
        optioned >= 20,
        "only {optioned} keys type on the option layer"
    );
    println!("keyboard_ffi: input source {id:?}");
    assert_eq!(layout.keys().len(), MAC_KEY_CODES.len());
    let typed = layout.keys().iter().filter(|k| !k.value.is_empty()).count();
    assert!(typed >= 40, "only {typed} keys type something");
    // Shift reaches UCKeyTranslate: most keys type something else with it.
    let shifted = layout
        .keys()
        .iter()
        .filter(|k| !k.with_shift.is_empty() && k.with_shift != k.value)
        .count();
    assert!(shifted >= 40, "only {shifted} keys change with shift");
    if id.as_deref() == Some("com.apple.keylayout.US") {
        // On US the live table is the literal one, key for key, in the plain and shift
        // layers (the literal has no option layers; the live ISO key types its own).
        let layers = |l: &KeyboardLayout| -> Vec<(String, String, String)> {
            l.keys()
                .iter()
                .filter(|k| k.code != "IntlBackslash")
                .map(|k| (k.code.to_string(), k.value.clone(), k.with_shift.clone()))
                .collect()
        };
        assert_eq!(layers(&layout), layers(&KeyboardLayout::us()));
        // What gpui reports for shift+cmd+1 and shift+cmd+] (Open Next Editor) on US.
        for (key, chord) in [("!", "shift+cmd+1"), ("}", "shift+cmd+]")] {
            let chords = layout.chords(key, false, false, false, true);
            assert_eq!(chords[0].to_string(), chord, "{key}");
        }
    } else {
        eprintln!("keyboard_ffi: not US; exact-table checks skipped");
    }
    println!("keyboard_ffi: ok ({typed} keys)");
}
