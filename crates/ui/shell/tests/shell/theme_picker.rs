//! Preferences: Color Theme: grouped rows, delayed preview, cancel restores, Enter saves
//! `workbench.colorTheme` (choosing the default removes it).
use crate::support;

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
fn the_picker_groups_light_dark_high_contrast_with_the_bundle_separators(cx: &mut TestAppContext) {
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
            "Quiet Light",
            "Solarized Light",
            "Abyss",
            "Dark (Visual Studio)",
            "Dark 2026",
            "Dark Modern",
            "Dark+",
            "Kimbie Dark",
            "Monokai",
            "Monokai Dimmed",
            "Red",
            "Solarized Dark",
            "Tomorrow Night Blue",
            "Dark High Contrast",
            "Light High Contrast",
        ]
        .into_iter()
        .chain(nv_theme::PACKS.iter().map(|p| p.id(nv_theme::Variant::Day)))
        .chain(
            nv_theme::PACKS
                .iter()
                .map(|p| p.id(nv_theme::Variant::Night))
        )
        .collect::<Vec<_>>()
    );
    let separators: Vec<(usize, &str)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.1.as_deref().map(|s| (i, s)))
        .collect();
    assert_eq!(
        separators,
        [
            (0, "light themes"),
            (6, "dark themes"),
            (17, "high contrast themes"),
            (19, "notvscode day themes"),
            (29, "notvscode night themes")
        ]
    );
    assert_eq!(active, Some(8), "Dark 2026 is current");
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
    assert_eq!(rows(&h, cx).0.len(), 39);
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

fn workspace_settings(h: &Harness, cx: &mut TestAppContext, text: &str) -> std::path::PathBuf {
    nv_shell_support_open_folder(h, cx);
    let path = nv_settings::workspace_settings_path(&h.dir);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    path
}

fn nv_shell_support_open_folder(h: &Harness, cx: &mut TestAppContext) {
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn placeholder(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .unwrap()
                .picker
                .read(cx)
                .placeholder(cx)
                .to_string()
        })
        .unwrap()
}

#[test]
fn the_placeholder_variants_are_the_bundles() {
    use gpui::WindowAppearance::{Dark, Light};
    use nv_shell::theming::placeholder as p;
    assert_eq!(
        p(false, Dark, None),
        "Select Color Theme (detect system color mode disabled)"
    );
    assert_eq!(
        p(true, Dark, None),
        "Select Color Theme for System Dark Mode"
    );
    assert_eq!(
        p(true, Light, None),
        "Select Color Theme for System Light Mode"
    );
    assert_eq!(
        p(true, Dark, Some(false)),
        "Select Color Theme for High Contrast Dark Mode"
    );
    assert_eq!(
        p(true, Light, Some(true)),
        "Select Color Theme for High Contrast Light Mode"
    );
}

#[gpui::test]
fn the_placeholder_and_its_variants_follow_auto_detect(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}");
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    assert_eq!(
        placeholder(&h, cx),
        "Select Color Theme (detect system color mode disabled)"
    );
    let tooltip = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.quick
                    .as_ref()
                    .unwrap()
                    .picker
                    .read(cx)
                    .title_button()
                    .map(|b| b.tooltip.clone())
            })
            .unwrap()
    };
    assert_eq!(
        tooltip(&h, cx).as_deref(),
        Some("Detect system color mode disabled. Click to configure.")
    );
    cx.simulate_keystrokes(h.any, "escape");
    user_settings(&h, cx, "{ \"window.autoDetectColorScheme\": true }");
    cx.update(|cx| nv_shell::theming::simulate_appearance(cx, Some(gpui::WindowAppearance::Dark)));
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    assert_eq!(
        placeholder(&h, cx),
        "Select Color Theme for System Dark Mode"
    );
    assert_eq!(
        tooltip(&h, cx).as_deref(),
        Some("Detect system color mode enabled. Click to configure.")
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.update(|cx| nv_shell::theming::simulate_appearance(cx, Some(gpui::WindowAppearance::Light)));
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    assert_eq!(
        placeholder(&h, cx),
        "Select Color Theme for System Light Mode"
    );
}

/// The title button opens the Settings editor on the auto-detect setting.
#[gpui::test]
fn the_title_button_opens_the_auto_detect_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}");
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    assert!(h.bounds(cx, "palette-title-button").is_some());
    h.click(cx, "palette-title-button");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "inQuickOpen"));
    let state = h
        .window
        .update(cx, |wb, _, cx| wb.settings_editor_state(cx))
        .unwrap();
    assert_eq!(
        state.map(|(_, q)| q).as_deref(),
        Some("@id:window.autoDetectColorScheme")
    );
}

#[gpui::test]
fn auto_detect_follows_the_window_appearance_and_picks_the_preferred_theme(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    user_settings(
        &h,
        cx,
        r#"{
            "window.autoDetectColorScheme": true,
            "workbench.preferredDarkColorTheme": "Abyss",
            "workbench.preferredLightColorTheme": "Quiet Light",
            "workbench.colorTheme": "Monokai"
        }"#,
    );
    cx.update(|cx| nv_shell::theming::simulate_appearance(cx, Some(gpui::WindowAppearance::Dark)));
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Abyss");
    cx.update(|cx| nv_shell::theming::simulate_appearance(cx, Some(gpui::WindowAppearance::Light)));
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Quiet Light");
    // Choosing a theme sets the preferred one of the mode, not `workbench.colorTheme`.
    let path = h.dir.join("user").join("settings.json");
    pick(&h, cx, "solarized light");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("\"workbench.preferredLightColorTheme\": \"Solarized Light\""),
        "{text}"
    );
    assert!(
        text.contains("\"workbench.colorTheme\": \"Monokai\""),
        "{text}"
    );
    assert_eq!(theme_name(cx), "Solarized Light");
    // Auto-detect off again: the plain setting.
    user_settings(&h, cx, "{ \"workbench.colorTheme\": \"Monokai\" }");
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Monokai");
}

#[gpui::test]
fn choosing_writes_the_workspace_file_only_when_the_workspace_sets_the_key(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    let workspace = workspace_settings(&h, cx, "{\n    \"editor.tabSize\": 3\n}");
    pick(&h, cx, "quiet light");
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("\"workbench.colorTheme\": \"Quiet Light\"")
    );
    assert!(
        !std::fs::read_to_string(&workspace)
            .unwrap()
            .contains("colorTheme")
    );
    // Now the workspace sets the key: the next choice goes there, and the user's stays.
    std::fs::write(&workspace, "{\n    \"workbench.colorTheme\": \"Red\"\n}").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Red", "the workspace's theme shows");
    pick(&h, cx, "monokai dimmed");
    assert!(
        std::fs::read_to_string(&workspace)
            .unwrap()
            .contains("\"workbench.colorTheme\": \"Monokai Dimmed\"")
    );
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("Quiet Light")
    );
    assert_eq!(theme_name(cx), "Monokai Dimmed");
}

#[gpui::test]
fn the_toggle_command_swaps_the_preferred_themes_and_refuses_under_auto_detect_with_nls_23702(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let user = user_settings(
        &h,
        cx,
        "{ \"workbench.preferredLightColorTheme\": \"Quiet Light\", \"workbench.preferredDarkColorTheme\": \"Abyss\" }",
    );
    assert_eq!(theme_name(cx), "Dark 2026");
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(theme_name(cx), "Quiet Light");
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("\"workbench.colorTheme\": \"Quiet Light\"")
    );
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(theme_name(cx), "Abyss");
    std::fs::write(
        &user,
        "{ \"window.autoDetectColorScheme\": true, \"workbench.preferredDarkColorTheme\": \"Abyss\" }",
    )
    .unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let before = theme_name(cx);
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(theme_name(cx), before);
    let text = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .last()
                .map(|n| n.text().to_string())
        })
        .unwrap();
    assert_eq!(
        text.as_deref(),
        Some(
            "Cannot toggle between light and dark themes when `window.autoDetectColorScheme` is enabled in settings."
        )
    );
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn legacy_names_still_migrate(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(
        &h,
        cx,
        "{ \"workbench.colorTheme\": \"Default Light Modern\" }",
    );
    assert_eq!(theme_name(cx), "Light Modern");
    user_settings(&h, cx, "{ \"workbench.colorTheme\": \"Default Dark+\" }");
    assert_eq!(theme_name(cx), "Dark+");
    // The high contrast themes' ids are the settings' values.
    user_settings(
        &h,
        cx,
        "{ \"workbench.colorTheme\": \"Default High Contrast\" }",
    );
    assert_eq!(theme_name(cx), "Default High Contrast");
}

#[gpui::test]
fn the_toggle_and_icon_commands_are_registered_preferences(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "toggle between light");
    assert_eq!(
        rows(&h, cx).0[0].0,
        "Preferences: Toggle between Light/Dark Themes"
    );
}

fn write_theme(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn background(cx: &mut TestAppContext) -> nv_theme::Rgba {
    cx.update(|cx| {
        cx.global::<ThemeGlobal>()
            .0
            .color("editor.background")
            .unwrap()
    })
}

/// A theme file in the themes folder is listed under its kind, chosen by its label, and edits
/// to the file show at once; a broken file keeps the theme that was showing and says why.
#[gpui::test]
fn a_user_theme_is_listed_chosen_and_reloaded_when_its_file_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(&h, cx, "{\n}");
    let dir = user.parent().unwrap().join("themes");
    let file = write_theme(
        &dir,
        "mine.json",
        r##"{ "name": "My Dark", "type": "dark", "colors": { "editor.background": "#102030" } }"##,
    );
    write_theme(
        &dir,
        "paper.json",
        r##"{ "name": "My Paper", "type": "light", "colors": {} }"##,
    );
    cx.simulate_keystrokes(h.any, "cmd-k cmd-t");
    let (items, _) = rows(&h, cx);
    let labels: Vec<&str> = items.iter().map(|i| i.0.as_str()).collect();
    assert!(
        labels.contains(&"My Dark") && labels.contains(&"My Paper"),
        "{labels:?}"
    );
    let at = |label: &str| labels.iter().position(|l| *l == label).unwrap();
    assert!(at("My Paper") < at("Abyss"), "light themes come first");
    assert!(at("Abyss") < at("My Dark") && at("My Dark") < at("Dark High Contrast"));
    cx.simulate_keystrokes(h.any, "escape");
    pick(&h, cx, "my dark");
    assert_eq!(theme_name(cx), "My Dark");
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("\"workbench.colorTheme\": \"My Dark\"")
    );
    assert_eq!(background(cx), nv_theme::Rgba::rgb(0x10, 0x20, 0x30));
    // An edit of the file shows at once.
    std::fs::write(
        &file,
        r##"{ "name": "My Dark", "type": "dark", "colors": { "editor.background": "#405060" } }"##,
    )
    .unwrap();
    cx.update(nv_shell::settings::simulate_theme_file_change);
    cx.run_until_parked();
    assert_eq!(background(cx), nv_theme::Rgba::rgb(0x40, 0x50, 0x60));
    // A file that does not parse: the theme stays, the status bar says why.
    std::fs::write(&file, "{ nope").unwrap();
    cx.update(nv_shell::settings::simulate_theme_file_change);
    cx.run_until_parked();
    assert_eq!(background(cx), nv_theme::Rgba::rgb(0x40, 0x50, 0x60));
    let message = h
        .window
        .update(cx, |wb, _, _| wb.status_message())
        .unwrap()
        .unwrap();
    assert!(
        message.contains("mine.json") && message.contains("Unable to load"),
        "{message}"
    );
    // Fixed: the error goes away.
    std::fs::write(
        &file,
        r##"{ "name": "My Dark", "type": "dark", "colors": { "editor.background": "#0a0b0c" } }"##,
    )
    .unwrap();
    cx.update(nv_shell::settings::simulate_theme_file_change);
    cx.run_until_parked();
    assert_eq!(background(cx), nv_theme::Rgba::rgb(0x0a, 0x0b, 0x0c));
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.status_message()).unwrap(),
        None
    );
}

/// A path in `workbench.colorTheme` is read from the user's file only: the workspace's is
/// ignored.
#[gpui::test]
fn a_path_in_the_user_layer_resolves_and_a_path_in_the_workspace_layer_is_ignored(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let theme = write_theme(
        &h.dir.join("elsewhere"),
        "t.json",
        r##"{ "name": "By Path", "type": "light", "colors": { "editor.background": "#fafafa" } }"##,
    );
    user_settings(
        &h,
        cx,
        &format!(
            "{{ \"workbench.colorTheme\": {} }}",
            serde_json::json!(theme)
        ),
    );
    assert_eq!(theme_name(cx), "By Path");
    workspace_settings(
        &h,
        cx,
        &format!(
            "{{ \"workbench.colorTheme\": {} }}",
            serde_json::json!(theme)
        ),
    );
    user_settings(&h, cx, "{ \"workbench.colorTheme\": \"Abyss\" }");
    cx.run_until_parked();
    assert_eq!(
        theme_name(cx),
        "Abyss",
        "the workspace's path is not followed"
    );
}

/// The theme follows the window in front: two windows with their own workspace themes.
#[gpui::test]
fn a_workspace_color_theme_applies_when_that_window_is_active(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{\n}");
    let first = h.dir.join("one");
    let second = h.dir.join("two");
    for (dir, theme) in [(&first, "Red"), (&second, "Quiet Light")] {
        write_theme(
            &dir.join(".vscode"),
            "settings.json",
            &format!("{{ \"workbench.colorTheme\": \"{theme}\" }}"),
        );
    }
    let open = |window: gpui::WindowHandle<nv_shell::Workbench>,
                dir: std::path::PathBuf,
                cx: &mut TestAppContext| {
        window
            .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
            .unwrap();
        cx.run_until_parked();
    };
    open(h.window, first, cx);
    assert_eq!(theme_name(cx), "Red");
    let other = cx.add_window(nv_shell::Workbench::new);
    other
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    open(other, second, cx);
    assert_eq!(theme_name(cx), "Quiet Light");
    h.window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Red", "the first window came to the front");
    other
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Quiet Light");
}

/// Bundle `toggleLightDarkThemes`: a high contrast theme toggles to the high contrast
/// preferences, and nothing is written when the preference names no theme.
#[gpui::test]
fn the_toggle_maps_high_contrast_and_skips_unknown_preferences(cx: &mut TestAppContext) {
    let h = setup(cx);
    let user = user_settings(
        &h,
        cx,
        "{ \"workbench.colorTheme\": \"Dark High Contrast\", \"workbench.preferredHighContrastLightColorTheme\": \"Light High Contrast\", \"workbench.preferredHighContrastColorTheme\": \"Dark High Contrast\" }",
    );
    assert_eq!(theme_name(cx), "Default High Contrast");
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(theme_name(cx), "Default High Contrast Light");
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(theme_name(cx), "Default High Contrast");
    // An unknown preferred theme: no write, no change.
    std::fs::write(
        &user,
        "{ \"workbench.colorTheme\": \"Abyss\", \"workbench.preferredLightColorTheme\": \"No Such Theme\" }",
    )
    .unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let before = std::fs::read_to_string(&user).unwrap();
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    assert_eq!(std::fs::read_to_string(&user).unwrap(), before);
    assert_eq!(theme_name(cx), "Abyss");
}

#[gpui::test]
fn the_toggle_refusal_has_an_open_settings_button(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(&h, cx, "{ \"window.autoDetectColorScheme\": true }");
    run(&h, cx, "workbench.action.toggleLightDarkThemes");
    let actions = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications().items().last().map(|n| {
                n.actions()
                    .primary
                    .iter()
                    .map(|a| a.label.clone())
                    .collect::<Vec<_>>()
            })
        })
        .unwrap();
    assert_eq!(actions, Some(vec!["Open Settings".to_string()]));
    // The button is a closure of the notification, not a command id: nothing is registered
    // under the old id and the Keyboard Shortcuts editor has no row for it.
    let id = "workbench.action.openAutoDetectColorSchemeSettings";
    assert!(cx.update(|cx| cx.global::<nv_shell::Commands>().0.get(id).is_none()));
    assert!(
        cx.update(|cx| nv_shell::keybindings_commands::command_catalog(cx))
            .iter()
            .all(|(c, _, _)| c != id)
    );
    h.window
        .update(cx, |wb, window, cx| {
            let n = wb.notifications().items().last().unwrap().id();
            wb.run_notification_action(n, 0, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let state = h
        .window
        .update(cx, |wb, _, cx| wb.settings_editor_state(cx))
        .unwrap();
    assert_eq!(
        state.map(|(_, q)| q).as_deref(),
        Some("window.autoDetectColorScheme")
    );
}

/// A theme file named by path is read again when it changed, not on every unrelated change to
/// the user's settings.
#[gpui::test]
fn an_unrelated_settings_change_does_not_reload_the_theme_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    let theme = write_theme(
        &h.dir.join("elsewhere"),
        "t.json",
        r##"{ "name": "By Path", "type": "light", "colors": { "editor.background": "#fafafa" } }"##,
    );
    let text = |extra: &str| {
        format!(
            "{{ \"workbench.colorTheme\": {}{extra} }}",
            serde_json::json!(theme)
        )
    };
    let user = user_settings(&h, cx, &text(""));
    assert_eq!(theme_name(cx), "By Path");
    let before = cx.update(|cx| cx.global::<ThemeGlobal>().0.clone());
    std::fs::write(&user, text(", \"editor.fontSize\": 15")).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let after = cx.update(|cx| cx.global::<ThemeGlobal>().0.clone());
    assert!(
        std::sync::Arc::ptr_eq(&before, &after),
        "the file was read again"
    );
}

/// Going from a theme file to a built-in theme and back shows the file again (it is not
/// "unchanged" any more).
#[gpui::test]
fn returning_to_an_unchanged_theme_file_after_a_built_in_shows_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let theme = write_theme(
        &h.dir.join("elsewhere"),
        "t.json",
        r##"{ "name": "By Path", "type": "light", "colors": {} }"##,
    );
    let with = |value: &serde_json::Value| format!("{{ \"workbench.colorTheme\": {value} }}");
    let user = user_settings(&h, cx, &with(&serde_json::json!(theme)));
    assert_eq!(theme_name(cx), "By Path");
    std::fs::write(&user, with(&serde_json::json!("Abyss"))).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Abyss");
    std::fs::write(&user, with(&serde_json::json!(theme))).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "By Path");
}
