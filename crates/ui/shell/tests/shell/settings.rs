//! `settings.json` live: the user file styles editors, sets per-language options, switches
//! the color theme, reloads on save, and drives `files.autoSave`.
use crate::support;

use gpui::TestAppContext;
use nv_shell::{ThemeGlobal, settings::resolve_font_family};
use std::time::Duration;
use support::{Harness, setup};

fn with_user_settings(cx: &mut TestAppContext, h: &Harness, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn font(h: &Harness, cx: &mut TestAppContext) -> (String, f32, f32, u32, bool) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let v = v.read(cx);
            let s = v.style();
            (
                s.font_family.to_string(),
                f32::from(s.font_size),
                f32::from(s.line_height),
                v.editor().options.tab_size,
                v.editor().options.insert_spaces,
            )
        })
        .unwrap()
}

fn theme_name(cx: &mut TestAppContext) -> String {
    cx.update(|cx| cx.global::<ThemeGlobal>().0.name.clone())
}

#[test]
fn font_family_picks_the_first_installed_family() {
    let fonts = vec!["Menlo".to_string(), "Fira Code".to_string()];
    assert_eq!(
        resolve_font_family("'JetBrains Mono', \"Fira Code\", monospace", &fonts),
        "Fira Code"
    );
    assert_eq!(resolve_font_family("Nope, monospace", &fonts), "Menlo");
    assert_eq!(resolve_font_family("", &fonts), "Menlo");
    // Matched ignoring case, spelled as the platform names it.
    assert_eq!(resolve_font_family("fira code", &fonts), "Fira Code");
}

#[gpui::test]
fn the_font_list_is_read_in_the_background_at_startup(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    assert!(!cx.update(|cx| nv_shell::settings::font_names_ready(cx)));
    cx.run_until_parked();
    assert!(cx.update(|cx| nv_shell::settings::font_names_ready(cx)));
}

#[gpui::test]
fn user_settings_style_new_and_open_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    // VS Code's defaults: Menlo 12, line height 1.5 × 12, tab size 4, spaces.
    assert_eq!(font(&h, cx), ("Menlo".into(), 12., 18., 4, true));

    let path = with_user_settings(
        cx,
        &h,
        r#"{
            // JSONC: comments and trailing commas
            "editor.fontSize": 14,
            "editor.lineHeight": 1.5,
            "[rust]": { "editor.tabSize": 2, "editor.insertSpaces": false },
        }"#,
    );
    assert_eq!(font(&h, cx), ("Menlo".into(), 14., 21., 2, false));

    let txt = h.file("a.txt", "x\n");
    h.open(cx, &txt);
    assert_eq!(font(&h, cx), ("Menlo".into(), 14., 21., 4, true));

    std::fs::write(&path, r#"{ "editor.fontSize": 20 }"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(font(&h, cx), ("Menlo".into(), 20., 30., 4, true));
}

#[gpui::test]
fn color_theme_setting_switches_the_theme(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert_eq!(theme_name(cx), "Dark 2026");
    let path = with_user_settings(cx, &h, r#"{ "workbench.colorTheme": "Light Modern" }"#);
    assert_eq!(theme_name(cx), "Light Modern");
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    let bg = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).style().background
        })
        .unwrap();
    let light = nv_theme::Theme::light_modern();
    assert_eq!(
        bg,
        nv_editor_view::style::hsla(light.color("editor.background").unwrap())
    );

    // A broken file keeps the last good settings; an unknown theme falls back to Dark 2026.
    std::fs::write(&path, "{ \"workbench.colorTheme\": ").unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Light Modern");
    std::fs::write(&path, r#"{ "workbench.colorTheme": "Monokai Pro" }"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(theme_name(cx), "Dark 2026");
}

#[gpui::test]
fn open_user_settings_creates_the_file_and_saving_applies_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.openSettingsJson", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n}");
    assert_eq!(h.title(cx), "settings.json");

    let visible_after_blink = |h: &Harness, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).cursor_visible()
            })
            .unwrap()
    };
    assert!(!visible_after_blink(&h, cx), "the default cursor blinks");
    cx.simulate_keystrokes(h.any, "down");
    cx.simulate_input(h.any, "\"editor.cursorBlinking\": \"solid\"\n");
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    assert!(visible_after_blink(&h, cx), "a solid cursor stays visible");
}

#[gpui::test]
fn auto_save_after_delay(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_user_settings(
        cx,
        &h,
        r#"{ "files.autoSave": "afterDelay", "files.autoSaveDelay": 500 }"#,
    );
    let a = h.file("a.txt", "hello\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "well ");
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "hello\n");
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "well hello\n");
    assert_eq!(h.title(cx), "a.txt");
}

#[gpui::test]
fn auto_save_on_focus_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_user_settings(cx, &h, r#"{ "files.autoSave": "onFocusChange" }"#);
    let a = h.file("a.txt", "hello\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    // Opening the command palette moves focus out of the editor.
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xhello\n");
}

#[gpui::test]
fn auto_save_on_window_change_skips_untitled_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_user_settings(cx, &h, r#"{ "files.autoSave": "onFocusChange" }"#);
    let a = h.file("a.txt", "hello\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "cmd-n");
    cx.simulate_input(h.any, "draft");
    cx.run_until_parked();
    gpui::VisualTestContext::from_window(h.any, cx).deactivate_window();
    cx.run_until_parked();
    // VS Code never auto saves untitled editors: no Save As panel on every app switch.
    assert!(
        !cx.did_prompt_for_new_path(),
        "an untitled file asked where"
    );
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xhello\n");
}

#[gpui::test]
fn auto_save_on_window_change_waits_for_the_window(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_user_settings(cx, &h, r#"{ "files.autoSave": "onWindowChange" }"#);
    let a = h.file("a.txt", "hello\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    // Focus leaving the editor is not a window change.
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "hello\n");
    gpui::VisualTestContext::from_window(h.any, cx).deactivate_window();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xhello\n");
}

#[gpui::test]
fn focus_moving_into_the_find_widget_is_not_a_focus_change(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_user_settings(cx, &h, r#"{ "files.autoSave": "onFocusChange" }"#);
    let a = h.file("a.txt", "hello\n");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    // The find widget is part of the editor (VS Code's editor widget focus tracker).
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    assert!(h.context_true(cx, "findInputFocussed"));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "hello\n");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "hello\n");
    // Leaving the editor from the widget saves.
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "xhello\n");
}

#[test]
fn a_settings_watch_covers_missing_folders_and_symlink_targets() {
    use nv_shell::settings::watch_target;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    // A missing folder: its nearest existing ancestor, waiting for the folder to appear.
    let file = root.join("a/b/settings.json");
    let t = watch_target(&file);
    assert_eq!(t.dirs, vec![root.clone()]);
    assert!(t.paths.contains(&root.join("a")), "{t:?}");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    let t = watch_target(&file);
    assert_eq!(t.dirs, vec![root.join("a/b")]);
    assert_eq!(t.paths, vec![file.clone()]);
    // A symlinked file (a dotfiles repo) is edited at its target: watch both.
    std::fs::create_dir(root.join("dotfiles")).unwrap();
    std::fs::write(root.join("dotfiles/settings.json"), "{}").unwrap();
    std::os::unix::fs::symlink(root.join("dotfiles/settings.json"), &file).unwrap();
    let t = watch_target(&file);
    assert_eq!(t.dirs, vec![root.join("a/b"), root.join("dotfiles")]);
    assert_eq!(
        t.paths,
        vec![file.clone(), root.join("dotfiles/settings.json")]
    );
}

#[gpui::test]
fn the_user_settings_watch_follows_a_folder_created_later(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    let watched = |cx: &mut TestAppContext| cx.update(nv_shell::settings::user_settings_watched);
    assert_eq!(watched(cx), vec![h.dir.clone()]);
    // What the watch runs when `user/` appears: it re-arms on the folder and reads the file.
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "workbench.colorTheme": "Light Modern" }"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(watched(cx), vec![h.dir.join("user")]);
    assert_eq!(theme_name(cx), "Light Modern");
}

#[gpui::test]
fn detect_indentation_guesses_and_other_changes_leave_it_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    let rs = h.file("two.rs", "fn a() {\n  b();\n}\n");
    h.open(cx, &rs);
    let indent = |h: &Harness, cx: &mut TestAppContext| {
        let (_, _, _, tab, spaces) = font(h, cx);
        (tab, spaces)
    };
    // `editor.detectIndentation` (on by default) guesses from the text.
    assert_eq!(indent(&h, cx), (2, true));
    assert!(h.status(cx).contains(&"Spaces: 2".to_string()));
    // An editor's own indentation (Indent Using…) survives changes that leave the
    // indentation settings alone, such as a theme switch (VS Code `_setModelOptionsForModel`).
    h.window
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| v.update_editor(cx, |ed| ed.set_tab_size(3)))
        })
        .unwrap();
    let path = with_user_settings(cx, &h, r#"{ "workbench.colorTheme": "Light Modern" }"#);
    assert_eq!(indent(&h, cx), (3, true));
    // Changing an indentation setting detects again, or with detection off applies it.
    std::fs::write(&path, r#"{ "editor.tabSize": 8 }"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(indent(&h, cx), (2, true));
    std::fs::write(
        &path,
        r#"{ "editor.detectIndentation": false, "editor.tabSize": 8 }"#,
    )
    .unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(indent(&h, cx), (8, true));
}

/// VS Code 1.140.0 `TextModel.resolveOptions`: with `editor.detectIndentation` on the model's
/// `indentSize` is `"tabSize"` (the detected one), whatever number `editor.indentSize` holds.
#[gpui::test]
fn detected_indentation_wins_over_a_numeric_indent_size(cx: &mut TestAppContext) {
    let h = setup(cx);
    let rs = h.file("two.rs", "fn a() {\n  b();\n}\n");
    h.open(cx, &rs);
    let indent_size = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().indent_size()
            })
            .unwrap()
    };
    let path = with_user_settings(cx, &h, r#"{ "editor.indentSize": 4 }"#);
    assert_eq!(
        indent_size(&h, cx),
        2,
        "detected: the file is indented by 2"
    );
    // Detection off: the number applies.
    std::fs::write(
        &path,
        r#"{ "editor.detectIndentation": false, "editor.indentSize": 4 }"#,
    )
    .unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(indent_size(&h, cx), 4);
}

/// A user `settings.json` that cannot be parsed keeps the last good settings and says so in
/// the status bar, until the file is fixed.
#[gpui::test]
fn a_broken_user_settings_file_reports_to_the_status_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = with_user_settings(cx, &h, r#"{ "editor.fontSize": 16 }"#);
    let status = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.status_message()).unwrap()
    };
    assert_eq!(status(&h, cx), None);
    std::fs::write(&path, "{ \"editor.fontSize\": ").unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let message = status(&h, cx).expect("a message");
    assert!(
        message.starts_with("Unable to apply the user settings in '"),
        "{message}"
    );
    // A window opened meanwhile shows it too.
    let second = cx.add_window(nv_shell::Workbench::new);
    let m2 = second.update(cx, |wb, _, _| wb.status_message()).unwrap();
    assert_eq!(m2.as_deref(), Some(message.as_str()));
    std::fs::write(&path, r#"{ "editor.fontSize": 18 }"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert_eq!(status(&h, cx), None);
}

#[gpui::test]
fn editor_style_carries_the_display_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    let shows = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .style()
                    .display
                    .show_folding_controls
            })
            .unwrap()
    };
    assert_eq!(shows(&h, cx), nv_settings::ShowFoldingControls::Mouseover);
    with_user_settings(cx, &h, r#"{ "editor.showFoldingControls": "always" }"#);
    assert_eq!(shows(&h, cx), nv_settings::ShowFoldingControls::Always);
}

#[gpui::test]
fn editor_style_carries_the_wrap_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let rs = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &rs);
    with_user_settings(
        cx,
        &h,
        r#"{ "editor.wordWrap": "bounded", "editor.wordWrapColumn": 100 }"#,
    );
    let (mode, column) = h
        .window
        .update(cx, |wb, _, cx| {
            let style = wb.active_view().unwrap().read(cx).style().clone();
            (style.word_wrap, style.word_wrap_column)
        })
        .unwrap();
    assert_eq!(mode, nv_settings::WordWrap::Bounded);
    assert_eq!(column, 100);
}

// P7C-FWC-M1: the app-level settings are built once per change of the user's file, not per
// frame or keystroke (the Welcome page and the command palette read them while rendering).

#[gpui::test]
fn the_app_settings_are_built_once_per_change_of_the_user_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = with_user_settings(cx, &h, r#"{ "workbench.commandPalette.history": 7 }"#);
    let read = |cx: &mut TestAppContext| cx.update(|cx| nv_shell::settings::app_settings(cx));
    let (a, b) = (read(cx), read(cx));
    assert_eq!(a.workbench.command_palette_history, 7);
    assert!(
        std::sync::Arc::ptr_eq(&a, &b),
        "built again with nothing changed"
    );
    std::fs::write(&path, r#"{ "workbench.commandPalette.history": 9 }"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let c = read(cx);
    assert_eq!(c.workbench.command_palette_history, 9, "the change is seen");
    assert!(std::sync::Arc::ptr_eq(&c, &read(cx)));
}

#[gpui::test]
fn editor_options_follow_the_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = with_user_settings(
        cx,
        &h,
        r#"{
            "editor.comments.insertSpace": false,
            "editor.comments.ignoreEmptyLines": false,
            "editor.dragAndDrop": false,
            "editor.multiCursorLimit": 7,
            "files.trimTrailingWhitespaceInRegexAndStrings": false,
            "[markdown]": {
                "editor.comments.insertSpace": true,
                "editor.multiCursorLimit": 19
            }
        }"#,
    );
    let rs = h.file("a.rs", "fn main() {}\n");
    h.open(cx, &rs);
    let opts = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().options.clone()
            })
            .unwrap()
    };
    let o = opts(cx);
    assert!(!o.comments_insert_space);
    assert!(!o.comments_ignore_empty_lines);
    assert!(!o.drag_and_drop);
    assert_eq!(o.multi_cursor_limit, 7);
    assert!(!o.trim_in_regex_and_strings);

    // `[markdown]` block applies to `a.md` and not `a.rs`.
    let md = h.file("a.md", "# hi\n");
    h.open(cx, &md);
    let md_o = opts(cx);
    assert!(md_o.comments_insert_space);
    assert_eq!(md_o.multi_cursor_limit, 19);

    // Rewriting the user settings file to defaults restores both editors on reload.
    std::fs::write(&path, "{}").unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let md_after = opts(cx);
    assert!(md_after.comments_insert_space);
    assert!(md_after.comments_ignore_empty_lines);
    assert!(md_after.drag_and_drop);
    assert_eq!(md_after.multi_cursor_limit, 10_000);
    assert!(md_after.trim_in_regex_and_strings);

    // `editor.columnSelection: true` applies to open editors; toggling flips only the open editor
    // until the next settings change re-applies the file value.
    std::fs::write(&path, r#"{"editor.columnSelection": true}"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert!(opts(cx).column_selection);

    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("editor.action.toggleColumnSelection", window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!opts(cx).column_selection);

    std::fs::write(
        &path,
        r#"{"editor.columnSelection": true, "editor.fontSize": 13}"#,
    )
    .unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    assert!(opts(cx).column_selection);
}

#[gpui::test]
fn diff_editor_gets_editor_options(cx: &mut TestAppContext) {
    let h = setup(cx);
    support::git::changed_repo(&h, cx);
    with_user_settings(
        cx,
        &h,
        r#"{
            "editor.dragAndDrop": false,
            "editor.multiCursorLimit": 33,
            "editor.comments.insertSpace": false
        }"#,
    );
    let file = h.dir.join("a.txt");
    h.open(cx, &file);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("git.openChange", window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let (orig, modi) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb
                .active_document()
                .unwrap()
                .diff
                .as_ref()
                .expect("diff tab")
                .editor
                .read(cx);
            (
                d.original.read(cx).editor().options.clone(),
                d.modified.read(cx).editor().options.clone(),
            )
        })
        .unwrap();
    assert!(!orig.drag_and_drop && !modi.drag_and_drop);
    assert_eq!(orig.multi_cursor_limit, 33);
    assert_eq!(modi.multi_cursor_limit, 33);
    assert!(!orig.comments_insert_space && !modi.comments_insert_space);
}

#[gpui::test]
fn auto_indent_settings_reach_open_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = with_user_settings(
        cx,
        &h,
        r#"{
            "editor.autoIndent": "keep",
            "editor.autoIndentOnPaste": true,
            "editor.autoIndentOnPasteWithinString": false,
            "editor.trimAutoWhitespace": false
        }"#,
    );
    let file = h.dir.join("a.rs");
    std::fs::write(&file, "fn f() {}").unwrap();
    h.open(cx, &file);
    let opts = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().options.clone()
        })
        .unwrap();
    assert_eq!(opts.auto_indent, nv_editor::AutoIndent::Keep);
    assert!(opts.auto_indent_on_paste);
    assert!(!opts.auto_indent_on_paste_within_string);
    assert!(!opts.trim_auto_whitespace);

    std::fs::write(&path, r#"{"editor.autoIndent": "advanced"}"#).unwrap();
    cx.update(nv_shell::reload_user_settings);
    cx.run_until_parked();
    let opts = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().options.clone()
        })
        .unwrap();
    assert_eq!(opts.auto_indent, nv_editor::AutoIndent::Advanced);
    assert!(!opts.auto_indent_on_paste);
    assert!(opts.auto_indent_on_paste_within_string);
    assert!(opts.trim_auto_whitespace);
}
