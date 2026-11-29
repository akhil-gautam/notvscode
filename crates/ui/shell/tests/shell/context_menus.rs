//! Right-click menus: the editor's, the tab's, the Explorer's, the Search view's and the
//! panel's, shown with VS Code's entries in VS Code's order.
use crate::support;

use gpui::{
    Focusable, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext, point, px,
};
use nv_widgets::context_menu::Entry;
use support::{Harness, setup};

/// The labels of the open menu, a `|` for each separator; a disabled entry ends in `~`.
fn menu(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .map(|entries| {
            entries
                .iter()
                .map(|e| match e {
                    Entry::Separator => "|".to_string(),
                    Entry::Item(i) => format!(
                        "{}{}{}{}",
                        if i.checked { "✓ " } else { "" },
                        i.label,
                        i.keybinding
                            .as_ref()
                            .map(|k| format!(" {k}"))
                            .unwrap_or_default(),
                        if i.enabled { "" } else { "~" }
                    ),
                    Entry::Submenu(s) => format!("{} >", s.label),
                })
                .collect()
        })
}

fn open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.context_menu_open())
        .unwrap()
}

/// A right click: press and release at `at`.
fn right_click(h: &Harness, cx: &mut TestAppContext, at: Point<gpui::Pixels>) {
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
}

fn open_a_file(h: &Harness, cx: &mut TestAppContext, text: &str) {
    let p = h.file("a.txt", text);
    h.open(cx, &p);
}

fn editor_click_point(h: &Harness, cx: &mut TestAppContext) -> Point<gpui::Pixels> {
    let b = h.bounds(cx, "editor-text").expect("editor drawn");
    point(b.origin.x + px(90.), b.origin.y + px(8.))
}

#[gpui::test]
fn a_right_click_in_the_editor_shows_vs_codes_editor_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "Change All Occurrences ⌘F2",
            "|",
            "Cut ⌘X",
            "Copy ⌘C",
            "Paste ⌘V",
            "|",
            "Command Palette... ⇧⌘P",
        ]
    );
}

/// The open menu has VS Code's first editor row: `editorTextFocus && !editorReadonly` held
/// for the editor the right click focused, though no frame has been drawn since (F3-I1).
fn has_change_all(h: &Harness, cx: &mut TestAppContext) {
    let rows = menu(h, cx).expect("a menu opened");
    assert!(
        rows.iter().any(|r| r == "Change All Occurrences ⌘F2"),
        "the editor's menu: {rows:?}"
    );
}

/// A point in the text of the `index`th view of the active document.
fn point_in_view(h: &Harness, cx: &mut TestAppContext, index: usize) -> Point<gpui::Pixels> {
    let _ = h.bounds(cx, "editor-text");
    h.window
        .update(cx, |wb, _, cx| {
            let doc = wb.active_document().unwrap();
            let view = doc.views().nth(index).unwrap().1.read(cx);
            let origin = view.last_bounds().unwrap().origin;
            let l = view.line_box(2).unwrap();
            origin + point(px(l.x + 2.0), px((l.top + l.bottom) / 2.0))
        })
        .unwrap()
}

/// F3-I1: VS Code's mousedown focuses the editor before `contextmenu`, so the menu of the
/// other split's editor is its own editor menu.
#[gpui::test]
fn a_right_click_in_the_unfocused_split_shows_its_editor_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let active = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.active_index())
            .unwrap()
    };
    assert_eq!(active(cx), 1, "the split group has the focus");
    let at = point_in_view(&h, cx, 0);
    right_click(&h, cx, at);
    assert_eq!(active(cx), 0);
    has_change_all(&h, cx);
}

/// F3-I1: from the Source Control input, a right click in a document shows its menu.
#[gpui::test]
fn a_right_click_in_a_document_from_the_scm_input_shows_its_editor_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    support::git::init_repo(&h.dir);
    let file = h.file("a.txt", "hello world\n");
    support::git::commit_all(&h.dir, "first");
    support::git::open_folder(&h, cx, &h.dir);
    h.open(cx, &file);
    cx.simulate_keystrokes(h.any, "ctrl-shift-g");
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, window, cx| wb.scm_input_focused(window, cx))
            .unwrap(),
        "the input has the focus"
    );
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    has_change_all(&h, cx);
}

/// F3-I1: from the Explorer, a right click in a document shows its menu.
#[gpui::test]
fn a_right_click_in_a_document_from_the_explorer_shows_its_editor_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    // docs/ (a folder row): the tree has the focus and nothing opens.
    h.click(cx, "explorer-row-0");
    assert!(h.context_true(cx, "filesExplorerFocus"));
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    has_change_all(&h, cx);
}

/// F4-m1: the click that activates a window comes before gpui marks it active (the
/// activation is a spawned task on macOS; the first mouse is accepted), and the menu it
/// builds still has the clicked editor's keys.
#[gpui::test]
fn the_click_that_activates_the_window_shows_the_editor_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    let at = editor_click_point(&h, cx);
    VisualTestContext::from_window(h.any, cx).deactivate_window();
    assert!(
        !h.window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap()
    );
    right_click(&h, cx, at);
    has_change_all(&h, cx);
}

/// F4-m1: the same click in a read-only editor: no Cut and no Paste.
#[gpui::test]
fn the_click_that_activates_the_window_in_a_read_only_editor_has_no_cut(cx: &mut TestAppContext) {
    let h = setup(cx);
    let bin = h.dir.join("latin1.txt");
    std::fs::write(&bin, b"caf\xe9 au lait\n").unwrap();
    h.open(cx, &bin);
    assert!(h.context_true(cx, "editorReadonly"));
    let at = editor_click_point(&h, cx);
    VisualTestContext::from_window(h.any, cx).deactivate_window();
    right_click(&h, cx, at);
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        ["Copy ⌘C", "|", "Command Palette... ⇧⌘P"]
    );
}

#[gpui::test]
fn the_editor_menu_opens_below_and_left_aligned_to_the_click(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    let b = h.bounds(cx, "context-menu-0").expect("drawn");
    // The anchor is the 2x2 box VS Code gives a mouse event, at the click: the menu starts
    // at the click's x and under the box.
    assert_eq!(f32::from(b.origin.x), f32::from(at.x));
    assert_eq!(f32::from(b.origin.y), f32::from(at.y) + 2.);
}

#[gpui::test]
fn a_right_click_moves_the_cursor_unless_a_selection_contains_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\nsecond line\n");
    let at = editor_click_point(&h, cx);
    let selection = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let view = wb.active_view().unwrap();
                let sel = *view.read(cx).editor().selections().primary();
                (sel.start(), sel.end())
            })
            .unwrap()
    };
    // Select everything: a click inside it keeps the selection.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.run_command("editor.action.selectAll", &nv_command::Args::none(), cx)
            })
        })
        .unwrap();
    let all = selection(cx);
    assert!(all.1 > all.0);
    right_click(&h, cx, at);
    assert_eq!(selection(cx), all, "inside the selection: unchanged");
    cx.simulate_keystrokes(h.any, "escape");
    // Put the cursor at the end, then click inside the first line: the cursor moves there.
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.run_command("cursorBottom", &nv_command::Args::none(), cx)
            })
        })
        .unwrap();
    right_click(&h, cx, at);
    let moved = selection(cx);
    assert_eq!(moved.0, moved.1, "a cursor");
    assert!(moved.0 < all.1, "moved to the click, up from the end");
}

#[gpui::test]
fn escape_closes_the_menu_and_the_editor_has_the_focus_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert!(open(&h, cx));
    assert!(
        !h.context_true(cx, "editorTextFocus"),
        "the menu has the focus"
    );
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!open(&h, cx));
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn choosing_an_entry_runs_its_command(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    h.window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().update(cx, |v, cx| {
                v.run_command("editor.action.selectAll", &nv_command::Args::none(), cx)
            })
        })
        .unwrap();
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    // Down x3 is Copy (Change All, Cut, Copy), Enter runs it.
    cx.simulate_keystrokes(h.any, "down down down enter");
    cx.run_until_parked();
    assert!(!open(&h, cx));
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some("hello world\n".to_string())
    );
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the focus is back before it runs"
    );
}

#[gpui::test]
fn a_click_outside_dismisses_the_menu_and_goes_no_further(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    h.open(cx, &b);
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert!(open(&h, cx));
    // Tab 0 is a.txt; b.txt is active. The click that dismisses must not activate it.
    h.click(cx, "tab-0");
    assert!(!open(&h, cx));
    assert_eq!(h.title(cx), "b.txt");
}

#[gpui::test]
fn a_right_click_elsewhere_reopens_the_menu_at_the_new_spot(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    let first = editor_click_point(&h, cx);
    right_click(&h, cx, first);
    let second = point(first.x + px(400.), first.y + px(100.));
    right_click(&h, cx, second);
    assert!(open(&h, cx));
    let b = h.bounds(cx, "context-menu-0").expect("drawn");
    assert_eq!(f32::from(b.origin.x), f32::from(second.x));
}

#[gpui::test]
fn losing_the_window_focus_dismisses_the_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert!(open(&h, cx));
    VisualTestContext::from_window(h.any, cx).deactivate_window();
    cx.run_until_parked();
    assert!(!open(&h, cx));
}

/// Two tabs: `a.txt` (index 0) and the active `b.txt`.
fn two_tabs(h: &Harness, cx: &mut TestAppContext) {
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    h.open(cx, &b);
}

fn tab_names(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.group_docs(0)
                .into_iter()
                .filter_map(|d| wb.doc(d).map(|d| d.file_name()))
                .collect()
        })
        .unwrap()
}

fn right_click_selector(h: &Harness, cx: &mut TestAppContext, selector: &'static str) {
    let b = h.bounds(cx, selector).expect("drawn");
    right_click(h, cx, b.center());
}

#[gpui::test]
fn a_right_click_on_a_tab_shows_vs_codes_tab_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-0");
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "Close ⌘W",
            "Close Others ⌥⌘T",
            "Close to the Right",
            "Close Saved ⌘K U",
            "Close All ⌘K W",
            "|",
            "Copy Path ⌥⌘C",
            "Copy Relative Path ⇧⌥⌘C",
            "|",
            "Reveal in Finder ⌥⌘R",
            "Reveal in Explorer View",
            "|",
            "Keep Open ⌘K Enter~",
            "Pin ⌘K ⇧Enter",
            "|",
            "Split Right ⌘\\",
            "Split & Move >",
        ]
    );
}

#[gpui::test]
fn the_tab_menu_follows_the_tab_it_was_opened_on(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    // The last tab: nothing to its right.
    right_click_selector(&h, cx, "tab-1");
    let last = menu(&h, cx).unwrap();
    assert!(
        last.contains(&"Close to the Right~".to_string()),
        "{last:?}"
    );
    cx.simulate_keystrokes(h.any, "escape");
    // A dirty tab offers Save and Save As.
    // Focus the editor and type.
    h.click(cx, "editor-text");
    cx.simulate_input(h.any, "x");
    right_click_selector(&h, cx, "tab-1");
    let dirty = menu(&h, cx).unwrap();
    assert_eq!(
        &dirty[5..8],
        ["|", "Save ⌘S", "Save As... ⇧⌘S"],
        "{dirty:?}"
    );
}

#[gpui::test]
fn a_right_click_on_a_tab_does_not_activate_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-0");
    assert!(open(&h, cx));
    assert_eq!(h.title(cx), "b.txt");
}

#[gpui::test]
fn close_others_in_a_single_tab_group_is_dimmed(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "a");
    right_click_selector(&h, cx, "tab-0");
    let entries = menu(&h, cx).unwrap();
    assert!(
        entries.contains(&"Close Others ⌥⌘T~".to_string()),
        "{entries:?}"
    );
}

#[gpui::test]
fn a_tab_menu_command_acts_on_the_tab_clicked(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    // Close on a.txt's tab (the first entry) closes a.txt, though b.txt is the active one.
    right_click_selector(&h, cx, "tab-0");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert!(!open(&h, cx));
    assert_eq!(tab_names(&h, cx), ["b.txt"]);
}

#[gpui::test]
fn close_others_from_a_tab_keeps_that_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-0");
    // Close, Close Others.
    cx.simulate_keystrokes(h.any, "down down enter");
    cx.run_until_parked();
    assert_eq!(tab_names(&h, cx), ["a.txt"]);
}

#[gpui::test]
fn copy_path_from_a_tab_copies_that_tabs_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    h.open(cx, &b);
    right_click_selector(&h, cx, "tab-0");
    // Close, Others, Right, Saved, All, then Copy Path.
    cx.simulate_keystrokes(h.any, "down down down down down down enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(a.to_string_lossy().into_owned())
    );
}

#[gpui::test]
fn close_saved_closes_the_clean_tabs_and_keeps_the_dirty_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    // b.txt is active: type into it.
    h.click(cx, "editor-text");
    cx.simulate_input(h.any, "x");
    right_click_selector(&h, cx, "tab-0");
    // Close, Others, Right, Saved.
    cx.simulate_keystrokes(h.any, "down down down down enter");
    cx.run_until_parked();
    assert_eq!(tab_names(&h, cx), ["b.txt"]);
}

/// A folder with `docs/guide.md`, `src/main.rs`, `A.txt` and `b.txt`, opened.
fn workspace(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    for d in ["src", "docs"] {
        std::fs::create_dir_all(ws.join(d)).unwrap();
    }
    for f in ["src/main.rs", "docs/guide.md", "b.txt", "A.txt"] {
        std::fs::write(ws.join(f), f).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    ws
}

fn selected(h: &Harness, cx: &mut TestAppContext) -> Option<std::path::PathBuf> {
    h.window
        .update(cx, |wb, _, _| {
            wb.explorer
                .as_ref()
                .and_then(|e| e.tree.selected().map(Into::into))
        })
        .unwrap()
}

#[gpui::test]
fn the_explorer_menu_on_a_folder_a_file_and_the_empty_area(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    // Rows: docs/, src/, A.txt, b.txt.
    right_click_selector(&h, cx, "explorer-row-0");
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "New File...",
            "New Folder...",
            "Reveal in Finder ⌥⌘R",
            "|",
            "Find in Folder... ⇧⌥F",
            "|",
            "Cut ⌘X",
            "Copy ⌘C",
            "Paste ⌘V~",
            "|",
            "Copy Path ⌥⌘C",
            "Copy Relative Path ⇧⌥⌘C",
            "|",
            "Rename... Enter",
            "Delete ⌘Backspace",
        ]
    );
    cx.simulate_keystrokes(h.any, "escape");
    right_click_selector(&h, cx, "explorer-row-2");
    assert_eq!(
        menu(&h, cx).unwrap(),
        [
            "Open to the Side ⌃Enter",
            "Reveal in Finder ⌥⌘R",
            "|",
            "Open Timeline",
            "|",
            "Cut ⌘X",
            "Copy ⌘C",
            "|",
            "Copy Path ⌥⌘C",
            "Copy Relative Path ⇧⌥⌘C",
            "|",
            "Rename... Enter",
            "Delete ⌘Backspace",
        ]
    );
    cx.simulate_keystrokes(h.any, "escape");
    // Below the last row: the folder itself, which cannot be renamed or deleted.
    let tree = h.bounds(cx, "explorer-tree").expect("drawn");
    right_click(&h, cx, point(tree.center().x, tree.bottom() - px(10.)));
    assert_eq!(
        menu(&h, cx).unwrap(),
        [
            "New File...",
            "New Folder...",
            "Reveal in Finder ⌥⌘R",
            "|",
            "Find in Folder... ⇧⌥F",
            "|",
            "Paste ⌘V~",
            "|",
            "Copy Path ⌥⌘C",
            "Copy Relative Path ⇧⌥⌘C",
        ]
    );
}

#[gpui::test]
fn a_right_click_on_an_explorer_row_selects_it_and_focus_returns_to_the_tree(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-3");
    assert_eq!(selected(&h, cx), Some(ws.join("b.txt")));
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!open(&h, cx));
    assert!(h.context_true(cx, "filesExplorerFocus"));
}

#[gpui::test]
fn new_file_from_the_explorer_menu_creates_it_in_the_clicked_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-1");
    // src/: New File... opens the inline box inside it.
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    cx.simulate_input(h.any, "new.rs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("src/new.rs").exists());
}

/// `files.openTimeline` is in the Explorer menu only while a timeline provider is registered
/// (1.143.0 WB 19365472: `when: D.and(En.HasResource, Yzo)`, `Yzo` = `timelineHasProvider`,
/// WB 19336237). With `git.enabled: false` the git provider is not.
#[gpui::test]
fn open_timeline_needs_a_timeline_provider(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings
                .set_user(Some(r#"{"git.enabled": false}"#))
                .unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    right_click_selector(&h, cx, "explorer-row-2");
    assert_eq!(
        menu(&h, cx).unwrap(),
        [
            "Open to the Side ⌃Enter",
            "Reveal in Finder ⌥⌘R",
            "|",
            "Cut ⌘X",
            "Copy ⌘C",
            "|",
            "Copy Path ⌥⌘C",
            "Copy Relative Path ⇧⌥⌘C",
            "|",
            "Rename... Enter",
            "Delete ⌘Backspace",
        ]
    );
}

#[gpui::test]
fn copy_path_from_the_explorer_menu_copies_the_rows_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-3");
    // Open to the Side, Reveal in Finder, Open Timeline, Cut, Copy, Copy Path.
    cx.simulate_keystrokes(h.any, "down down down down down down enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(ws.join("b.txt").to_string_lossy().into_owned())
    );
}

/// The Search view with results for `needle`: `main.rs` (1 match) and `notes.md` (2).
fn searched(h: &Harness, cx: &mut TestAppContext) -> std::path::PathBuf {
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    for (f, text) in [
        ("src/main.rs", "fn main() {\n    let needle = 1;\n}\n"),
        ("notes.md", "Needle in a haystack, needle again\n"),
    ] {
        std::fs::write(ws.join(f), text).unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "needle");
    cx.executor()
        .advance_clock(nv_shell::search_view::SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    ws
}

/// The result rows as `name` for files and `  line` for matches.
fn result_rows(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let mut rows = Vec::new();
            for f in &wb.search.as_ref().unwrap().results {
                rows.push(f.path.file_name().unwrap().to_string_lossy().into_owned());
                for m in &f.matches {
                    for _ in &m.ranges {
                        rows.push(format!("  {}", m.line + 1));
                    }
                }
            }
            rows
        })
        .unwrap()
}

#[gpui::test]
fn the_search_menu_on_a_file_row_and_a_match_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    searched(&h, cx);
    // Rows: notes.md, two matches, main.rs, one match.
    assert_eq!(
        result_rows(&h, cx),
        ["notes.md", "  1", "  1", "main.rs", "  2"]
    );
    right_click_selector(&h, cx, "search-row-0");
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "Dismiss ⌘Backspace",
            "Exclude File Type from Search",
            "Include File Type from Search",
            "|",
            "Copy ⌘C",
            "Copy Path ⌥⌘C",
            "Copy All",
            "|",
            "Reveal in Explorer View",
        ]
    );
    cx.simulate_keystrokes(h.any, "escape");
    right_click_selector(&h, cx, "search-row-1");
    assert_eq!(
        menu(&h, cx).unwrap(),
        ["Dismiss ⌘Backspace", "|", "Copy ⌘C", "Copy All"]
    );
}

#[gpui::test]
fn dismiss_removes_the_match_and_then_its_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    searched(&h, cx);
    right_click_selector(&h, cx, "search-row-4");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(
        result_rows(&h, cx),
        ["notes.md", "  1", "  1"],
        "main.rs went with its only match"
    );
    right_click_selector(&h, cx, "search-row-0");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert!(result_rows(&h, cx).is_empty());
}

#[gpui::test]
fn copy_puts_the_match_line_and_the_path_on_the_clipboard(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    // main.rs's match: line 2, column 9.
    right_click_selector(&h, cx, "search-row-4");
    cx.simulate_keystrokes(h.any, "down down enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some("2,9:     let needle = 1;".to_string())
    );
    // The file row's Copy Path (Dismiss, Exclude, Include, Copy, Copy Path).
    right_click_selector(&h, cx, "search-row-3");
    cx.simulate_keystrokes(h.any, "down down down down down enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(ws.join("src/main.rs").to_string_lossy().into_owned())
    );
}

#[gpui::test]
fn exclude_file_type_adds_the_pattern_and_searches_again(cx: &mut TestAppContext) {
    let h = setup(cx);
    searched(&h, cx);
    right_click_selector(&h, cx, "search-row-3");
    cx.simulate_keystrokes(h.any, "down down enter");
    cx.executor()
        .advance_clock(nv_shell::search_view::SEARCH_ON_TYPE_DELAY);
    cx.run_until_parked();
    assert_eq!(result_rows(&h, cx), ["notes.md", "  1", "  1"]);
    let exclude = h
        .window
        .update(cx, |wb, _, cx| {
            wb.search
                .as_ref()
                .unwrap()
                .exclude
                .read(cx)
                .text()
                .to_string()
        })
        .unwrap();
    assert_eq!(exclude, "*.rs");
}

#[gpui::test]
fn new_file_from_the_empty_area_goes_in_the_root_whatever_is_selected(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    // Select src/ (row 1), then right-click below the rows.
    h.click(cx, "explorer-row-1");
    let tree = h.bounds(cx, "explorer-tree").expect("drawn");
    right_click(&h, cx, point(tree.center().x, tree.bottom() - px(10.)));
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    cx.simulate_input(h.any, "root.txt");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("root.txt").exists());
    assert!(!ws.join("src/root.txt").exists());
}

#[gpui::test]
fn find_in_folder_limits_the_search_to_the_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-1");
    // New File, New Folder, Reveal in Finder, Find in Folder.
    cx.simulate_keystrokes(h.any, "down down down down enter");
    cx.run_until_parked();
    let (view, include) = h
        .window
        .update(cx, |wb, _, cx| {
            (
                wb.sidebar_view,
                wb.search
                    .as_ref()
                    .unwrap()
                    .include
                    .read(cx)
                    .text()
                    .to_string(),
            )
        })
        .unwrap();
    assert_eq!(view, nv_shell::search_view::SidebarView::Search);
    assert_eq!(include, "./src");
}

#[gpui::test]
fn the_search_result_keybindings_work_while_the_results_have_the_focus(cx: &mut TestAppContext) {
    let h = setup(cx);
    searched(&h, cx);
    // Clicking the match under main.rs selects it and focuses the list.
    h.click(cx, "search-row-4");
    assert!(h.context_true(cx, "fileMatchOrMatchFocus"));
    assert!(h.context_true(cx, "matchFocus"));
    assert!(!h.context_true(cx, "fileMatchFocus"));
    cx.simulate_keystrokes(h.any, "cmd-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some("2,9:     let needle = 1;".to_string())
    );
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.run_until_parked();
    assert_eq!(result_rows(&h, cx), ["notes.md", "  1", "  1"]);
}

#[gpui::test]
fn the_search_result_keys_are_off_while_an_input_has_the_focus(cx: &mut TestAppContext) {
    let h = setup(cx);
    searched(&h, cx);
    h.click(cx, "search-row-4");
    // Back into the query box.
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    assert!(h.context_true(cx, "searchViewletFocus"));
    assert!(!h.context_true(cx, "fileMatchOrMatchFocus"));
    cx.simulate_keystrokes(h.any, "cmd-backspace");
    cx.run_until_parked();
    assert_eq!(
        result_rows(&h, cx).len(),
        5,
        "cmd-backspace edits the query, it does not dismiss a result"
    );
}

#[gpui::test]
fn shift_alt_f_in_the_explorer_finds_in_the_selected_folder(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    h.click(cx, "explorer-row-1");
    cx.simulate_keystrokes(h.any, "shift-alt-f");
    cx.run_until_parked();
    let include = h
        .window
        .update(cx, |wb, _, cx| {
            wb.search
                .as_ref()
                .unwrap()
                .include
                .read(cx)
                .text()
                .to_string()
        })
        .unwrap();
    assert_eq!(include, "./src");
}

#[gpui::test]
fn copy_and_paste_from_the_explorer_menu_act_on_the_clicked_rows(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-3"); // b.txt
    // Open to the Side, Reveal in Finder, Open Timeline, Cut, Copy.
    cx.simulate_keystrokes(h.any, "down down down down down enter");
    cx.run_until_parked();
    assert!(h.context_true(cx, "fileCopied"));
    right_click_selector(&h, cx, "explorer-row-0"); // docs/
    let entries = menu(&h, cx).unwrap();
    assert!(entries.contains(&"Paste ⌘V".to_string()), "{entries:?}");
    // New File, New Folder, Reveal in Finder, Find in Folder, Cut, Copy, Paste.
    cx.simulate_keystrokes(h.any, "down down down down down down down enter");
    cx.run_until_parked();
    assert!(ws.join("docs/b.txt").is_file() && ws.join("b.txt").is_file());
}

#[gpui::test]
fn cut_from_the_explorer_menu_dims_the_row_until_pasted(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-3");
    // Open to the Side, Reveal in Finder, Open Timeline, Cut.
    cx.simulate_keystrokes(h.any, "down down down down enter");
    cx.run_until_parked();
    assert!(h.bounds(cx, "explorer-cut-3").is_some());
    assert!(h.context_true(cx, "explorerResourceCut"));
}

#[gpui::test]
fn open_to_the_side_from_the_explorer_menu_opens_in_a_new_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("A.txt"));
    right_click_selector(&h, cx, "explorer-row-3");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    let groups = h
        .window
        .update(cx, |wb, _, _| {
            (0..wb.groups.len())
                .map(|g| wb.group_docs(g).len())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(groups, [1, 1]);
    assert_eq!(h.title(cx), "b.txt — ws");
}

/// Opens the Replace row and types the replacement.
fn replace_with(h: &Harness, cx: &mut TestAppContext, text: &'static str) {
    h.click(cx, "search-toggle-replace");
    h.window
        .update(cx, |wb, _, cx| {
            let input = wb.search.as_ref().unwrap().replace.clone();
            input.update(cx, |i, cx| i.set_text(text, cx));
        })
        .unwrap();
    cx.run_until_parked();
}

fn read(ws: &std::path::Path, file: &str) -> String {
    std::fs::read_to_string(ws.join(file)).unwrap()
}

#[gpui::test]
fn replace_replaces_the_selected_match_and_moves_to_the_next(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    replace_with(&h, cx, "XXXX");
    // Rows: notes.md, two matches, main.rs, one match.
    h.click(cx, "search-row-1");
    assert!(h.context_true(cx, "replaceActive"));
    cx.simulate_keystrokes(h.any, "shift-cmd-1");
    cx.run_until_parked();
    // Clicking the match opened notes.md: the unsaved buffer takes the edit.
    assert_eq!(h.text(cx), "XXXX in a haystack, needle again\n");
    assert_eq!(
        read(&ws, "notes.md"),
        "Needle in a haystack, needle again\n"
    );
    assert_eq!(
        read(&ws, "src/main.rs"),
        "fn main() {\n    let needle = 1;\n}\n"
    );
    assert_eq!(
        result_rows(&h, cx),
        ["notes.md", "  1", "main.rs", "  2"],
        "the replaced match leaves the results"
    );
    // The match now selected is the second on that line, which the first one moved.
    cx.simulate_keystrokes(h.any, "shift-cmd-1");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "XXXX in a haystack, XXXX again\n");
    assert_eq!(result_rows(&h, cx), ["main.rs", "  2"]);
}

#[gpui::test]
fn replace_all_in_a_file_replaces_its_matches_only(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    replace_with(&h, cx, "X");
    h.click(cx, "search-row-0"); // the notes.md row
    cx.simulate_keystrokes(h.any, "shift-cmd-enter");
    cx.run_until_parked();
    assert_eq!(read(&ws, "notes.md"), "X in a haystack, X again\n");
    assert_eq!(
        read(&ws, "src/main.rs"),
        "fn main() {\n    let needle = 1;\n}\n"
    );
    assert_eq!(result_rows(&h, cx), ["main.rs", "  2"]);
}

#[gpui::test]
fn replace_edits_an_open_editors_buffer_not_the_file(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    h.open(cx, &ws.join("src/main.rs"));
    // Opening the file moved the focus; the search is the same.
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    replace_with(&h, cx, "X");
    h.click(cx, "search-row-4");
    cx.simulate_keystrokes(h.any, "shift-cmd-1");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "fn main() {\n    let X = 1;\n}\n");
    assert!(h.edited(cx));
    assert_eq!(
        read(&ws, "src/main.rs"),
        "fn main() {\n    let needle = 1;\n}\n"
    );
}

/// Replace All in a file is one undo step in an open editor.
#[gpui::test]
fn replace_all_in_a_file_is_one_undo_step(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    h.open(cx, &ws.join("notes.md"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    replace_with(&h, cx, "X");
    h.click(cx, "search-row-0"); // the notes.md row
    cx.simulate_keystrokes(h.any, "shift-cmd-enter");
    cx.run_until_parked();
    assert_eq!(h.text(cx), "X in a haystack, X again\n");
    h.window
        .update(cx, |wb, window, cx| wb.focus_active_editor(window, cx))
        .unwrap();
    cx.simulate_keystrokes(h.any, "cmd-z");
    assert_eq!(
        h.text(cx),
        "Needle in a haystack, needle again\n",
        "both matches come back with one undo"
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-z");
    assert_eq!(h.text(cx), "X in a haystack, X again\n");
}

/// A file that changed on disk after the search: the matches that are no longer where they
/// were are left alone, nothing is written, and their rows stay in the results.
#[gpui::test]
fn replace_in_a_file_changed_since_the_search_leaves_it_and_its_rows_alone(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    replace_with(&h, cx, "X");
    let changed = "a new first line\nNeedle in a haystack, needle again\n";
    std::fs::write(ws.join("notes.md"), changed).unwrap();
    h.click(cx, "search-row-0"); // the notes.md row
    cx.simulate_keystrokes(h.any, "shift-cmd-enter");
    cx.run_until_parked();
    assert_eq!(read(&ws, "notes.md"), changed);
    assert_eq!(
        result_rows(&h, cx),
        ["notes.md", "  1", "  1", "main.rs", "  2"],
        "nothing was replaced: nothing is dismissed"
    );
}

/// A replace that fails (the file is gone) says so and keeps the row.
#[gpui::test]
fn a_failed_replace_keeps_the_row_and_says_why(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    replace_with(&h, cx, "X");
    std::fs::remove_file(ws.join("notes.md")).unwrap();
    h.click(cx, "search-row-0");
    cx.simulate_keystrokes(h.any, "shift-cmd-enter");
    cx.run_until_parked();
    assert_eq!(
        result_rows(&h, cx),
        ["notes.md", "  1", "  1", "main.rs", "  2"]
    );
    let error = h
        .window
        .update(cx, |wb, _, _| wb.search.as_ref().unwrap().error.clone())
        .unwrap();
    assert!(error.is_some(), "the failure is shown");
    assert_eq!(
        read(&ws, "src/main.rs"),
        "fn main() {\n    let needle = 1;\n}\n"
    );
}

#[gpui::test]
fn the_replace_keys_do_nothing_while_replace_is_closed(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    h.click(cx, "search-row-4");
    assert!(!h.context_true(cx, "replaceActive"));
    cx.simulate_keystrokes(h.any, "shift-cmd-1");
    cx.run_until_parked();
    assert_eq!(
        read(&ws, "src/main.rs"),
        "fn main() {\n    let needle = 1;\n}\n"
    );
    assert_eq!(result_rows(&h, cx).len(), 5);
}

#[gpui::test]
fn the_search_menu_offers_replace_when_replace_is_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    replace_with(&h, cx, "X");
    right_click_selector(&h, cx, "search-row-0");
    let entries = menu(&h, cx).unwrap();
    assert_eq!(&entries[..2], ["Replace All ⇧⌘1", "Dismiss ⌘Backspace"]);
    cx.simulate_keystrokes(h.any, "escape");
    right_click_selector(&h, cx, "search-row-4");
    let entries = menu(&h, cx).unwrap();
    assert_eq!(&entries[..2], ["Replace ⇧⌘1", "Dismiss ⌘Backspace"]);
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(read(&ws, "src/main.rs"), "fn main() {\n    let X = 1;\n}\n");
}

fn show_panel(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, window, cx| wb.show_panel(window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// A point in the panel's title bar clear of the tabs and the buttons.
fn panel_title_gap(h: &Harness, cx: &mut TestAppContext) -> Point<gpui::Pixels> {
    let title = h.bounds(cx, "panel-title").expect("the panel is shown");
    point(title.right() - px(200.), title.center().y)
}

fn panel_tabs(h: &Harness, cx: &mut TestAppContext) -> Vec<&'static str> {
    ["problems", "output", "debug-console", "terminal", "ports"]
        .into_iter()
        .filter(|key| h.bounds(cx, format!("panel-tab-{key}").leak()).is_some())
        .collect()
}

fn panel_view(h: &Harness, cx: &mut TestAppContext) -> &'static str {
    h.window.update(cx, |wb, _, _| wb.panel_view.key()).unwrap()
}

const VIEW_TOGGLES: [&str; 5] = [
    "✓ Problems",
    "✓ Output",
    "✓ Debug Console",
    "✓ Terminal",
    "✓ Ports",
];

#[gpui::test]
fn the_panel_title_menu_checks_the_shown_views_and_offers_hide_panel(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    let at = panel_title_gap(&h, cx);
    right_click(&h, cx, at);
    let mut expected: Vec<&str> = VIEW_TOGGLES.to_vec();
    expected.extend(["|", "Hide Panel"]);
    assert_eq!(menu(&h, cx).expect("a menu opened"), expected);
}

#[gpui::test]
fn the_panel_tab_menu_starts_with_hiding_that_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    right_click_selector(&h, cx, "panel-tab-output");
    let mut expected = vec!["Hide 'Output'", "|"];
    expected.extend(VIEW_TOGGLES);
    expected.extend(["|", "Hide Panel"]);
    assert_eq!(menu(&h, cx).expect("a menu opened"), expected);
    assert_eq!(
        panel_view(&h, cx),
        "terminal",
        "a right click does not switch views"
    );
}

#[gpui::test]
fn the_panel_tab_menu_is_anchored_at_the_bottom_centre_of_the_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    // A short window, so the panel (a third of the height) is too low for the menu to fit
    // below its tabs.
    gpui::VisualTestContext::from_window(h.any, cx)
        .simulate_resize(gpui::size(px(900.0), px(400.0)));
    cx.run_until_parked();
    show_panel(&h, cx);
    right_click_selector(&h, cx, "panel-tab-output");
    let tab = h.bounds(cx, "panel-tab-item-output").expect("drawn");
    let menu = h.bounds(cx, "context-menu-0").expect("drawn");
    assert_eq!(menu.origin.x, tab.center().x);
    // The panel is at the bottom of the window: there is no room below the tab, so the menu
    // opens above the anchor, which is the tab's bottom edge.
    assert_eq!(menu.bottom(), tab.bottom());
}

#[gpui::test]
fn unchecking_a_view_hides_its_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    let at = panel_title_gap(&h, cx);
    right_click(&h, cx, at);
    cx.simulate_keystrokes(h.any, "down enter"); // Problems
    cx.run_until_parked();
    assert_eq!(
        panel_tabs(&h, cx),
        ["output", "debug-console", "terminal", "ports"]
    );
    right_click(&h, cx, at);
    assert_eq!(menu(&h, cx).unwrap()[0], "Problems");
    // Checking it again brings the tab back and shows the view.
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(panel_tabs(&h, cx).len(), 5);
    assert_eq!(panel_view(&h, cx), "problems");
}

#[gpui::test]
fn hide_from_a_tab_menu_hides_that_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    right_click_selector(&h, cx, "panel-tab-ports");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(
        panel_tabs(&h, cx),
        ["problems", "output", "debug-console", "terminal"]
    );
}

#[gpui::test]
fn the_last_shown_view_cannot_be_hidden(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    for key in ["problems", "output", "debug-console", "ports"] {
        right_click_selector(&h, cx, format!("panel-tab-{key}").leak());
        cx.simulate_keystrokes(h.any, "down enter");
        cx.run_until_parked();
    }
    assert_eq!(panel_tabs(&h, cx), ["terminal"]);
    right_click_selector(&h, cx, "panel-tab-terminal");
    let entries = menu(&h, cx).unwrap();
    assert_eq!(entries[0], "Hide 'Terminal'~");
    assert!(entries.contains(&"✓ Terminal~".to_string()), "{entries:?}");
}

/// `CompositeBar.showContextMenu`: the tab's row reads `Hide '{0}'` while the view is pinned
/// (off when it is the last pinned one) and `Keep '{0}'`, always on, when it is not.
#[gpui::test]
fn the_tab_menu_of_an_unpinned_active_view_offers_keep(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    right_click_selector(&h, cx, "panel-tab-terminal");
    cx.simulate_keystrokes(h.any, "down enter"); // Hide 'Terminal'; its tab stays while active
    cx.run_until_parked();
    right_click_selector(&h, cx, "panel-tab-terminal");
    let entries = menu(&h, cx).expect("a menu opened");
    assert_eq!(entries[0], "Keep 'Terminal'");
    assert!(entries.contains(&"Terminal".to_string()), "{entries:?}");
    // The other tabs still offer Hide, on.
    cx.simulate_keystrokes(h.any, "escape");
    right_click_selector(&h, cx, "panel-tab-output");
    assert_eq!(menu(&h, cx).unwrap()[0], "Hide 'Output'");
    cx.simulate_keystrokes(h.any, "escape");
    // Keep pins it again.
    right_click_selector(&h, cx, "panel-tab-terminal");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb
                .panel_pinned(nv_shell::panel::PanelView::Terminal))
            .unwrap()
    );
    h.click(cx, "panel-tab-output");
    assert_eq!(panel_tabs(&h, cx).len(), 5, "still shown: it is pinned");
}

/// With one pinned view left, an unpinned tab that is shown still offers Keep, and the
/// pinned one's Hide is off.
#[gpui::test]
fn keep_stays_on_when_one_view_is_pinned(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    for key in ["problems", "output", "debug-console", "ports"] {
        right_click_selector(&h, cx, format!("panel-tab-{key}").leak());
        cx.simulate_keystrokes(h.any, "down enter");
        cx.run_until_parked();
    }
    h.click(cx, "panel-tab-terminal");
    h.window
        .update(cx, |wb, window, cx| {
            wb.toggle_panel_view(nv_shell::panel::PanelView::Ports, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    // Ports is shown but unpinned.
    right_click_selector(&h, cx, "panel-tab-ports");
    assert_eq!(menu(&h, cx).unwrap()[0], "Keep 'Ports'");
    cx.simulate_keystrokes(h.any, "escape");
    right_click_selector(&h, cx, "panel-tab-terminal");
    assert_eq!(menu(&h, cx).unwrap()[0], "Hide 'Terminal'~");
}

#[gpui::test]
fn hiding_the_active_view_keeps_its_tab_until_another_is_chosen(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    right_click_selector(&h, cx, "panel-tab-terminal");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(panel_tabs(&h, cx).len(), 5, "the active view stays");
    h.click(cx, "panel-tab-output");
    assert_eq!(
        panel_tabs(&h, cx),
        ["problems", "output", "debug-console", "ports"]
    );
}

#[gpui::test]
fn hide_panel_from_the_menu_hides_the_panel(cx: &mut TestAppContext) {
    let h = setup(cx);
    show_panel(&h, cx);
    let at = panel_title_gap(&h, cx);
    right_click(&h, cx, at);
    cx.simulate_keystrokes(h.any, "end enter");
    cx.run_until_parked();
    assert!(h.bounds(cx, "panel-title").is_none());
}

// ---- Wave G3: robustness ----

/// VS Code's menu uses only its own keys (the arrows, Enter, Escape, ...); a shortcut goes
/// on to the keybinding service as ever.
#[gpui::test]
fn shortcuts_keep_working_while_a_menu_is_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-0");
    let sidebar = |h: &Harness, cx: &mut TestAppContext| {
        h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap()
    };
    assert!(sidebar(&h, cx));
    cx.simulate_keystrokes(h.any, "cmd-b");
    cx.run_until_parked();
    assert!(!sidebar(&h, cx), "cmd-b toggled the sidebar");
    assert!(open(&h, cx), "and the menu is still there");
    // The menu still has the keys of its own.
    cx.simulate_keystrokes(h.any, "down down");
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!open(&h, cx));
}

/// Cmd+W is a shortcut like any other: it closes the active editor, and when that is the
/// tab the menu is about, the menu goes with it.
#[gpui::test]
fn cmd_w_with_a_tab_menu_open_closes_the_active_editor_and_that_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-1"); // b.txt is the active one
    cx.simulate_keystrokes(h.any, "cmd-w");
    cx.run_until_parked();
    assert_eq!(tab_names(&h, cx), ["a.txt"]);
    assert!(!open(&h, cx), "its target is gone");
}

/// A key the menu does not use never lands in the editor under it.
#[gpui::test]
fn a_typed_key_does_not_reach_the_editor_under_a_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert!(open(&h, cx));
    cx.simulate_keystrokes(h.any, "x y z");
    assert_eq!(h.text(cx), "hello\n");
    assert!(open(&h, cx));
}

#[gpui::test]
fn closing_the_tab_under_a_tab_menu_closes_the_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-1");
    assert!(open(&h, cx));
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.closeActiveEditor", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(tab_names(&h, cx), ["a.txt"]);
    assert!(!open(&h, cx));
}

#[gpui::test]
fn deleting_the_entry_under_an_explorer_menu_closes_the_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-3"); // b.txt
    assert!(open(&h, cx));
    std::fs::remove_file(ws.join("b.txt")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.files.action.refreshFilesExplorer", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!open(&h, cx));
}

#[gpui::test]
fn new_search_results_close_the_menu_over_the_old_ones(cx: &mut TestAppContext) {
    let h = setup(cx);
    searched(&h, cx);
    right_click_selector(&h, cx, "search-row-1");
    assert!(open(&h, cx));
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("search.action.refreshSearchResults", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!open(&h, cx));
}

#[gpui::test]
fn a_menu_stays_while_its_target_does(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-3");
    std::fs::write(ws.join("new.txt"), "").unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.files.action.refreshFilesExplorer", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(
        open(&h, cx),
        "another entry appearing is no reason to close it"
    );
}

#[gpui::test]
fn a_menu_entry_can_be_clicked_with_the_mouse(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    // The release of the click that opened the menu runs nothing; items take clicks after.
    cx.executor()
        .advance_clock(nv_widgets::context_menu::MOUSE_UP_ARM_DELAY * 2);
    cx.run_until_parked();
    // Change All Occurrences, a separator, Cut, Copy, Paste, a separator, Command Palette.
    h.click(cx, "context-menu-item-0-6");
    cx.run_until_parked();
    assert!(!open(&h, cx));
    assert!(
        h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap(),
        "the Command Palette opened"
    );
}

fn outline_after_down(h: &Harness, cx: &mut TestAppContext) -> bool {
    open_a_file(h, cx, "hello\n");
    let at = editor_click_point(h, cx);
    right_click(h, cx, at);
    cx.simulate_keystrokes(h.any, "down");
    assert!(h.bounds(cx, "context-menu-item-0-0").is_some());
    h.bounds(cx, "context-menu-outline-0-0").is_some()
}

#[gpui::test]
fn a_theme_with_a_selection_border_gets_the_keyboard_outline(cx: &mut TestAppContext) {
    // The app's default, Dark 2026, defines menu.selectionBorder.
    let h = setup(cx);
    assert!(outline_after_down(&h, cx));
}

#[gpui::test]
fn dark_modern_has_no_selection_outline_not_a_magenta_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |_, _, cx| {
            cx.set_global(nv_shell::globals::ThemeGlobal(std::sync::Arc::new(
                nv_theme::Theme::dark_modern(),
            )))
        })
        .unwrap();
    assert!(
        !outline_after_down(&h, cx),
        "Dark Modern defines no menu.selectionBorder"
    );
}

#[gpui::test]
fn every_menu_colour_the_theme_defines_is_found(cx: &mut TestAppContext) {
    let h = setup(cx);
    let missing: Vec<&str> = [
        "menu.background",
        "menu.foreground",
        "menu.selectionBackground",
        "menu.selectionForeground",
        "menu.separatorBackground",
        "menu.border",
        "disabledForeground",
    ]
    .into_iter()
    .filter(|key| {
        h.window
            .update(cx, |_, _, cx| {
                cx.global::<nv_shell::globals::ThemeGlobal>()
                    .0
                    .color(key)
                    .is_none()
            })
            .unwrap()
    })
    .collect();
    assert!(missing.is_empty(), "magenta fallbacks for {missing:?}");
}

#[gpui::test]
fn a_right_click_on_the_explorer_with_no_folder_opens_no_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    let pane = h
        .bounds(cx, "explorer")
        .expect("the no-folder Explorer is drawn");
    right_click(&h, cx, point(pane.center().x, pane.bottom() - px(20.)));
    assert!(!open(&h, cx));
    right_click_selector(&h, cx, "explorer-folder-header");
    assert!(!open(&h, cx));
}

#[gpui::test]
fn an_empty_folder_gets_the_root_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("empty");
    std::fs::create_dir_all(&ws).unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(ws, window, cx))
        .unwrap();
    cx.run_until_parked();
    let tree = h.bounds(cx, "explorer-tree").expect("drawn");
    right_click(&h, cx, point(tree.center().x, tree.origin.y + px(20.)));
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "New File...",
            "New Folder...",
            "Reveal in Finder ⌥⌘R",
            "|",
            "Find in Folder... ⇧⌥F",
            "|",
            "Paste ⌘V~",
            "|",
            "Copy Path ⌥⌘C",
            "Copy Relative Path ⇧⌥⌘C",
        ]
    );
}

/// `TextInputActionsProvider`: Undo, Redo | Cut, Copy, Paste | Select All, VS Code's labels
/// and keybindings, nothing disabled.
const INPUT_MENU: [&str; 8] = [
    "Undo ⌘Z",
    "Redo ⇧⌘Z",
    "|",
    "Cut ⌘X",
    "Copy ⌘C",
    "Paste ⌘V",
    "|",
    "Select All ⌘A",
];

fn input_text(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, cx| {
            wb.search
                .as_ref()
                .unwrap()
                .query
                .read(cx)
                .text()
                .to_string()
        })
        .unwrap()
}

/// Presses Down `n` times in the open menu and Enter.
fn pick(h: &Harness, cx: &mut TestAppContext, n: usize) {
    for _ in 0..n {
        cx.simulate_keystrokes(h.any, "down");
    }
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
}

#[gpui::test]
fn a_search_input_has_vs_codes_text_input_menu_and_its_entries_act_on_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "hello world");
    right_click_selector(&h, cx, "search-input");
    assert_eq!(menu(&h, cx).expect("a menu opened"), INPUT_MENU);
    // Select All, then Cut: the text goes to the clipboard.
    pick(&h, cx, 6);
    assert!(!open(&h, cx));
    right_click_selector(&h, cx, "search-input");
    pick(&h, cx, 3); // Undo, Redo, Cut
    assert_eq!(input_text(&h, cx), "");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("hello world")
    );
    // Paste puts it back; Undo takes it away again; Redo returns it.
    right_click_selector(&h, cx, "search-input");
    pick(&h, cx, 5);
    assert_eq!(input_text(&h, cx), "hello world");
    right_click_selector(&h, cx, "search-input");
    pick(&h, cx, 1);
    assert_eq!(input_text(&h, cx), "");
    right_click_selector(&h, cx, "search-input");
    pick(&h, cx, 2);
    assert_eq!(input_text(&h, cx), "hello world");
    // Copy leaves the text.
    right_click_selector(&h, cx, "search-input");
    pick(&h, cx, 4);
    assert_eq!(input_text(&h, cx), "hello world");
}

#[gpui::test]
fn the_menu_returns_the_focus_to_the_input_it_was_opened_on(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "abc");
    right_click_selector(&h, cx, "search-input");
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_input(h.any, "def");
    assert_eq!(input_text(&h, cx), "abcdef");
}

#[gpui::test]
fn the_explorer_inline_edit_box_gets_the_text_input_menu_and_keeps_editing(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-1");
    cx.simulate_keystrokes(h.any, "down enter"); // New File... in src/
    cx.run_until_parked();
    cx.simulate_input(h.any, "half");
    right_click_selector(&h, cx, "explorer-edit");
    assert_eq!(
        menu(&h, cx).expect("the text input's menu, not the Explorer's"),
        INPUT_MENU
    );
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_keystrokes(h.any, "end");
    cx.simulate_input(h.any, "-done.rs");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert!(ws.join("src/half-done.rs").exists(), "the edit went on");
}

/// A pointer above the text line (in the input's padding) keeps its x: the caret goes to the
/// character there, not to the start. (Below it the box's message covers the padding; the
/// widget's own test covers that side.)
#[gpui::test]
fn a_right_click_above_the_text_sets_the_caret_by_x(cx: &mut TestAppContext) {
    let h = setup(cx);
    workspace(&h, cx);
    right_click_selector(&h, cx, "explorer-row-1");
    cx.simulate_keystrokes(h.any, "down enter"); // New File... in src/
    cx.run_until_parked();
    cx.simulate_input(h.any, "abcdefgh");
    let edit = h.bounds(cx, "explorer-edit").expect("drawn");
    // Just inside the visible part of the text (the box is narrow in this layout).
    right_click(&h, cx, point(edit.left() + px(16.), edit.top() - px(2.)));
    assert!(menu(&h, cx).is_some(), "the input's menu opened");
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_input(h.any, "X");
    let typed = h
        .window
        .update(cx, |wb, _, cx| {
            let e = wb.explorer.as_ref()?.edit.as_ref()?;
            Some(e.input.read(cx).text().to_string())
        })
        .unwrap()
        .unwrap_or_default();
    assert!(
        typed.contains('X') && !typed.starts_with('X'),
        "caret at the pointer, not at the start: {typed:?}"
    );
}

#[gpui::test]
fn the_command_palette_input_gets_the_text_input_menu_and_stays_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    cx.simulate_input(h.any, "zoom");
    right_click_selector(&h, cx, "palette-input");
    assert_eq!(menu(&h, cx).expect("a menu opened"), INPUT_MENU);
    pick(&h, cx, 6); // Select All
    right_click_selector(&h, cx, "palette-input");
    pick(&h, cx, 3); // Cut
    assert!(
        h.bounds(cx, "palette-input").is_some(),
        "the palette is still open"
    );
    cx.simulate_input(h.any, "view");
    right_click_selector(&h, cx, "palette-input");
    pick(&h, cx, 5); // Paste
    let text = h
        .window
        .update(cx, |wb, _, cx| {
            wb.quick.as_ref().map(|q| q.picker.read(cx).query(cx))
        })
        .unwrap();
    assert_eq!(text.as_deref(), Some("view>zoom"));
}

#[gpui::test]
fn the_find_widget_inputs_get_the_text_input_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    cx.simulate_keystrokes(h.any, "cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "wor");
    right_click_selector(&h, cx, "find-input");
    assert_eq!(menu(&h, cx).expect("a menu opened"), INPUT_MENU);
    cx.simulate_keystrokes(h.any, "escape");
    // The Replace input too (Cmd+Alt+F opens it).
    cx.simulate_keystrokes(h.any, "alt-cmd-f");
    cx.run_until_parked();
    right_click_selector(&h, cx, "replace-input");
    assert_eq!(menu(&h, cx).expect("a menu opened"), INPUT_MENU);
}

#[gpui::test]
fn the_input_menu_closes_when_its_input_goes_away(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    right_click_selector(&h, cx, "explorer-row-1");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    right_click_selector(&h, cx, "explorer-edit");
    assert!(open(&h, cx));
    h.window
        .update(cx, |wb, _, cx| {
            wb.explorer.as_mut().unwrap().edit = None;
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!open(&h, cx), "the edit box is gone, so is its menu");
    // The focus went to a live target, not to the dropped box: the editor takes the keys.
    cx.simulate_input(h.any, "Z");
    assert!(h.text(cx).starts_with('Z'), "{:?}", h.text(cx));
}

/// A key the menu does not use moves the focus off the menu inside one dispatch: the next
/// thing is to hand it back, so the key goes to the menu, not to what is under it.
#[gpui::test]
fn a_shortcut_under_a_menu_whose_focus_was_lost_takes_it_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert!(open(&h, cx));
    let had_it = h
        .any
        .update(cx, |root, window, cx| {
            let wb = root.downcast::<nv_shell::Workbench>().ok().unwrap();
            // Something else has the focus right now (its focus-out has not run yet).
            let editor = wb.read(cx).active_view().unwrap().focus_handle(cx);
            window.focus(&editor, cx);
            let ev = gpui::KeystrokeEvent {
                keystroke: gpui::Keystroke::parse("x").unwrap(),
                action: None,
                context_stack: Vec::new(),
            };
            nv_shell::keys::handle_keystroke(&ev, window, cx);
            wb.read(cx).context_menu_focused(window, cx)
        })
        .unwrap();
    assert!(had_it, "the menu holds the focus again");
}

#[gpui::test]
fn a_menu_over_an_empty_search_view_does_not_open(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    let view = h.bounds(cx, "search-view").expect("drawn");
    right_click(&h, cx, point(view.center().x, view.bottom() - px(20.)));
    assert!(!open(&h, cx));
}

#[gpui::test]
fn right_clicking_blank_search_space_offers_copy_all_when_there_are_results(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    searched(&h, cx);
    let view = h.bounds(cx, "search-view").expect("drawn");
    right_click(&h, cx, point(view.center().x, view.bottom() - px(20.)));
    // `search.action.remove` has no `when` in `MenuId.SearchContext`; with no result row
    // focused (the tree's focus keys are reset) the menu is Dismiss and Copy All.
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        ["Dismiss ⌘Backspace", "|", "Copy All"]
    );
}

#[gpui::test]
fn a_right_click_elsewhere_while_a_menu_is_open_reaches_what_is_under_it(cx: &mut TestAppContext) {
    // The block under the menu takes the press; the menu goes and the press is replayed.
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-0");
    right_click_selector(&h, cx, "tab-1");
    let entries = menu(&h, cx).expect("the second tab's menu");
    assert_eq!(entries[0], "Close ⌘W");
    // The two tabs' menus have the same entries: what shows which one is open is what Close
    // closes. It is the second tab's, a.txt stays.
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert_eq!(tab_names(&h, cx), ["a.txt"]);
}

/// A surface with no menu of its own: the press closes the menu and goes there, which opens
/// nothing.
#[gpui::test]
fn a_right_click_on_a_surface_without_a_menu_only_closes_the_open_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    right_click_selector(&h, cx, "tab-0");
    assert!(open(&h, cx));
    // (The status bar has a menu of its own since P7B-T11; a title bar button has none.)
    right_click_selector(&h, cx, "title-back");
    assert!(!open(&h, cx), "closed, and a title bar button has no menu");
    assert_eq!(tab_names(&h, cx), ["a.txt", "b.txt"]);
}

/// A press waiting to replay belongs to the menu that took it: opening another menu first
/// drops it, so it cannot fire later at an old position.
#[gpui::test]
fn a_menu_opening_drops_a_press_waiting_to_replay(cx: &mut TestAppContext) {
    let h = setup(cx);
    two_tabs(&h, cx);
    let press = gpui::MouseDownEvent {
        button: MouseButton::Right,
        position: point(px(300.), px(300.)),
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    };
    // Queue the press and open the menu in one update: no frame is drawn in between, which
    // would hand the press over to its replay before the menu opens.
    h.window
        .update(cx, |wb, window, cx| {
            wb.queue_replay_press(press);
            assert!(wb.replay_pending());
            wb.show_tab_context_menu(0, 0, point(px(40.), px(40.)), window, cx);
        })
        .unwrap();
    assert!(open(&h, cx));
    assert!(!h.window.update(cx, |wb, _, _| wb.replay_pending()).unwrap());
    // Nothing replays once the frame is drawn: the menu is still the only thing open.
    cx.run_until_parked();
    assert!(open(&h, cx));
}

/// While a menu is open nothing outside it hovers: the pointer on a dirty pinned tab's
/// button does not swap its glyph until the menu is gone.
#[gpui::test]
fn hover_outside_an_open_menu_is_blocked(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello\n");
    cx.simulate_input(h.any, "x");
    h.window
        .update(cx, |wb, window, cx| {
            wb.run_command("workbench.action.pinEditor", window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "tab-pinned-dirty-glyph-0").is_some());
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    assert!(open(&h, cx));
    let button = h.bounds(cx, "tab-close-0").expect("drawn").center();
    let away = point(px(700.), px(500.));
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(away, None, Modifiers::none());
    vcx.simulate_mouse_move(button, None, Modifiers::none());
    vcx.run_until_parked();
    assert!(
        h.bounds(cx, "tab-pinned-dirty-glyph-0").is_some(),
        "no hover under the block"
    );
    // Once the menu is gone the same pointer position hovers.
    cx.simulate_keystrokes(h.any, "escape");
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(away, None, Modifiers::none());
    vcx.simulate_mouse_move(button, None, Modifiers::none());
    vcx.run_until_parked();
    assert!(h.bounds(cx, "tab-pin-glyph-0").is_some());
}

/// The wheel outside an open menu scrolls nothing; it does once the menu is gone.
#[gpui::test]
fn the_wheel_outside_an_open_menu_scrolls_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    for i in 0..200 {
        std::fs::write(ws.join(format!("f{i:03}.txt")), "").unwrap();
    }
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    let first = h.bounds(cx, "explorer-row-0").expect("drawn");
    right_click_selector(&h, cx, "explorer-row-0");
    assert!(open(&h, cx));
    let tree = h.bounds(cx, "explorer-tree").expect("drawn");
    let wheel = |h: &Harness, cx: &mut TestAppContext| {
        let vcx = &mut VisualTestContext::from_window(h.any, cx);
        vcx.simulate_event(gpui::ScrollWheelEvent {
            position: point(tree.center().x, tree.bottom() - px(30.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-300.))),
            modifiers: Modifiers::none(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        vcx.run_until_parked();
    };
    wheel(&h, cx);
    assert_eq!(
        h.bounds(cx, "explorer-row-0"),
        Some(first),
        "nothing scrolled under the menu"
    );
    cx.simulate_keystrokes(h.any, "escape");
    wheel(&h, cx);
    assert_ne!(
        h.bounds(cx, "explorer-row-0"),
        Some(first),
        "it scrolls now"
    );
}

#[gpui::test]
fn path_shortcuts_in_the_explorer_act_on_the_selected_row(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("A.txt"));
    cx.simulate_keystrokes(h.any, "shift-cmd-e");
    cx.run_until_parked();
    // The tree has the focus; the editor shows A.txt. Select b.txt with the keyboard.
    cx.simulate_keystrokes(h.any, "end");
    assert_eq!(selected(&h, cx), Some(ws.join("b.txt")));
    cx.simulate_keystrokes(h.any, "alt-cmd-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(ws.join("b.txt").to_string_lossy().into_owned()),
        "the row, not the editor's file"
    );
    cx.simulate_keystrokes(h.any, "shift-alt-cmd-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some("b.txt".to_string())
    );
}

#[gpui::test]
fn path_shortcuts_in_the_search_results_act_on_the_selected_result(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = searched(&h, cx);
    h.open(cx, &ws.join("src/main.rs"));
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    h.click(cx, "search-row-0"); // the notes.md file row
    assert!(h.context_true(cx, "fileMatchFocus"));
    cx.simulate_keystrokes(h.any, "alt-cmd-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(ws.join("notes.md").to_string_lossy().into_owned())
    );
}

/// A folder the owner cannot write: Paste, New File, Cut and Rename are greyed
/// (`explorerResourceReadonly`, from the real permissions); a writable one has them on.
#[cfg(unix)]
#[gpui::test]
fn the_explorer_menu_of_a_read_only_folder_greys_paste(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.explorer_take(Some(ws.join("b.txt")), false, cx)
        })
        .unwrap();
    right_click_selector(&h, cx, "explorer-row-1"); // src/
    assert!(menu(&h, cx).unwrap().contains(&"Paste ⌘V".to_string()));
    cx.simulate_keystrokes(h.any, "escape");
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o555)).unwrap();
    right_click_selector(&h, cx, "explorer-row-0"); // docs/
    let entries = menu(&h, cx).expect("a menu opened");
    std::fs::set_permissions(ws.join("docs"), std::fs::Permissions::from_mode(0o755)).unwrap();
    for greyed in ["New File...~", "Cut ⌘X~", "Paste ⌘V~", "Rename... Enter~"] {
        assert!(
            entries.contains(&greyed.to_string()),
            "{greyed}: {entries:?}"
        );
    }
}

/// The input's own window shows its menu, not the window that was active last.
#[gpui::test]
fn a_text_input_menu_opens_in_the_window_of_the_input(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    // Another window takes over as the active workbench (a keystroke there does).
    let other = cx.add_window(nv_shell::Workbench::new);
    cx.simulate_keystrokes(other.into(), "cmd-b");
    right_click_selector(&h, cx, "palette-input");
    assert!(open(&h, cx), "the menu opened over the input it is about");
    assert!(
        !other.update(cx, |wb, _, _| wb.context_menu_open()).unwrap(),
        "and not in the other window"
    );
}

/// A shortcut under an input's menu that moves the focus elsewhere: what the input's host
/// does on blur runs when the menu is gone (it was held back while the menu had the focus).
#[gpui::test]
fn a_focus_moving_shortcut_under_the_explorer_edit_menu_commits_the_name(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    right_click_selector(&h, cx, "explorer-row-1");
    cx.simulate_keystrokes(h.any, "down enter"); // New File... in src/
    cx.run_until_parked();
    cx.simulate_input(h.any, "half.rs");
    right_click_selector(&h, cx, "explorer-edit");
    assert!(open(&h, cx));
    cx.simulate_keystrokes(h.any, "cmd-1"); // Focus the first editor group
    cx.run_until_parked();
    assert!(!open(&h, cx));
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the shortcut put the focus on the editor"
    );
    assert!(
        ws.join("src/half.rs").exists(),
        "the blur committed the name"
    );
    let editing = h
        .window
        .update(cx, |wb, _, _| wb.explorer.as_ref().unwrap().edit.is_some())
        .unwrap();
    assert!(!editing, "the box is closed");
}

#[gpui::test]
fn a_focus_moving_shortcut_under_the_explorer_edit_menu_cancels_an_invalid_name(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let ws = workspace(&h, cx);
    h.open(cx, &ws.join("b.txt"));
    right_click_selector(&h, cx, "explorer-row-1");
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    cx.simulate_input(h.any, "main.rs"); // exists in src/
    right_click_selector(&h, cx, "explorer-edit");
    cx.simulate_keystrokes(h.any, "cmd-1");
    cx.run_until_parked();
    let editing = h
        .window
        .update(cx, |wb, _, _| wb.explorer.as_ref().unwrap().edit.is_some())
        .unwrap();
    assert!(!editing, "a name that is not valid is dropped");
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the shortcut put the focus on the editor"
    );
}

#[gpui::test]
fn a_focus_moving_shortcut_under_the_palette_input_menu_closes_the_palette(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello\n");
    cx.simulate_keystrokes(h.any, "shift-cmd-p");
    cx.run_until_parked();
    right_click_selector(&h, cx, "palette-input");
    assert!(open(&h, cx));
    cx.simulate_keystrokes(h.any, "cmd-1");
    cx.run_until_parked();
    assert!(!open(&h, cx));
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the shortcut put the focus on the editor"
    );
    assert!(
        h.bounds(cx, "palette-input").is_none(),
        "the palette closed as it does on any blur"
    );
}

/// A menu that replaces an input's menu (a shortcut can open one under it) goes through the
/// normal close: the input gets the focus back, and nothing is left holding a dropped menu's
/// focus when the new menu has nothing to show.
#[gpui::test]
fn a_menu_replacing_an_input_menu_closes_it_properly(cx: &mut TestAppContext) {
    let h = setup(cx);
    cx.simulate_keystrokes(h.any, "shift-cmd-f");
    cx.run_until_parked();
    cx.simulate_input(h.any, "abc");
    right_click_selector(&h, cx, "search-input");
    assert!(open(&h, cx));
    h.window
        .update(cx, |wb, window, cx| wb.show_empty_context_menu(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(!open(&h, cx), "nothing to show, nothing open");
    cx.simulate_input(h.any, "def");
    assert_eq!(
        input_text(&h, cx),
        "abcdef",
        "the input has the focus again"
    );
}
