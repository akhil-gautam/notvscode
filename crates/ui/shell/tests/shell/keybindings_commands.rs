//! The commands that open the keybindings, the edits of `keybindings.json` behind the Keyboard
//! Shortcuts editor, and the keymap reload that follows an edit.
use crate::support;

use gpui::TestAppContext;
use nv_keymap::editor_model::{EditorModel, Show, Sort};
use nv_shell::Commands;
use nv_shell::keybindings_commands::{KeybindingEdit, default_keybindings_text, strings};
use std::path::PathBuf;
use support::{Harness, setup};

const TSV: &str = include_str!("../../src/palette_commands.tsv");

/// The registered commands, and the bundle's title for the ones the palette fixture has no row
/// for (the editor's own, which VS Code keeps out of the palette).
const COMMANDS: &[(&str, Option<&str>)] = &[
    ("workbench.action.openGlobalKeybindings", None),
    ("workbench.action.openGlobalKeybindingsFile", None),
    ("workbench.action.openDefaultKeybindingsFile", None),
    (
        "keybindings.editor.addKeybinding",
        Some("Add Keybinding..."),
    ),
    (
        "keybindings.editor.defineKeybinding",
        Some("Change Keybinding..."),
    ),
    (
        "keybindings.editor.removeKeybinding",
        Some("Remove Keybinding"),
    ),
    (
        "keybindings.editor.resetKeybinding",
        Some("Reset Keybinding"),
    ),
    ("keybindings.editor.copyKeybindingEntry", Some("Copy")),
    (
        "keybindings.editor.copyCommandKeybindingEntry",
        Some("Copy Command ID"),
    ),
    (
        "keybindings.editor.copyCommandTitle",
        Some("Copy Command Title"),
    ),
    (
        "keybindings.editor.showConflicts",
        Some("Show Same Keybindings"),
    ),
    (
        "keybindings.editor.showDefaultKeybindings",
        Some("Show System Keybindings"),
    ),
    (
        "keybindings.editor.showUserKeybindings",
        Some("Show User Keybindings"),
    ),
    (
        "keybindings.editor.toggleSortByPrecedence",
        Some("Sort by Precedence (Highest first)"),
    ),
    ("keybindings.editor.recordSearchKeys", Some("Record Keys")),
    ("keybindings.editor.searchKeybindings", None),
    (
        "keybindings.editor.clearSearchResults",
        Some("Clear Search Results"),
    ),
    (
        "keybindings.editor.focusKeybindings",
        Some("Focus Keybindings"),
    ),
    (
        "keybindings.editor.defineWhenExpression",
        Some("Change When Expression"),
    ),
    (
        "keybindings.editor.acceptWhenExpression",
        Some("Accept When Expression"),
    ),
    (
        "keybindings.editor.rejectWhenExpression",
        Some("Reject When Expression"),
    ),
    ("keybindings.editor.clearSearchHistory", None),
];

fn fixture(id: &str) -> Option<(String, String)> {
    TSV.lines().find_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        (f.len() == 6 && f[0] == id).then(|| (f[1].to_string(), f[2].to_string()))
    })
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The user's keybindings file in the harness directory, loaded.
fn keybindings(h: &Harness, cx: &mut TestAppContext, text: Option<&str>) -> PathBuf {
    let path = h.dir.join("user").join("keybindings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    if let Some(text) = text {
        std::fs::write(&path, text).unwrap();
    }
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_keybindings(cx, &p));
    path
}

fn edit(h: &Harness, cx: &mut TestAppContext, edit: KeybindingEdit) -> Result<(), String> {
    h.window
        .update(cx, |wb, window, cx| wb.edit_keybindings(edit, window, cx))
        .unwrap()
}

fn model(h: &Harness, cx: &mut TestAppContext) -> EditorModel {
    h.window
        .update(cx, |wb, _, cx| wb.keybindings_model(cx))
        .unwrap()
}

#[gpui::test]
fn the_commands_are_registered_with_their_palette_titles(cx: &mut TestAppContext) {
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
                // VS Code registers these as bare commands: no title of the bundle's to compare.
                None => {
                    if let Some(want) = title {
                        assert_eq!(entry.meta.title, *want, "{id}");
                    }
                }
            }
        }
        assert!(
            !reg.contains("keybindings.editor.showExtensionKeybindings"),
            "extensions do not exist here"
        );
    });
    assert_eq!(
        fixture("workbench.action.openGlobalKeybindings").unwrap(),
        (
            "Preferences".to_string(),
            "Open Keyboard Shortcuts".to_string()
        )
    );
}

#[gpui::test]
fn open_keybindings_file_creates_it_with_the_header_comment_and_an_empty_array(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = keybindings(&h, cx, None);
    assert!(!path.exists());
    run(&h, cx, "workbench.action.openGlobalKeybindingsFile");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "// Place your key bindings in this file to override the defaults\n[\n]"
    );
    let opened = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document().and_then(|d| d.path.clone())
        })
        .unwrap();
    assert_eq!(opened.as_deref(), Some(path.as_path()));
    // An existing file is left as it is.
    std::fs::write(&path, "[ ]").unwrap();
    run(&h, cx, "workbench.action.openGlobalKeybindingsFile");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[ ]");
}

#[gpui::test]
fn open_default_keybindings_is_read_only_jsonc(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, None);
    run(&h, cx, "workbench.action.openDefaultKeybindingsFile");
    let (name, path, read_only, text) = h
        .window
        .update(cx, |wb, _, cx| {
            let d = wb.active_document().unwrap();
            let view = wb.active_view().unwrap().read(cx);
            (
                d.virtual_name.clone(),
                d.path.clone(),
                view.editor().options.read_only,
                view.editor().text(),
            )
        })
        .unwrap();
    assert_eq!(name.as_deref(), Some("Default Keybindings"));
    assert_eq!(path, None);
    assert!(read_only);
    assert!(text.contains("workbench.action.showCommands"));
    // Opening it again shows the same tab.
    run(&h, cx, "workbench.action.openDefaultKeybindingsFile");
    assert_eq!(h.tabs(cx), 1);
}

#[test]
fn the_default_keybindings_text_lists_every_default_rule() {
    let text = default_keybindings_text();
    let json = nv_jsonc::strip_comments(&text);
    let listed: Vec<serde_json::Value> = serde_json::from_str(&json).expect("it is JSONC");
    let want: Vec<serde_json::Value> = serde_json::from_str(&nv_jsonc::strip_comments(
        nv_keymap::Keymap::default_macos_json(),
    ))
    .unwrap();
    assert_eq!(listed, want);
    assert!(listed.len() > 1000);
}

#[gpui::test]
fn after_an_edit_the_user_keymap_reloads_and_the_new_binding_works(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, Some("// mine\n[\n]"));
    edit(
        &h,
        cx,
        KeybindingEdit::Add {
            key: "cmd+shift+9".into(),
            command: "workbench.action.togglePanel".into(),
            when: None,
        },
    )
    .unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.starts_with("// mine\n[\n    {"), "{written}");
    assert!(written.contains("\"key\": \"cmd+shift+9\""), "{written}");
    assert_eq!(
        h.status_message(cx),
        None,
        "the file loads without a skip message"
    );
    let before = h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-shift-9");
    let after = h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap();
    assert_ne!(before, after, "the new binding runs the command");
    // A second edit replaces the user layer; the old binding does not linger.
    let m = model(&h, cx);
    let row = m
        .rows("cmd+shift+9", Sort::Alphabetical, Show::UserOnly)
        .remove(0);
    edit(
        &h,
        cx,
        KeybindingEdit::Edit {
            row,
            key: "cmd+shift+8".into(),
            when: None,
        },
    )
    .unwrap();
    let was = after;
    cx.simulate_keystrokes(h.any, "cmd-shift-9");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap(),
        was,
        "the old key does nothing now"
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-8");
    assert_ne!(
        h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap(),
        was
    );
}

#[gpui::test]
fn removing_a_default_binding_unbinds_it_and_resetting_brings_it_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = keybindings(&h, cx, Some("[\n]"));
    let m = model(&h, cx);
    let row = m
        .rows(
            "workbench.action.togglePanel",
            Sort::Alphabetical,
            Show::DefaultOnly,
        )
        .into_iter()
        .find(|r| r.key.as_deref() == Some("cmd+j"))
        .expect("cmd+j toggles the panel by default");
    edit(&h, cx, KeybindingEdit::Remove(row.clone())).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"command\": \"-workbench.action.togglePanel\"")
    );
    let before = h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-j");
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap(),
        before
    );
    // The row now shows unassigned; Reset (on that row) deletes the minus entry.
    let m = model(&h, cx);
    let unassigned = m
        .rows(
            "workbench.action.togglePanel",
            Sort::Alphabetical,
            Show::All,
        )
        .into_iter()
        .find(|r| r.key.is_none())
        .expect("an unassigned row");
    edit(&h, cx, KeybindingEdit::Reset(unassigned)).unwrap();
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("-workbench")
    );
    cx.simulate_keystrokes(h.any, "cmd-j");
    assert_ne!(
        h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap(),
        before
    );
}

#[gpui::test]
fn the_refusals_are_the_bundles(cx: &mut TestAppContext) {
    let h = setup(cx);
    let add = || KeybindingEdit::Add {
        key: "cmd+9".into(),
        command: "workbench.action.togglePanel".into(),
        when: None,
    };
    // Not an array.
    let path = keybindings(&h, cx, Some("{ \"a\": 1 }"));
    assert_eq!(edit(&h, cx, add()), Err(strings::NOT_AN_ARRAY.to_string()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ \"a\": 1 }");
    // A syntax error.
    std::fs::write(&path, "[ { \"key\": ").unwrap();
    assert_eq!(edit(&h, cx, add()), Err(strings::INVALID.to_string()));
    // Unsaved changes in the open file.
    std::fs::write(&path, "[\n]").unwrap();
    h.open(cx, &path);
    cx.simulate_input(h.any, "x");
    assert_eq!(edit(&h, cx, add()), Err(strings::DIRTY.to_string()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\n]");
    assert_eq!(
        strings::DIRTY,
        "Unable to write because the keybindings configuration file has unsaved changes. Please save it first and then try again."
    );
}

/// Any syntax error refuses the write (the settings writer's gate, `hasParseErrors`), not only
/// the ones the array scanner trips over: a missing comma between elements or properties, a
/// stray token. The file's bytes stay and the user gets nls 25527's text.
#[gpui::test]
fn a_syntax_error_anywhere_in_the_file_refuses_the_write_and_says_so(cx: &mut TestAppContext) {
    let h = setup(cx);
    let add = || KeybindingEdit::Add {
        key: "cmd+9".into(),
        command: "workbench.action.togglePanel".into(),
        when: None,
    };
    let path = keybindings(&h, cx, Some("[\n]"));
    for broken in [
        "[\n    { \"key\": \"a\", \"command\": \"x\" }\n    { \"key\": \"b\", \"command\": \"y\" }\n]",
        "[\n    { \"key\": \"a\" \"command\": \"x\" }\n]",
        "[\n    { \"key\": \"a\", \"command\": \"x\" } oops\n]",
        "[\n    { \"key\": \"a\", \"command\": \"x\" }\n] ]",
    ] {
        std::fs::write(&path, broken).unwrap();
        assert_eq!(
            edit(&h, cx, add()),
            Err(strings::INVALID.to_string()),
            "{broken}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    }
    // Comments and a trailing comma are fine, and so is an empty file.
    for fine in [
        "// c\n[\n    { \"key\": \"a\", \"command\": \"x\" },\n]",
        "",
    ] {
        std::fs::write(&path, fine).unwrap();
        assert!(edit(&h, cx, add()).is_ok(), "{fine:?}");
    }
    assert_eq!(
        strings::INVALID,
        "Unable to write to the keybindings configuration file. Please open it to correct errors/warnings in the file and try again."
    );
}

/// From the Keyboard Shortcuts editor the refusal reaches the user as a notification.
#[gpui::test]
fn the_editor_shows_the_refusal_as_a_notification(cx: &mut TestAppContext) {
    let h = setup(cx);
    let broken = "[\n    { \"key\": \"a\", \"command\": \"x\" }\n    { \"key\": \"b\", \"command\": \"y\" }\n]";
    let path = keybindings(&h, cx, Some(broken));
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_keybinding_effect(
                (
                    KeybindingEdit::Add {
                        key: "cmd+9".into(),
                        command: "workbench.action.togglePanel".into(),
                        when: None,
                    },
                    None,
                ),
                window,
                cx,
            )
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    let texts = h
        .window
        .update(cx, |wb, _, _| {
            wb.notifications()
                .items()
                .iter()
                .map(|n| n.text().to_string())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert!(texts.contains(&strings::INVALID.to_string()), "{texts:?}");
}

#[gpui::test]
fn copy_entry_writes_the_two_space_json(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, Some("[\n]"));
    let m = model(&h, cx);
    let row = m
        .rows(
            "editor.action.commentLine",
            Sort::Alphabetical,
            Show::DefaultOnly,
        )
        .remove(0);
    h.window
        .update(cx, |wb, _, cx| wb.copy_keybinding_entry(&row, cx))
        .unwrap();
    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert_eq!(
        text,
        "{\n  \"key\": \"cmd+/\",\n  \"command\": \"editor.action.commentLine\",\n  \"when\": \"editorTextFocus && !editorReadonly\"\n}"
    );
    // Without a keybinding the entry has no key.
    let m = model(&h, cx);
    let unbound = m
        .rows("", Sort::Alphabetical, Show::All)
        .into_iter()
        .find(|r| r.key.is_none())
        .unwrap();
    h.window
        .update(cx, |wb, _, cx| wb.copy_keybinding_entry(&unbound, cx))
        .unwrap();
    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(text.contains("\"command\""), "{text}");
    assert!(!text.contains("\"key\""), "{text}");
}

#[gpui::test]
fn the_catalog_lists_the_fixture_and_registered_commands(cx: &mut TestAppContext) {
    let h = setup(cx);
    keybindings(&h, cx, Some("[\n]"));
    let m = model(&h, cx);
    let rows = m.rows("", Sort::Alphabetical, Show::All);
    // Palette titles, `Category: Title`.
    let row = rows
        .iter()
        .find(|r| r.command == "workbench.action.togglePanel")
        .unwrap();
    assert_eq!(row.label(), "View: Toggle Panel Visibility");
    // A command with no keybinding is listed ("No keybinding assigned").
    assert!(
        rows.iter()
            .any(|r| r.command == "workbench.action.files.newUntitledFile" || r.key.is_none())
    );
    assert!(rows.len() > 1500, "{}", rows.len());
}

/// C4 R2-2: a keybindings.json that cannot be read for a moment (permission denied) clears the
/// user layer, and the same text readable again loads it again: the failed read records "no
/// text", so the unchanged contents are not mistaken for what is loaded.
#[gpui::test]
fn a_transient_read_error_does_not_leave_the_user_keybindings_unloaded(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let text = r#"[{ "key": "cmd+k cmd+9", "command": "workbench.action.togglePanel" }]"#;
    let path = keybindings(&h, cx, Some(text));
    // The keymap's bindings of the command: the default's and, while loaded, the user's.
    let users = |_: &Harness, cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.global::<nv_shell::KeymapGlobal>()
                .keymap
                .bindings_for("workbench.action.togglePanel")
                .iter()
                .filter(|k| k.as_str() == "cmd+k cmd+9")
                .count()
        })
    };
    assert_eq!(users(&h, cx), 1);
    let mode = |m: u32| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(m));
    mode(0o000).unwrap();
    cx.update(nv_shell::user::simulate_keybindings_file_change);
    cx.run_until_parked();
    mode(0o644).unwrap();
    assert_eq!(users(&h, cx), 0, "unreadable: the user layer is cleared");
    cx.update(nv_shell::user::simulate_keybindings_file_change);
    cx.run_until_parked();
    assert_eq!(users(&h, cx), 1, "readable again: loaded again");
}
