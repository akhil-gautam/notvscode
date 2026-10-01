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
    let (query, placeholder) = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            (p.query(cx), p.placeholder(cx))
        })
        .unwrap();
    assert_eq!(query, "");
    assert_eq!(
        placeholder.as_ref(),
        "Select Color Theme (detect system color mode disabled)"
    );
}

/// Filtering previews the theme that ends up focused, even at the same row.
#[gpui::test]
fn filtering_previews_the_focused_theme(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_input(h.any, "light");
    wait_for_preview(cx);
    assert_eq!(rows(&h, cx).1, Some(0));
    assert_eq!(theme_name(cx), "Visual Studio Light");
    cx.simulate_input(h.any, "+");
    wait_for_preview(cx);
    assert_eq!(
        (rows(&h, cx).0[0].0.as_str(), rows(&h, cx).1),
        ("Light+", Some(0))
    );
    assert_eq!(theme_name(cx), "Light+");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Dark 2026");
}

fn user_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn pick(h: &Harness, cx: &mut TestAppContext, label: &str) {
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    cx.simulate_input(h.any, label);
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
}

/// A settings file with unsaved changes in an editor is not written behind its back (VS
/// Code's `errorConfigurationFileDirty`); a broken one is refused with VS Code's message.
#[gpui::test]
fn unsaved_or_broken_user_settings_are_not_written(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    h.open(cx, &user);
    cx.simulate_input(h.any, " ");
    let before = theme_name(cx);
    pick(&h, cx, "light+");
    assert_eq!(std::fs::read_to_string(&user).unwrap(), "{\n}");
    // Not saved, so not kept: the theme goes back (VS Code's picker on a failed write).
    assert_eq!(theme_name(cx), before);
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert_eq!(
        message.as_deref(),
        Some(
            "Unable to write into user settings because the file has unsaved changes. Please save the user settings file first and then try again."
        )
    );
    cx.simulate_keystrokes(h.any, "cmd-z");
    cx.run_until_parked();
    std::fs::write(&user, "[1]").unwrap();
    pick(&h, cx, "dark+");
    assert_eq!(theme_name(cx), before);
    let message = h.window.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert_eq!(
        message.as_deref(),
        Some(
            "Unable to write into user settings. Please open the user settings to correct errors/warnings in it and try again."
        )
    );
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

/// A settings.json open and clean in a tab follows the theme picker's write: the buffer
/// shows `workbench.colorTheme`, and a later Save keeps it (it used to write the stale text
/// back over it).
#[gpui::test]
fn the_picker_writes_settings_json_while_it_is_open_and_the_buffer_follows(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    h.open(cx, &user);
    pick(&h, cx, "light+");
    cx.run_until_parked();
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("\"workbench.colorTheme\": \"Light+\"")
    );
    assert!(
        h.text(cx).contains("Light+"),
        "the buffer reloaded: {:?}",
        h.text(cx)
    );
    assert!(!h.edited(cx));
    cx.simulate_input(h.any, "// mine\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "no conflict");
    let saved = std::fs::read_to_string(&user).unwrap();
    assert!(saved.contains("// mine"), "{saved:?}");
    assert!(
        saved.contains("\"workbench.colorTheme\": \"Light+\""),
        "{saved:?}"
    );
}
