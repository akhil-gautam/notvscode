//! The commands that open settings, the writer behind the Settings editor and the read-only
//! Default Settings document.
use crate::support;

use gpui::TestAppContext;
use nv_settings::editor_model::Scope;
use nv_shell::Commands;
use nv_shell::documents::PaneKind;
use nv_shell::settings::{Change, EditError, edit_error_text, edit_settings_file};
use nv_shell::settings_commands::DirtyPolicy;
use serde_json::json;
use std::path::{Path, PathBuf};
use support::{Harness, git, setup};

const TSV: &str = include_str!("../../src/palette_commands.tsv");

/// The registered commands this task adds, and the title the bundle gives each one that the
/// palette fixture has no row for (the editor's own, which VS Code keeps out of the palette).
const COMMANDS: &[(&str, Option<&str>)] = &[
    ("workbench.action.openSettings", Some("Open Settings")),
    ("workbench.action.openSettings2", None),
    ("workbench.action.openSettingsJson", None),
    ("workbench.action.openGlobalSettings", None),
    ("workbench.action.openRawDefaultSettings", None),
    ("workbench.action.openWorkspaceSettings", None),
    ("workbench.action.openWorkspaceSettingsFile", None),
    (
        "workbench.action.configureLanguageBasedSettings",
        Some("Configure Language Specific Settings..."),
    ),
    ("workbench.action.openAccessibilitySettings", None),
    ("settings.action.search", None),
    ("settings.action.clearSearchResults", None),
    (
        "settings.action.focusSettingsList",
        Some("Focus settings list"),
    ),
    ("settings.action.focusTOC", None),
    (
        "settings.action.focusSettingControl",
        Some("Focus Setting Control"),
    ),
    ("settings.action.focusLevelUp", None),
    (
        "settings.action.focusSettingsFromSearch",
        Some("Focus First Setting from Search"),
    ),
    (
        "settings.action.focusSettingsFromSearchOnEnter",
        Some("Focus First Setting from Search"),
    ),
    (
        "settings.action.focusSearchFromSettings",
        Some("Focus Settings Search from Settings"),
    ),
    (
        "settings.action.focusSettingsFile",
        Some("Focus settings file"),
    ),
    ("settings.action.showContextMenu", None),
    (
        "settings.action.showPreviousSearch",
        Some("Show Previous Search in Settings"),
    ),
    ("settings.action.suggestFilters", Some("Filter Settings")),
];

/// Not registered, each for a reason the brief gives.
const NOT_REGISTERED: &[&str] = &[
    "workbench.action.openApplicationSettingsJson",
    "workbench.action.openFolderSettings",
    "workbench.action.openFolderSettingsFile",
    "workbench.action.openRemoteSettings",
    "settings.action.showAIResults",
    "settings.action.toggleAiSearch",
];

fn fixture(id: &str) -> Option<(String, String)> {
    TSV.lines().find_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        (f.len() == 6 && f[0] == id).then(|| (f[1].to_string(), f[2].to_string()))
    })
}

fn user_settings(cx: &mut TestAppContext, h: &Harness, text: &str) -> PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// (pane kind, virtual name, path) of the active document.
fn active(
    h: &Harness,
    cx: &mut TestAppContext,
) -> (Option<PaneKind>, Option<String>, Option<PathBuf>) {
    h.window
        .update(cx, |wb, _, _| {
            let d = wb.active_document().expect("an active document");
            (
                d.pane.as_ref().map(|p| p.kind.clone()),
                d.virtual_name.clone(),
                d.path.clone(),
            )
        })
        .unwrap()
}

fn editor_state(h: &Harness, cx: &mut TestAppContext) -> Option<(Scope, String)> {
    h.window
        .update(cx, |wb, _, cx| wb.settings_editor_state(cx))
        .unwrap()
}

#[gpui::test]
fn every_command_is_registered_with_its_palette_title(cx: &mut TestAppContext) {
    let _h = setup(cx);
    cx.update(|cx| {
        let reg = &cx.global::<Commands>().0;
        for (id, title) in COMMANDS {
            let entry = reg
                .get(id)
                .unwrap_or_else(|| panic!("{id} is not registered"));
            match fixture(id) {
                Some((category, row_title)) => {
                    assert_eq!(entry.meta.title, row_title, "{id}");
                    assert_eq!(entry.meta.category.unwrap_or(""), category, "{id}");
                }
                None => {
                    let want = title.unwrap_or_else(|| panic!("{id} needs a bundle title"));
                    assert_eq!(entry.meta.title, want, "{id}");
                }
            }
        }
        for id in NOT_REGISTERED {
            assert!(!reg.contains(id), "{id} must stay unregistered");
        }
    });
    // The titles the brief names, as the fixture spells them (the tsv wins).
    assert_eq!(
        fixture("workbench.action.openSettingsJson").unwrap().1,
        "Open User Settings (JSON)"
    );
    assert_eq!(
        fixture("workbench.action.openSettings2").unwrap().1,
        "Open Settings (UI)"
    );
}

#[gpui::test]
fn open_settings_opens_the_editor_unless_the_setting_says_json(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{\n}");
    run(&h, cx, "workbench.action.openSettings");
    assert_eq!(active(&h, cx).0, Some(PaneKind::Settings));
    assert_eq!(editor_state(&h, cx), Some((Scope::User, String::new())));
    assert!(h.context_true(cx, "inSettingsEditor"));
    // The tab is one tab: opening again focuses it.
    run(&h, cx, "workbench.action.openSettings2");
    assert_eq!(h.tabs(cx), 1);

    std::fs::write(&path, "{\"workbench.settings.editor\": \"json\"}").unwrap();
    cx.update(nv_shell::settings::reload_user_settings);
    cx.run_until_parked();
    run(&h, cx, "workbench.action.openSettings");
    let (pane, _, opened) = active(&h, cx);
    assert_eq!(pane, None);
    assert_eq!(opened.as_deref(), Some(path.as_path()));
    assert!(!h.context_true(cx, "inSettingsEditor"));
    // The explicit commands ignore the setting.
    run(&h, cx, "workbench.action.openSettings2");
    assert_eq!(active(&h, cx).0, Some(PaneKind::Settings));
    run(&h, cx, "workbench.action.openSettingsJson");
    assert_eq!(active(&h, cx).2.as_deref(), Some(path.as_path()));
}

#[gpui::test]
fn the_user_and_workspace_commands_choose_the_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}");
    git::open_folder(&h, cx, &h.dir.clone());
    run(&h, cx, "workbench.action.openWorkspaceSettings");
    assert_eq!(
        editor_state(&h, cx),
        Some((Scope::Workspace, String::new()))
    );
    run(&h, cx, "workbench.action.openGlobalSettings");
    assert_eq!(editor_state(&h, cx), Some((Scope::User, String::new())));
    run(&h, cx, "workbench.action.openAccessibilitySettings");
    assert_eq!(
        editor_state(&h, cx),
        Some((Scope::User, "@tag:accessibility".to_string()))
    );
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn open_workspace_settings_is_unavailable_without_a_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}");
    let gated = |id: &str| {
        nv_shell::palette_commands::when_of(id).is_some_and(|w| w.contains("workbenchState"))
    };
    assert!(gated("workbench.action.openWorkspaceSettings"));
    assert!(gated("workbench.action.openWorkspaceSettingsFile"));
    assert!(!h.context_true(cx, "workspaceFolderCount"));
    run(&h, cx, "workbench.action.openWorkspaceSettings");
    run(&h, cx, "workbench.action.openWorkspaceSettingsFile");
    assert_eq!(h.tabs(cx), 0, "nothing opens without a folder");
    assert!(!h.dir.join(".vscode").exists());
    git::open_folder(&h, cx, &h.dir.clone());
    assert!(h.context_true(cx, "workspaceFolderCount"));
    run(&h, cx, "workbench.action.openWorkspaceSettings");
    assert_eq!(active(&h, cx).0, Some(PaneKind::Settings));
}

#[gpui::test]
fn open_workspace_settings_file_creates_the_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}");
    git::open_folder(&h, cx, &h.dir.clone());
    let file = nv_settings::workspace_settings_path(&h.dir);
    assert!(!file.exists());
    run(&h, cx, "workbench.action.openWorkspaceSettingsFile");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\n}");
    assert_eq!(active(&h, cx).2.as_deref(), Some(file.as_path()));
    // An existing file is left as it is.
    std::fs::write(&file, "{\"editor.tabSize\": 3}\n").unwrap();
    run(&h, cx, "workbench.action.openWorkspaceSettingsFile");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\"editor.tabSize\": 3}\n"
    );
}

#[gpui::test]
fn configure_language_based_settings_adds_the_empty_block_and_places_the_cursor(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{\n  // mine\n  \"editor.tabSize\": 2\n}\n");
    run(&h, cx, "workbench.action.configureLanguageBasedSettings");
    // The picker: names with the id in parentheses (nls 21412), placeholder nls 21413.
    let (placeholder, labels) = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb
                .quick
                .as_ref()
                .expect("the picker is open")
                .picker
                .read(cx);
            (
                p.placeholder(cx).to_string(),
                p.items()
                    .iter()
                    .map(|i| (i.label.clone(), i.description.clone()))
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap();
    assert_eq!(placeholder, "Select Language");
    assert!(
        labels.contains(&("Rust".to_string(), Some("(rust)".to_string()))),
        "{labels:?}"
    );
    cx.simulate_input(h.any, "rust");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    let (_, _, opened) = active(&h, cx);
    assert_eq!(opened.as_deref(), Some(path.as_path()));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("// mine") && text.contains("\"editor.tabSize\": 2"),
        "{text}"
    );
    assert!(text.contains("\"[rust]\": {"), "{text}");
    // The cursor is inside the braces of the new block.
    let (shown, cursor) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let e = v.read(cx).editor();
            (e.text(), e.selections().primary().head)
        })
        .unwrap();
    assert_eq!(shown, text);
    let open = text.find("\"[rust]\": {").unwrap() + "\"[rust]\": {".len();
    let close = open + text[open..].find('}').unwrap();
    assert!(
        (open..=close).contains(&cursor),
        "cursor {cursor} not within {open}..={close} of {text:?}"
    );
    // A second pick of the same language adds nothing.
    run(&h, cx, "workbench.action.configureLanguageBasedSettings");
    cx.simulate_input(h.any, "rust");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path)
            .unwrap()
            .matches("[rust]")
            .count(),
        1
    );
}

#[gpui::test]
fn open_default_settings_is_read_only_and_lists_descriptions_as_comments(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}");
    run(&h, cx, "workbench.action.openRawDefaultSettings");
    let (pane, name, path) = active(&h, cx);
    assert_eq!(
        (pane, name.as_deref(), path),
        (None, Some("Default Settings"), None)
    );
    let text = h.text(cx);
    assert!(
        text.starts_with("{\n") && text.trim_end().ends_with('}'),
        "{}",
        &text[..40.min(text.len())]
    );
    let spec = nv_settings::schema::get("editor.tabSize").unwrap();
    let first = spec.description.lines().next().unwrap();
    assert!(
        text.contains(&format!("// {first}")),
        "the description is a comment"
    );
    assert!(text.contains("\"editor.tabSize\": 4,"));
    assert!(text.contains("// Editor") || text.contains("// Text Editor"));
    // Every implemented setting is listed, and only those.
    for s in nv_settings::schema::implemented() {
        assert!(text.contains(&format!("\"{}\":", s.key)), "{}", s.key);
    }
    let unimplemented = nv_settings::schema::all()
        .iter()
        .find(|s| !s.implemented)
        .unwrap();
    assert!(!text.contains(&format!("\"{}\":", unimplemented.key)));
    // The text parses as JSONC.
    nv_settings::Layer::parse(&text).expect("the default settings document is JSONC");
    // Read-only, never dirty, no tab to save.
    let (read_only, dirty) = h
        .window
        .update(cx, |wb, _, cx| {
            (
                wb.active_view()
                    .unwrap()
                    .read(cx)
                    .editor()
                    .options
                    .read_only,
                wb.active_document().unwrap().is_dirty(cx),
            )
        })
        .unwrap();
    assert!(read_only && !dirty);
    cx.simulate_input(h.any, "x");
    assert_eq!(h.text(cx), text, "typing changes nothing");
    // Open again: the same tab.
    run(&h, cx, "workbench.action.openRawDefaultSettings");
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn trust_configure_opens_the_editor_with_the_workspace_trust_tag(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{\n}");
    run(&h, cx, "workbench.trust.configure");
    assert_eq!(active(&h, cx).0, Some(PaneKind::Settings));
    assert_eq!(
        editor_state(&h, cx),
        Some((Scope::User, "@tag:workspaceTrust".to_string()))
    );
}

fn tmp_file(h: &Harness, name: &str, text: &str) -> PathBuf {
    h.file(name, text)
}

#[gpui::test]
fn edit_settings_file_preserves_comments_and_formatting(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text = "{\n  // keep me\n  \"editor.tabSize\": 2, // trailing\n\n  /* block */\n  \"files.autoSave\": \"off\"\n}\n";
    let path = tmp_file(&h, "settings.json", text);
    let changed = edit_settings_file(&path, &Change::Set("editor.tabSize".into(), json!(8)));
    assert_eq!(changed, Ok(true));
    let after = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        after,
        text.replace("\"editor.tabSize\": 2,", "\"editor.tabSize\": 8,")
    );
    // Writing the same value again changes nothing.
    assert_eq!(
        edit_settings_file(&path, &Change::Set("editor.tabSize".into(), json!(8))),
        Ok(false)
    );
    // A new key lands at the end, indented like the others.
    assert_eq!(
        edit_settings_file(&path, &Change::Set("editor.fontSize".into(), json!(15))),
        Ok(true)
    );
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("// keep me") && after.contains("/* block */"));
    assert!(after.contains("\"editor.fontSize\": 15"));
    nv_settings::Layer::parse(&after).unwrap();
    // A missing file is created.
    let fresh = h.dir.join("new").join("settings.json");
    assert_eq!(
        edit_settings_file(&fresh, &Change::Set("a.b".into(), json!("x"))),
        Ok(true)
    );
    assert!(
        std::fs::read_to_string(&fresh)
            .unwrap()
            .contains("\"a.b\": \"x\"")
    );
}

#[gpui::test]
fn edit_settings_file_removes_a_key_and_its_comma(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = tmp_file(
        &h,
        "settings.json",
        "{\n  \"a.one\": 1,\n  \"a.two\": 2, // two\n  \"a.three\": 3\n}\n",
    );
    for key in ["a.two", "a.three", "a.one"] {
        assert_eq!(
            edit_settings_file(&path, &Change::Remove(key.into())),
            Ok(true)
        );
        let after = std::fs::read_to_string(&path).unwrap();
        nv_settings::Layer::parse(&after).unwrap_or_else(|e| panic!("{key}: {e}\n{after}"));
        assert!(!after.contains(key), "{after}");
    }
    assert_eq!(
        edit_settings_file(&path, &Change::Remove("a.one".into())),
        Ok(false),
        "removing an absent key changes nothing"
    );
    let missing = h.dir.join("none.json");
    assert_eq!(
        edit_settings_file(&missing, &Change::Remove("x".into())),
        Ok(false)
    );
    assert!(!missing.exists());
}

#[gpui::test]
fn an_invalid_settings_file_is_not_edited_and_reports_nls_26082(cx: &mut TestAppContext) {
    let h = setup(cx);
    let broken = "[1, 2";
    let path = tmp_file(&h, "settings.json", broken);
    let err = edit_settings_file(&path, &Change::Set("a".into(), json!(1))).unwrap_err();
    assert_eq!(err, EditError::NotAnObject);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    assert_eq!(
        edit_error_text(&err, false),
        "Unable to write into user settings. Please open the user settings to correct errors/warnings in it and try again."
    );
    // Workspace flavour: nls 26084.
    assert_eq!(
        edit_error_text(&err, true),
        "Unable to write into workspace settings. Please open the workspace settings to correct errors/warnings in the file and try again."
    );
    assert_eq!(
        edit_settings_file(&path, &Change::Remove("a".into())).unwrap_err(),
        EditError::NotAnObject
    );
}

/// VS Code refuses any parse error (`hasParseErrors`, error 11, nls 26082), not only a broken
/// structure; trailing commas, comments and empty content are fine.
#[gpui::test]
fn a_settings_file_with_a_syntax_error_is_not_edited(cx: &mut TestAppContext) {
    let h = setup(cx);
    for broken in [
        "{\n  \"a\": 1\n  \"b\": 2\n}\n",
        "{\n  \"a\": 1\n} trailing\n",
        "{\n  \"a\": tru\n}\n",
        "{\n  \"a\": 1\n}\n{}\n",
    ] {
        let path = tmp_file(&h, "settings.json", broken);
        for change in [
            Change::Set("b".into(), json!(1)),
            Change::Remove("a".into()),
        ] {
            assert_eq!(
                edit_settings_file(&path, &change),
                Err(EditError::NotAnObject),
                "{broken}"
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        }
    }
    // A `/*` never closed is a scanner error (WB 3773420, 3777487), not an empty file.
    for broken in [
        "/* open",
        "{\"a\":1} /* open",
        "// x\n/* open",
        "/* unterminated\n{\"a\": 1}\n",
    ] {
        let path = tmp_file(&h, "settings.json", broken);
        for change in [
            Change::Set("b".into(), json!(1)),
            Change::Remove("a".into()),
        ] {
            assert_eq!(
                edit_settings_file(&path, &change),
                Err(EditError::NotAnObject),
                "{broken}"
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        }
    }
    // Empty content is edited; the comments stay, after the new object (WB 4925694: with no
    // root the object is inserted at offset 0).
    let obj = "{\n    \"b\": 2\n}";
    for (fine, expected) in [
        ("", obj.to_string()),
        // The formatted line loses its trailing blanks; the line break stays.
        ("  \n", format!("{obj}\n")),
        ("// only a comment\n", format!("{obj} // only a comment\n")),
        ("/* block */\n", format!("{obj} /* block */\n")),
        ("\u{feff}", format!("\u{feff}{obj}")),
        ("\u{feff}// c\n", format!("\u{feff}{obj} // c\n")),
        (
            "{\n  // c\n  \"a\": 1,\n}\n",
            "{\n  // c\n  \"a\": 1,\n  \"b\": 2,\n}\n".to_string(),
        ),
    ] {
        let path = tmp_file(&h, "settings.json", fine);
        assert_eq!(
            edit_settings_file(&path, &Change::Set("b".into(), json!(2))),
            Ok(true),
            "{fine:?}"
        );
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after, expected, "{fine:?}");
        assert!(nv_settings::Layer::parse_value(&after).is_ok_and(|v| v["b"] == 2));
    }
}

#[gpui::test]
fn a_dirty_settings_document_is_not_written_under_and_reports_nls_26076(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{\n}\n");
    h.open(cx, &path);
    cx.simulate_input(h.any, "// unsaved\n");
    assert!(h.edited(cx));
    let result = h
        .window
        .update(cx, |wb, window, cx| {
            wb.write_setting(
                Scope::User,
                &Change::Set("editor.tabSize".into(), json!(2)),
                DirtyPolicy::Refuse,
                window,
                cx,
            )
        })
        .unwrap();
    assert_eq!(
        result.unwrap_err(),
        "Unable to write into user settings because the file has unsaved changes. Please save the user settings file first and then try again."
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\n}\n",
        "nothing was written"
    );
    // Saved, the write goes through.
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.write_setting(
                Scope::User,
                &Change::Set("editor.tabSize".into(), json!(2)),
                DirtyPolicy::Refuse,
                window,
                cx,
            )
        })
        .unwrap()
        .unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"editor.tabSize\": 2")
    );
}

#[gpui::test]
fn application_scope_keys_are_refused_in_the_workspace_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    git::open_folder(&h, cx, &h.dir.clone());
    let ws = nv_settings::workspace_settings_path(&h.dir);
    let change = Change::Set("security.workspace.trust.enabled".into(), json!(false));
    let err = edit_settings_file(&ws, &change).unwrap_err();
    assert_eq!(
        err,
        EditError::ApplicationScopeInWorkspace("security.workspace.trust.enabled".into())
    );
    assert_eq!(
        edit_error_text(&err, true),
        "Unable to write security.workspace.trust.enabled to Workspace Settings. This setting can be written only into User settings."
    );
    assert!(!ws.exists(), "nothing was created");
    // The same key is fine in the user file, and an unrestricted key in the workspace file.
    let user = h.dir.join("u").join("settings.json");
    assert_eq!(edit_settings_file(&user, &change), Ok(true));
    assert_eq!(
        edit_settings_file(&ws, &Change::Set("editor.tabSize".into(), json!(3))),
        Ok(true)
    );
    // Through the workbench the same refusal comes back as the text.
    let r = h
        .window
        .update(cx, |wb, window, cx| {
            wb.write_setting(Scope::Workspace, &change, DirtyPolicy::Refuse, window, cx)
        })
        .unwrap();
    assert!(
        r.unwrap_err()
            .ends_with("can be written only into User settings.")
    );
    let _ = Path::new("");
}

/// B-3: a write whose settings.json is dirty in another window has that window save it
/// first; a busy app delays the save, it does not drop the change.
#[gpui::test]
fn a_save_in_another_window_that_finds_the_app_busy_still_writes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{\n}\n");
    let other = cx
        .update(|cx| nv_shell::window::open_new_window(cx, None))
        .unwrap();
    cx.run_until_parked();
    let p = path.clone();
    other
        .update(cx, |wb, window, cx| wb.open_path(p, window, cx))
        .unwrap();
    cx.run_until_parked();
    other
        .update(cx, |wb, _, cx| {
            let view = wb.active_view().unwrap();
            view.update(cx, |v, cx| {
                v.update_editor(cx, |ed| {
                    ed.apply_edits(&[nv_text::TextEdit {
                        range: 0..0,
                        new_text: "// unsaved\n".into(),
                    }])
                    .unwrap()
                })
            });
        })
        .unwrap();
    cx.run_until_parked();
    // The write's task asks the other window to save while the app is busy.
    h.window
        .update(cx, |wb, window, cx| {
            wb.write_setting(
                Scope::User,
                &Change::Set("editor.tabSize".into(), json!(2)),
                DirtyPolicy::Save,
                window,
                cx,
            )
            .unwrap();
            cx.background_executor().run_until_parked();
        })
        .unwrap();
    crate::busy_app::next_frame(cx);
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(
        after.starts_with("// unsaved\n") && after.contains("\"editor.tabSize\": 2"),
        "{after}"
    );
}
