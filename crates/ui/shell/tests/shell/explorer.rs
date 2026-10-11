//! The Explorer tree: lazy folders, excludes, click to preview or pin, the list keys,
//! auto reveal of the active editor, and disk changes.
use crate::support;

use gpui::TestAppContext;
use support::{Harness, setup};

fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    for d in ["src/deep", "docs", ".git", "target"] {
        std::fs::create_dir_all(ws.join(d)).unwrap();
    }
    for (f, text) in [
        ("src/main.rs", "fn main() {}\n"),
        ("src/deep/inner.rs", "// inner\n"),
        ("docs/guide.md", "# guide\n"),
        ("b.txt", "b"),
        ("A.txt", "a"),
        (".gitignore", "target/\n"),
        ("target/out", ""),
        (".git/HEAD", ""),
    ] {
        std::fs::write(ws.join(f), text).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

/// Visible rows as `"  name"` (two spaces per level) with `/` after folders and `~` after
/// .gitignored entries.
fn tree(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.explorer
                .as_ref()
                .map(|e| {
                    e.tree
                        .rows()
                        .iter()
                        .map(|r| {
                            format!(
                                "{}{}{}{}",
                                "  ".repeat(r.depth),
                                r.name,
                                if r.kind == nv_workspace::EntryKind::Dir {
                                    "/"
                                } else {
                                    ""
                                },
                                if r.ignored { "~" } else { "" }
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap()
}

fn selected(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_ref()?;
            let root = e.tree.root().to_path_buf();
            let sel = e.tree.selected()?;
            Some(sel.strip_prefix(&root).ok()?.display().to_string())
        })
        .unwrap()
}

fn active_tab(h: &Harness, cx: &mut TestAppContext) -> Option<(String, bool)> {
    h.window
        .update(cx, |wb, _, _| {
            let group = wb.groups.active_group();
            let tab = &group.tabs()[group.active_index()?];
            let doc = wb.doc(tab.doc)?;
            Some((doc.file_name(), tab.preview))
        })
        .unwrap()
}

#[gpui::test]
fn the_folder_lists_folders_first_without_excluded_entries(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    // `.git` is in `files.exclude`; `target/` is .gitignored, so it is shown dimmed.
    assert_eq!(
        tree(&h, cx),
        ["docs/", "src/", "target/~", ".gitignore", "A.txt", "b.txt"]
    );
    let header = h.bounds(cx, "explorer-folder-header").expect("drawn");
    assert_eq!(header.size.height, gpui::px(22.));
    h.click(cx, "explorer-row-1");
    cx.run_until_parked();
    assert_eq!(
        tree(&h, cx),
        [
            "docs/",
            "src/",
            "  deep/",
            "  main.rs",
            "target/~",
            ".gitignore",
            "A.txt",
            "b.txt"
        ]
    );
    assert!(h.context_true(cx, "listFocus"));
    assert!(h.context_true(cx, "explorerResourceIsFolder"));
    assert!(h.context_true(cx, "treeElementCanCollapse"));
    h.click(cx, "explorer-row-1");
    assert_eq!(tree(&h, cx).len(), 6, "a second click collapses");
}

#[gpui::test]
fn a_click_previews_keeping_focus_and_a_double_click_pins(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "explorer-row-4");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("A.txt".into(), true)));
    assert!(h.context_true(cx, "filesExplorerFocus"));
    assert!(!h.context_true(cx, "editorTextFocus"));
    // Another single click replaces the preview.
    h.click(cx, "explorer-row-5");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("b.txt".into(), true)));
    assert_eq!(h.tabs(cx), 1);
    let b = h.bounds(cx, "explorer-row-5").unwrap();
    let vcx = &mut gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.simulate_event(gpui::MouseDownEvent {
        position: b.center(),
        button: gpui::MouseButton::Left,
        modifiers: gpui::Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        position: b.center(),
        button: gpui::MouseButton::Left,
        modifiers: gpui::Modifiers::none(),
        click_count: 2,
    });
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("b.txt".into(), false)));
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn the_list_keys_move_expand_and_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    assert!(h.context_true(cx, "listFocus"));
    assert_eq!(selected(&h, cx).as_deref(), Some("docs"));
    cx.simulate_keystrokes(h.any, "down right");
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("src"));
    assert!(tree(&h, cx).contains(&"  main.rs".to_string()));
    cx.simulate_keystrokes(h.any, "right");
    assert_eq!(
        selected(&h, cx).as_deref(),
        Some("src/deep"),
        "into the folder"
    );
    cx.simulate_keystrokes(h.any, "left");
    assert_eq!(selected(&h, cx).as_deref(), Some("src"), "to the parent");
    cx.simulate_keystrokes(h.any, "left");
    assert!(
        !tree(&h, cx).contains(&"  main.rs".to_string()),
        "collapsed"
    );
    cx.simulate_keystrokes(h.any, "end");
    assert_eq!(selected(&h, cx).as_deref(), Some("b.txt"));
    // Space previews and keeps focus; Cmd+Down opens and moves focus to the editor.
    cx.simulate_keystrokes(h.any, "space");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("b.txt".into(), true)));
    assert!(h.context_true(cx, "listFocus"));
    cx.simulate_keystrokes(h.any, "home cmd-down");
    cx.run_until_parked();
    assert_eq!(
        active_tab(&h, cx),
        Some(("b.txt".into(), true)),
        "a folder: no open"
    );
    cx.simulate_keystrokes(h.any, "end up cmd-down");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("A.txt".into(), false)));
    assert!(h.context_true(cx, "editorTextFocus"));
    assert!(!h.context_true(cx, "listFocus"));
}

#[gpui::test]
fn the_tree_reveals_the_active_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("src/deep/inner.rs"));
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("src/deep/inner.rs"));
    assert!(tree(&h, cx).contains(&"    inner.rs".to_string()));
    // Collapse Folders in Explorer, then reveal again from the palette.
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.files.action.collapseExplorerFolders", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(tree(&h, cx).len(), 6);
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command(
                "workbench.files.action.showActiveFileInExplorer",
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("src/deep/inner.rs"));
}

#[gpui::test]
fn disk_changes_update_the_tree_and_quick_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    let new = ws.join("new.md");
    std::fs::write(&new, "").unwrap();
    std::fs::remove_file(ws.join("b.txt")).unwrap();
    let changed = vec![new.clone(), ws.join("b.txt")];
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&changed, false, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        tree(&h, cx),
        ["docs/", "src/", "target/~", ".gitignore", "A.txt", "new.md"]
    );
    let files = h
        .window
        .update(cx, |wb, _, _| wb.indexed_files())
        .unwrap()
        .unwrap();
    assert!(files.contains(&"new.md".to_string()));
    assert!(!files.contains(&"b.txt".to_string()));
}

#[gpui::test]
fn a_workspace_files_exclude_hides_entries(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(
        ws.join(".vscode/settings.json"),
        r#"{ "files.exclude": { "**/*.txt": true } }"#,
    )
    .unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!tree(&h, cx).iter().any(|r| r.ends_with(".txt")));
}

/// A folder that cannot be listed (execute-only: its files open, `read_dir` fails) shows
/// empty and ends the auto reveal of a file inside it, instead of being read forever.
#[gpui::test]
fn a_folder_that_cannot_be_listed_ends_the_reveal(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    std::fs::create_dir(ws.join("locked")).unwrap();
    std::fs::write(ws.join("locked/f.txt"), "locked text").unwrap();
    let set_mode = |mode| {
        std::fs::set_permissions(ws.join("locked"), std::fs::Permissions::from_mode(mode)).unwrap()
    };
    set_mode(0o311);
    let listable = std::fs::read_dir(ws.join("locked")).is_ok();
    // Put the folder in the tree, then open a file in it.
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("locked/f.txt"));
    let rows = tree(&h, cx);
    set_mode(0o755);
    assert_eq!(h.text(cx), "locked text");
    if !listable {
        assert!(rows.contains(&"locked/".to_string()), "{rows:?}");
        assert!(!rows.contains(&"  f.txt".to_string()), "{rows:?}");
    }
}

/// Rows indent like VS Code's trees (`renderTreeElement`: `DefaultIndent` 8px, then
/// `workbench.tree.indent` 8px per level before the twistie, whose chevron is drawn 3px
/// right by `.monaco-tl-twistie { transform: translate(3px) }`), in the Explorer and the
/// Search view alike.
#[gpui::test]
fn rows_indent_like_vs_code_trees(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e down right");
    cx.run_until_parked();
    assert_eq!(tree(&h, cx)[..3], ["docs/", "src/", "  deep/"]);
    let x = |h: &Harness, cx: &mut TestAppContext, selector: &'static str| {
        f32::from(h.bounds(cx, selector).expect(selector).origin.x)
    };
    let row = x(&h, cx, "explorer-row-0");
    assert_eq!(x(&h, cx, "explorer-twistie-0") - row, 8.);
    assert_eq!(x(&h, cx, "explorer-chevron-0") - row, 11.);
    let row = x(&h, cx, "explorer-row-2");
    assert_eq!(x(&h, cx, "explorer-twistie-2") - row, 16.);
    assert_eq!(x(&h, cx, "explorer-chevron-2") - row, 19.);
    // Search: files at the top level, matches one level in (no chevron, its space kept).
    std::fs::write(h.dir.join("ws/b.txt"), "needle").unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "needle");
    cx.executor()
        .advance_clock(nv_shell::search_view::SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    let row = x(&h, cx, "search-row-0");
    assert_eq!(x(&h, cx, "search-twistie-0") - row, 8.);
    assert_eq!(x(&h, cx, "search-chevron-0") - row, 11.);
    let row = x(&h, cx, "search-row-1");
    assert_eq!(x(&h, cx, "search-preview-1") - row, 16. + 16. + 6.);
}

/// Shift+Cmd+E with the Explorer already focused gives focus back to the editor (VS Code's
/// `registerOpenViewContainerAction`: open unless visible and focused, else focus the
/// active group).
#[gpui::test]
fn show_explorer_again_goes_back_to_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("A.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    assert!(h.context_true(cx, "filesExplorerFocus"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    assert!(h.context_true(cx, "editorTextFocus"));
    assert!(h.context_true(cx, "foldersViewVisible"), "the view stays");
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    assert!(h.context_true(cx, "filesExplorerFocus"));
}

/// The tree follows the active editor when the active editor changes, not on every
/// focus of it: a selection moved with the keys stays.
#[gpui::test]
fn auto_reveal_follows_editor_changes_only(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("A.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("A.txt"));
    cx.simulate_keystrokes(h.any, "up");
    assert_eq!(selected(&h, cx).as_deref(), Some(".gitignore"));
    // Back to the editor (the same one): the selection stays where the keys put it.
    cx.simulate_keystrokes(h.any, "cmd-1");
    cx.run_until_parked();
    assert!(h.context_true(cx, "editorTextFocus"));
    assert_eq!(selected(&h, cx).as_deref(), Some(".gitignore"));
    // Another editor: revealed.
    h.open(cx, &ws.join("b.txt"));
    assert_eq!(selected(&h, cx).as_deref(), Some("b.txt"));
}

/// The focused selection's outline takes no room (VS Code: `outline-offset: -1px`), and
/// Page Down moves by the rows the tree shows.
#[gpui::test]
fn the_focus_outline_is_drawn_over_the_row_and_pages_fit_the_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    for i in 0..80 {
        std::fs::write(ws.join(format!("f{i:02}.txt")), "").unwrap();
    }
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("docs"));
    let x = |h: &Harness, cx: &mut TestAppContext, selector: &'static str| {
        f32::from(h.bounds(cx, selector).expect(selector).origin.x)
    };
    assert_eq!(
        x(&h, cx, "explorer-twistie-0") - x(&h, cx, "explorer-row-0"),
        8.
    );
    assert!(h.bounds(cx, "explorer-focus-outline").is_some());
    let list = h.bounds(cx, "explorer-tree").expect("drawn");
    let page = (f32::from(list.size.height) / 22.).floor() as usize;
    assert!(page > 3 && page < 80, "{page}");
    cx.simulate_keystrokes(h.any, "pagedown");
    let rows = tree(&h, cx);
    assert_eq!(selected(&h, cx).as_deref(), Some(rows[page - 1].trim()));
}

/// Typing in the editor with an open folder selected in the tree, and the frames drawn
/// meanwhile, build no rows: the context keys and the list share the tree's cached rows.
#[gpui::test]
fn keystrokes_and_frames_do_not_rebuild_the_explorer_rows(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_mut().unwrap();
            let p = e.tree.root().join("src");
            e.tree.select(&p);
        })
        .unwrap();
    cx.simulate_keystrokes(h.any, "right");
    cx.run_until_parked();
    h.open(cx, &ws.join("b.txt"));
    cx.run_until_parked();
    // The selection is the open folder again after the editor reveal; restore it.
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_mut().unwrap();
            let p = e.tree.root().join("src");
            e.tree.select(&p);
        })
        .unwrap();
    cx.run_until_parked();
    let builds = |h: &support::Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.explorer.as_ref().unwrap().tree.row_builds()
            })
            .unwrap()
    };
    let before = builds(&h, cx);
    for _ in 0..20 {
        cx.simulate_input(h.any, "x");
        cx.run_until_parked();
    }
    assert_eq!(builds(&h, cx), before);
}

/// Hiding the side bar while focus is inside it gives the focus to the editor, as VS Code's
/// `setPartHidden` does (`focusPanelOrEditor`): keys no longer reach the hidden view.
#[gpui::test]
fn hiding_the_sidebar_moves_focus_to_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    cx.run_until_parked();
    for (focus_keys, key) in [
        ("shift-cmd-e", "listFocus"),
        ("shift-cmd-f", "searchViewletFocus"),
    ] {
        cx.simulate_keystrokes(h.any, focus_keys);
        cx.run_until_parked();
        assert!(h.context_true(cx, key), "{key} before");
        cx.simulate_keystrokes(h.any, "cmd-b");
        cx.run_until_parked();
        assert!(!h.context_true(cx, key), "{key} after");
        assert!(
            h.context_true(cx, "editorTextFocus"),
            "{key}: editor focused"
        );
        cx.simulate_keystrokes(h.any, "cmd-b");
    }
    // The activity bar's second click on the shown view hides it the same way.
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    h.click(cx, "activity-files");
    cx.run_until_parked();
    let vis = h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap();
    assert!(!vis, "sidebar hidden");
    assert!(!h.context_true(cx, "listFocus"));
    assert!(h.context_true(cx, "editorTextFocus"));
}

fn workspace_setting(h: &Harness, cx: &mut TestAppContext, ws: &std::path::Path, json: &str) {
    std::fs::create_dir_all(ws.join(".vscode")).unwrap();
    std::fs::write(ws.join(".vscode/settings.json"), json).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.reload_workspace_settings(window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

/// `workbench.editor.enablePreview: false`: a single click in the tree opens a pinned tab.
#[gpui::test]
fn without_enable_preview_a_single_click_pins(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select_rel(&h, cx, "b.txt");
    cx.simulate_keystrokes(h.any, "space");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("b.txt".into(), true)));
    workspace_setting(
        &h,
        cx,
        &ws,
        r#"{ "workbench.editor.enablePreview": false }"#,
    );
    select_rel(&h, cx, "A.txt");
    cx.simulate_keystrokes(h.any, "space");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("A.txt".into(), false)));
}

fn select_rel(h: &Harness, cx: &mut TestAppContext, rel: &str) {
    let rel = rel.to_string();
    h.window
        .update(cx, |wb, _, _| {
            let e = wb.explorer.as_mut().unwrap();
            let p = e.tree.root().join(&rel);
            e.tree.select(&p);
        })
        .unwrap();
}

/// `explorer.autoReveal`: `false` leaves the tree alone when the editor changes;
/// `"focusNoScroll"` selects without scrolling.
#[gpui::test]
fn auto_reveal_can_be_turned_off_or_made_not_to_scroll(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    select_rel(&h, cx, "docs");
    workspace_setting(&h, cx, &ws, r#"{ "explorer.autoReveal": false }"#);
    h.open(cx, &ws.join("A.txt"));
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("docs"));
    workspace_setting(&h, cx, &ws, r#"{ "explorer.autoReveal": "focusNoScroll" }"#);
    for i in 0..80 {
        std::fs::write(ws.join(format!("f{i:02}.txt")), "").unwrap();
    }
    h.window
        .update(cx, |wb, window, cx| {
            wb.on_disk_changes(&[], true, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let offset = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.explorer.as_ref().unwrap().scroll_offset_y()
            })
            .unwrap()
    };
    let before = offset(&h, cx);
    h.open(cx, &ws.join("f79.txt"));
    cx.run_until_parked();
    assert_eq!(selected(&h, cx).as_deref(), Some("f79.txt"));
    assert_eq!(offset(&h, cx), before, "not scrolled to it");
    workspace_setting(&h, cx, &ws, r#"{ "explorer.autoReveal": true }"#);
    h.open(cx, &ws.join("f78.txt"));
    cx.run_until_parked();
    assert_ne!(offset(&h, cx), before, "scrolled to it");
}

// ---- `list.*` act on the focused list alone (VS Code's `IListService.lastFocusedList`) ----

fn notify_info(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let spec = nv_workspace::notifications::NotificationSpec {
        severity: Some(nv_workspace::notifications::Severity::Info),
        message: text.to_string(),
        ..Default::default()
    };
    h.window
        .update(cx, |wb, _, cx| wb.notify(spec, cx))
        .unwrap();
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn focused_notification(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.focused_notification().is_some())
        .unwrap()
}

/// Focuses the tree, expands `src` and selects `src/main.rs` with the list keys.
fn select_main_rs(h: &Harness, cx: &mut TestAppContext) {
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    for keys in ["down", "right", "right", "down"] {
        cx.simulate_keystrokes(h.any, keys);
        cx.run_until_parked();
    }
    assert_eq!(selected(h, cx).as_deref(), Some("src/main.rs"));
}

/// The list keys that have no notification binding: `list.select` (cmd+down) and
/// `list.collapseAll` (cmd+left, shift+cmd+up), plus the moves without one (ctrl+n, ctrl+p,
/// alt+home, alt+end).
const UNBOUND_LIST_KEYS: &str = "cmd-down cmd-left shift-cmd-up ctrl-n ctrl-p alt-end alt-home";

#[gpui::test]
fn list_keys_with_a_center_row_focused_leave_the_explorer_alone(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    select_main_rs(&h, cx);
    let before = tree(&h, cx);
    notify_info(&h, cx, "one");
    run(&h, cx, "notifications.showList");
    assert!(focused_notification(&h, cx), "a center row has the focus");
    assert!(h.context_true(cx, "listFocus"));
    for keys in ["cmd-down", "cmd-left", "shift-cmd-up"] {
        cx.simulate_keystrokes(h.any, keys);
        cx.run_until_parked();
        assert_eq!(tree(&h, cx), before, "{keys}: nothing collapsed");
        assert_eq!(selected(&h, cx).as_deref(), Some("src/main.rs"), "{keys}");
        assert_eq!(h.tabs(cx), 0, "{keys}: nothing opened");
        assert!(
            focused_notification(&h, cx),
            "{keys}: the row keeps the focus"
        );
    }
    // The tree's own keys are scoped to the tree, as VS Code's are to its element.
    assert!(!h.context_true(cx, "treeElementHasParent"));
}

#[gpui::test]
fn list_keys_with_the_explorer_focused_act_on_it_while_the_center_is_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    notify_info(&h, cx, "one");
    run(&h, cx, "notifications.showList");
    select_main_rs(&h, cx);
    assert!(!focused_notification(&h, cx), "the tree took the focus");
    cx.simulate_keystrokes(h.any, "cmd-left");
    cx.run_until_parked();
    assert!(
        !tree(&h, cx).contains(&"  main.rs".to_string()),
        "collapsed"
    );
    assert_eq!(selected(&h, cx).as_deref(), Some("src"));
    cx.simulate_keystrokes(h.any, "end up cmd-down");
    cx.run_until_parked();
    assert_eq!(active_tab(&h, cx), Some(("A.txt".into(), false)));
}

#[gpui::test]
fn a_focused_toast_is_a_list_whose_list_keys_leave_the_explorer_alone(cx: &mut TestAppContext) {
    // Each toast is a one-row `NotificationsList` (a `WorkbenchList`), so `listFocus` holds in
    // it; `list.select` sets a selection the list clears at once and the moves stay on its row.
    let h = setup(cx);
    workspace(&h, cx);
    select_main_rs(&h, cx);
    let before = tree(&h, cx);
    notify_info(&h, cx, "one");
    run(&h, cx, "notifications.focusToasts");
    assert!(focused_notification(&h, cx), "the toast has the focus");
    assert!(h.context_true(cx, "listFocus"));
    for keys in UNBOUND_LIST_KEYS.split(' ') {
        cx.simulate_keystrokes(h.any, keys);
        cx.run_until_parked();
        assert_eq!(tree(&h, cx), before, "{keys}: nothing collapsed");
        assert_eq!(selected(&h, cx).as_deref(), Some("src/main.rs"), "{keys}");
        assert_eq!(h.tabs(cx), 0, "{keys}: nothing opened");
        assert!(
            focused_notification(&h, cx),
            "{keys}: the toast keeps the focus"
        );
    }
}

#[gpui::test]
fn list_keys_with_the_search_results_focused_leave_the_explorer_alone(cx: &mut TestAppContext) {
    // The search results take their own keys; no `list.*` command finds a list there.
    let h = setup(cx);
    workspace(&h, cx);
    select_main_rs(&h, cx);
    let before = tree(&h, cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "main");
    cx.executor()
        .advance_clock(nv_shell::search_view::SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    h.click(cx, "search-row-1");
    cx.run_until_parked();
    let results_focused = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, _| wb.search_results_focused(window))
            .unwrap()
    };
    assert!(results_focused(&h, cx), "the results have the focus");
    assert!(!h.context_true(cx, "listFocus"));
    for keys in ["cmd-left", "shift-cmd-up"] {
        cx.simulate_keystrokes(h.any, keys);
        cx.run_until_parked();
        assert_eq!(tree(&h, cx), before, "{keys}: nothing collapsed");
        assert_eq!(selected(&h, cx).as_deref(), Some("src/main.rs"), "{keys}");
        assert!(
            results_focused(&h, cx),
            "{keys}: the results keep the focus"
        );
    }
}
