//! Right-click menus: the editor's, the tab's, the Explorer's, the Search view's and the
//! panel's, shown with VS Code's entries in VS Code's order.
mod support;

use gpui::{Modifiers, MouseButton, Point, TestAppContext, VisualTestContext, point, px};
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
                        "{}{}{}",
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

#[gpui::test]
fn the_editor_menu_opens_below_and_left_aligned_to_the_click(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a_file(&h, cx, "hello world\n");
    let at = editor_click_point(&h, cx);
    right_click(&h, cx, at);
    let b = h.bounds(cx, "context-menu-0").expect("drawn");
    // anchor (x - 1, y - 1, 2, 2): the menu starts at its left edge and 2px under its top.
    assert_eq!(f32::from(b.origin.x), f32::from(at.x) - 1.);
    assert_eq!(f32::from(b.origin.y), f32::from(at.y) + 1.);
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
    assert_eq!(f32::from(b.origin.x), f32::from(second.x) - 1.);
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
            "|",
            "Split Right ⌘\\",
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
