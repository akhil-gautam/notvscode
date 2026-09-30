//! Preferences: Color Theme: grouped rows, delayed preview, cancel restores, Enter saves
//! `workbench.colorTheme` (choosing the default removes it).
mod support;

use gpui::TestAppContext;
use nv_shell::{ThemeGlobal, theme_picker::PREVIEW_DELAY};
use support::{Harness, setup};

fn theme_name(cx: &mut TestAppContext) -> String {
    cx.update(|cx| cx.global::<ThemeGlobal>().0.name.clone())
}

fn rows(h: &Harness, cx: &mut TestAppContext) -> (Vec<(String, Option<String>)>, Option<usize>) {
    h.window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            (
                p.items()
                    .iter()
                    .map(|i| (i.label.clone(), i.separator.clone()))
                    .collect(),
                p.active(),
            )
        })
        .unwrap()
}

fn wait_for_preview(cx: &mut TestAppContext) {
    cx.executor().advance_clock(PREVIEW_DELAY);
    cx.run_until_parked();
}

#[gpui::test]
fn light_then_dark_themes_with_the_current_one_focused(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    assert!(h.context_true(cx, "inQuickOpen"));
    let (items, active) = rows(&h, cx);
    let labels: Vec<&str> = items.iter().map(|i| i.0.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Light (Visual Studio)",
            "Light 2026",
            "Light Modern",
            "Light+",
            "Dark (Visual Studio)",
            "Dark 2026",
            "Dark Modern",
            "Dark+"
        ]
    );
    assert_eq!(items[0].1.as_deref(), Some("light themes"));
    assert_eq!(items[4].1.as_deref(), Some("dark themes"));
    assert_eq!(active, Some(5), "Dark 2026 is current");
    let placeholder_shown = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .query(cx)
                .is_empty()
        })
        .unwrap();
    assert!(placeholder_shown);
}

#[gpui::test]
fn focus_previews_after_a_delay_and_escape_restores(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_keystrokes(h.any, "down");
    assert_eq!(theme_name(cx), "Dark 2026", "not before the delay");
    wait_for_preview(cx);
    assert_eq!(theme_name(cx), "Dark Modern");
    // Moving on quickly previews only the theme that stays focused.
    cx.simulate_keystrokes(h.any, "down");
    cx.executor().advance_clock(PREVIEW_DELAY / 2);
    cx.simulate_keystrokes(h.any, "up up");
    wait_for_preview(cx);
    assert_eq!(theme_name(cx), "Dark 2026");
    cx.simulate_keystrokes(h.any, "up");
    wait_for_preview(cx);
    assert_eq!(theme_name(cx), "Visual Studio Dark");
    cx.simulate_keystrokes(h.any, "escape");
    wait_for_preview(cx);
    assert_eq!(theme_name(cx), "Dark 2026");
    assert!(!h.context_true(cx, "inQuickOpen"));
}

/// Another quick input opened over a preview cancels the picker, as VS Code's `onDidHide`
/// without an accept does: the saved theme comes back.
#[gpui::test]
fn another_quick_input_over_a_preview_restores_the_theme(cx: &mut TestAppContext) {
    let h = setup(cx);
    for keys in ["cmd-shift-p", "cmd-p", "ctrl-r", "cmd-k cmd-t"] {
        cx.simulate_keystrokes(h.any, "cmd-k cmd-t down");
        wait_for_preview(cx);
        assert_eq!(theme_name(cx), "Dark Modern");
        cx.simulate_keystrokes(h.any, keys);
        cx.run_until_parked();
        assert_eq!(theme_name(cx), "Dark 2026", "{keys}");
        assert!(h.context_true(cx, "inQuickOpen"));
        wait_for_preview(cx);
        assert_eq!(theme_name(cx), "Dark 2026", "{keys}: no late preview");
        cx.simulate_keystrokes(h.any, "escape");
        cx.run_until_parked();
        assert_eq!(theme_name(cx), "Dark 2026", "{keys}, then escape");
    }
}

#[gpui::test]
fn enter_saves_the_theme_and_the_default_removes_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{\n    // mine\n    \"editor.fontSize\": 14\n}").unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();

    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_input(h.any, "light+");
    assert_eq!(rows(&h, cx).0[0].0, "Light+");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Light+");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\n    // mine\n    \"editor.fontSize\": 14,\n    \"workbench.colorTheme\": \"Light+\"\n}"
    );

    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_input(h.any, "dark 2026");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Dark 2026");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\n    // mine\n    \"editor.fontSize\": 14\n}"
    );
}

#[gpui::test]
fn the_palette_lists_it_as_preferences_color_theme(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "color theme");
    assert_eq!(rows(&h, cx).0[0].0, "Preferences: Color Theme");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(rows(&h, cx).0.len(), 8);
}
