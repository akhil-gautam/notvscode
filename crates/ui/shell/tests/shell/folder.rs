//! Open Folder: the workspace root in the title and command center, the folder's
//! `.vscode/settings.json`, Close Folder, Open Recent and what storage remembers.
use crate::support;

use gpui::TestAppContext;
use support::{Harness, setup};

fn open_folder(h: &Harness, cx: &mut TestAppContext, dir: &std::path::Path) {
    let dir = dir.to_path_buf();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn quick_rows(
    h: &Harness,
    cx: &mut TestAppContext,
) -> Vec<(String, Option<String>, Option<String>)> {
    h.window
        .update(cx, |wb, _, cx| {
            wb.quick
                .as_ref()
                .map(|q| {
                    q.picker
                        .read(cx)
                        .items()
                        .iter()
                        .map(|i| (i.label.clone(), i.description.clone(), i.separator.clone()))
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

#[gpui::test]
fn the_folder_names_the_window_and_command_center(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir(&ws).unwrap();
    std::fs::write(ws.join("main.rs"), "fn main() {}\n").unwrap();
    open_folder(&h, cx, &ws);
    assert_eq!(h.title(cx), "ws");
    assert_eq!(
        h.context(cx).get("workbenchState").cloned(),
        Some(nv_keymap::Value::Str("folder".into()))
    );
    h.open(cx, &ws.join("main.rs"));
    assert_eq!(h.title(cx), "main.rs — ws");
    cx.simulate_input(h.any, "x");
    assert_eq!(h.title(cx), "main.rs — ws");
    assert!(h.edited(cx));
    let _ = h.bounds(cx, "command-center").expect("drawn");
    let label = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.command_center_label())
            .unwrap()
    };
    assert_eq!(label(cx), "ws");
    run(&h, cx, "workbench.action.closeFolder");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(label(cx), nv_shell::parts::COMMAND_CENTER_LABEL);
}

#[gpui::test]
fn cmd_o_opens_a_folder_or_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir(&ws).unwrap();
    cx.simulate_keystrokes(h.any, "cmd-o");
    cx.simulate_path_prompt_response(|opts| {
        assert!(opts.files && opts.directories && opts.multiple);
        Some(vec![ws.clone()])
    });
    cx.run_until_parked();
    // The window opens the folder and, with `workbench.startupEditor: welcomePage` (the
    // default), its Welcome tab, as a window reload does in VS Code.
    assert_eq!(h.title(cx), "Welcome — ws");
}

#[gpui::test]
fn workspace_settings_override_user_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "editor.tabSize": 2 }"#,
    )
    .unwrap();
    std::fs::write(ws.join("a.txt"), "a").unwrap();
    open_folder(&h, cx, &ws);
    h.open(cx, &ws.join("a.txt"));
    let tab = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.active_view().unwrap().read(cx).editor().options.tab_size
            })
            .unwrap()
    };
    assert_eq!(tab(cx), 2);
    // Saving the workspace settings from the editor applies them.
    h.open(cx, &ws.join(".vscode/settings.json"));
    cx.simulate_keystrokes(h.any, "cmd-a backspace");
    cx.simulate_input(h.any, r#"{ "editor.tabSize": 8 }"#);
    cx.simulate_keystrokes(h.any, "cmd-s");
    cx.run_until_parked();
    h.open(cx, &ws.join("a.txt"));
    assert_eq!(tab(cx), 8);
    run(&h, cx, "workbench.action.closeFolder");
    assert_eq!(h.title(cx), "notvscode");
    assert_eq!(h.tabs(cx), 0);
}

#[gpui::test]
fn open_recent_lists_folders_then_files(cx: &mut TestAppContext) {
    let h = setup(cx);
    let storage = h.dir.join("storage.json");
    let p = storage.clone();
    cx.update(|cx| nv_shell::load_storage(cx, p));
    let (a, b) = (h.dir.join("alpha"), h.dir.join("beta"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let file = h.file("notes.md", "# notes\n");
    open_folder(&h, cx, &a);
    open_folder(&h, cx, &b);
    cx.simulate_keystrokes(h.any, "cmd-o");
    cx.simulate_path_prompt_response(|_| Some(vec![file.clone()]));
    cx.run_until_parked();

    cx.simulate_keystrokes(h.any, "ctrl-r");
    cx.run_until_parked();
    assert!(h.context_true(cx, "inQuickOpen"));
    let parent = nv_shell::folder::tildify(&h.dir);
    // The current folder (beta) is left out.
    assert_eq!(
        quick_rows(&h, cx),
        vec![
            (
                "alpha".into(),
                Some(parent.clone()),
                Some("folders & workspaces".into())
            ),
            (
                "notes.md".into(),
                Some(parent.clone()),
                Some("files".into())
            ),
        ]
    );
    // VS Code's plain quick pick filter: substrings and camel case parts of the label or
    // the description (not scattered characters, see nv_workspace's quick_pick tests);
    // sorted by label with no separators.
    cx.simulate_input(h.any, "a");
    let rows = quick_rows(&h, cx);
    assert_eq!(
        rows[0].0, "alpha",
        "a prefix match of the label first: {rows:?}"
    );
    assert!(rows.iter().all(|r| r.2.is_none()), "{rows:?}");
    cx.simulate_keystrokes(h.any, "backspace");
    cx.simulate_input(h.any, "nmd");
    assert_eq!(quick_rows(&h, cx).len(), 1, "{:?}", quick_rows(&h, cx));
    cx.simulate_keystrokes(h.any, "backspace backspace backspace");
    cx.simulate_input(h.any, "notes.md");
    assert_eq!(quick_rows(&h, cx).len(), 1, "{:?}", quick_rows(&h, cx));
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "inQuickOpen"));
    assert_eq!(h.title(cx), "notes.md — beta");

    // Storage was written and survives a reload.
    let saved = nv_workspace::Storage::load(&storage);
    assert_eq!(saved.recent_folders, vec![b.clone(), a.clone()]);
    assert_eq!(saved.recent_files, vec![file.clone()]);
    assert_eq!(saved.editor_history(&b).first(), Some(&file));

    // Escape closes Open Recent and focus returns to the editor.
    cx.simulate_keystrokes(h.any, "ctrl-r");
    cx.simulate_keystrokes(h.any, "escape");
    cx.run_until_parked();
    assert!(!h.context_true(cx, "inQuickOpen"));
    assert!(h.context_true(cx, "editorTextFocus"));

    run(&h, cx, "workbench.action.clearRecentFiles");
    cx.simulate_prompt_answer("Clear");
    cx.run_until_parked();
    let cleared = nv_workspace::Storage::load(&storage);
    assert!(cleared.recent_folders.is_empty() && cleared.recent_files.is_empty());
    // Quick Open's "recently opened" editor history goes too (VS Code
    // `historyService.clearRecentlyOpened`).
    assert!(cleared.editor_history(&b).is_empty(), "{cleared:?}");
    let history = h
        .window
        .update(cx, |_, _, cx| {
            nv_shell::folder::storage(cx).map(|s| s.editor_history(&b).to_vec())
        })
        .unwrap();
    assert_eq!(history, Some(Vec::new()));
}

#[gpui::test]
fn close_folder_stops_when_the_dirty_prompt_is_cancelled(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "editor.tabSize": 2 }"#,
    )
    .unwrap();
    std::fs::write(ws.join("a.txt"), "a").unwrap();
    std::fs::write(ws.join("b.txt"), "b").unwrap();
    open_folder(&h, cx, &ws);
    h.open(cx, &ws.join("b.txt"));
    h.open(cx, &ws.join("a.txt"));
    cx.simulate_input(h.any, "x");
    run(&h, cx, "workbench.action.closeFolder");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    // Cancel is a veto: the folder, its settings and every editor stay.
    assert_eq!(h.title(cx), "a.txt — ws");
    assert_eq!(h.tabs(cx), 2);
    assert_eq!(
        h.context(cx).get("workbenchState").cloned(),
        Some(nv_keymap::Value::Str("folder".into()))
    );
    let tab = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().options.tab_size
        })
        .unwrap();
    assert_eq!(tab, 2);
    // Don't Save closes the editors, then the folder.
    run(&h, cx, "workbench.action.closeFolder");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(h.title(cx), "notvscode");
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(
        h.context(cx).get("workbenchState").cloned(),
        Some(nv_keymap::Value::Str("empty".into()))
    );
}

#[gpui::test]
fn the_workspace_settings_watch_moves_into_a_new_vscode_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir(&ws).unwrap();
    std::fs::write(ws.join("a.txt"), "a").unwrap();
    open_folder(&h, cx, &ws);
    h.open(cx, &ws.join("a.txt"));
    let watched = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.workspace_settings_watched())
            .unwrap()
    };
    assert_eq!(watched(cx), vec![ws.clone()]);
    // `.vscode` appears (a git pull): the watch fires on it and moves onto the new folder,
    // so later edits of the file are seen.
    std::fs::create_dir(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "editor.tabSize": 2 }"#,
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(watched(cx), vec![ws.join(".vscode")]);
    let tab = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).editor().options.tab_size
        })
        .unwrap();
    assert_eq!(tab, 2);
}

#[gpui::test]
fn storage_is_written_in_the_background_latest_state_last(cx: &mut TestAppContext) {
    let h = setup(cx);
    let storage = h.dir.join("state").join("storage.json");
    let p = storage.clone();
    cx.update(|cx| nv_shell::load_storage(cx, p));
    let (a, b) = (h.dir.join("a.md"), h.dir.join("b.md"));
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| s.add_recent_file(a.clone()));
        nv_shell::folder::update_storage(cx, |s| s.add_recent_file(b.clone()));
        // Not written on the UI thread.
        assert!(!storage.exists());
    });
    cx.run_until_parked();
    assert_eq!(
        nv_workspace::Storage::load(&storage).recent_files,
        vec![b.clone(), a.clone()]
    );
    // Quitting writes what is still pending.
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| s.remove_recent(&b));
        nv_shell::folder::flush_storage(cx);
    });
    assert_eq!(nv_workspace::Storage::load(&storage).recent_files, vec![a]);
}

/// The parity capture (`NOTVSCODE_WINDOW_BOUNDS`) reads `storage.json` and never writes it: a
/// running notvscode beside it keeps its state.
#[gpui::test]
fn a_read_only_storage_is_read_and_never_written(cx: &mut TestAppContext) {
    let h = setup(cx);
    let storage = h.dir.join("state").join("storage.json");
    let a = h.dir.join("a.md");
    let mut saved = nv_workspace::Storage::default();
    saved.add_recent_file(a.clone());
    saved.save(&storage).unwrap();
    let before = std::fs::read_to_string(&storage).unwrap();
    let p = storage.clone();
    cx.update(|cx| nv_shell::folder::load_storage_read_only(cx, p));
    let b = h.dir.join("b.md");
    cx.update(|cx| {
        nv_shell::folder::update_storage(cx, |s| s.add_recent_file(b.clone()));
        nv_shell::folder::flush_storage(cx);
    });
    cx.run_until_parked();
    let recent = cx.update(|cx| nv_shell::folder::storage(cx).unwrap().recent_files.clone());
    assert_eq!(recent, vec![b, a], "read, and changed in memory");
    assert_eq!(
        std::fs::read_to_string(&storage).unwrap(),
        before,
        "never written"
    );
}

#[gpui::test]
fn broken_workspace_settings_say_so_in_the_status_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    let settings = ws.join(".vscode/settings.json");
    std::fs::write(&settings, r#"{ "editor.tabSize": 2 }"#).unwrap();
    open_folder(&h, cx, &ws);
    std::fs::write(&settings, "{ \"editor.tabSize\": ").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let message = h
        .window
        .update(cx, |wb, _, _| wb.status_message())
        .unwrap()
        .expect("a status bar message");
    assert!(
        message.contains(".vscode/settings.json") && message.contains("line 1"),
        "{message}"
    );
    // The previous settings stay; a good file clears the message.
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.settings.settings().editor.tab_size)
            .unwrap(),
        2
    );
    std::fs::write(&settings, r#"{ "editor.tabSize": 3 }"#).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        h.window.update(cx, |wb, _, _| wb.status_message()).unwrap(),
        None
    );
}

/// The reviewer's probe: a command run from the palette just before Cmd+Q is remembered in
/// storage, and that last update is on disk when the app quits. (VS Code's palette has no
/// Quit entry, so the last command is another one.)
#[gpui::test]
fn quit_writes_the_last_storage_update(cx: &mut TestAppContext) {
    let h = setup(cx);
    let storage = h.dir.join("state").join("storage.json");
    let p = storage.clone();
    cx.update(|cx| nv_shell::load_storage(cx, p));
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    cx.simulate_input(h.any, "Toggle Panel Visibility");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "cmd-q");
    cx.run_until_parked();
    assert_eq!(
        nv_workspace::Storage::load(&storage)
            .recent_commands
            .first()
            .map(String::as_str),
        Some("workbench.action.togglePanel")
    );
}
