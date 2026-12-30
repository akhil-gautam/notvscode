//! The Open Editors view of the Explorer: hidden by default, one row per editor (and per group
//! when there are several), VS Code's sort orders, actions, menu and keys.
use crate::support;

use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};
use nv_shell::open_editors::{Row, SortOrder, body_height, dirty_counter, rows};
use nv_workspace::OpenMode;
use support::{Harness, setup};

#[test]
fn body_height_is_rows_times_22_up_to_the_visible_limit() {
    assert_eq!(body_height(3, 9, 0), 66.);
    assert_eq!(body_height(20, 9, 0), 198.);
    assert_eq!(body_height(0, 9, 3), 66.);
    assert_eq!(body_height(2, 9, 5), 110.);
    assert_eq!(body_height(4, 1, 0), 22.);
}

#[test]
fn the_dirty_counter_text() {
    assert_eq!(dirty_counter(0), None);
    assert_eq!(dirty_counter(1).as_deref(), Some("1 unsaved"));
    assert_eq!(dirty_counter(3).as_deref(), Some("3 unsaved"));
}

fn open_with(h: &Harness, cx: &mut TestAppContext, name: &str, mode: OpenMode) {
    let path = h.file(name, name);
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, mode, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_all(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    for n in names {
        open_with(h, cx, n, OpenMode::Pinned);
    }
}

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

/// Opens the harness directory as the folder, so descriptions are relative to it.
fn open_ws(h: &Harness, cx: &mut TestAppContext) {
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn show_view(h: &Harness, cx: &mut TestAppContext) {
    h.window
        .update(cx, |wb, _, cx| wb.set_open_editors_visible(true, cx))
        .unwrap();
    cx.run_until_parked();
}

fn set(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, _, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
}

fn all_rows(h: &Harness, cx: &mut TestAppContext) -> Vec<Row> {
    h.window
        .update(cx, |wb, _, cx| rows(wb, wb.open_editors_sort_order(), cx))
        .unwrap()
}

/// Each row as text: `Group 1`, or `name` with `~` for a preview, `*` for a dirty and `^` for
/// a pinned editor, then ` (description)` when it has one.
fn texts(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    all_rows(h, cx)
        .into_iter()
        .map(|r| match r {
            Row::Group { label, .. } => label,
            Row::Editor {
                name,
                description,
                preview,
                dirty,
                pinned,
                ..
            } => format!(
                "{name}{}{}{}{}",
                if preview { "~" } else { "" },
                if dirty { "*" } else { "" },
                if pinned { "^" } else { "" },
                if description.is_empty() {
                    String::new()
                } else {
                    format!(" ({description})")
                }
            ),
        })
        .collect()
}

fn tab_names(h: &Harness, cx: &mut TestAppContext) -> Vec<Vec<String>> {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .map(|g| {
                    g.tabs()
                        .iter()
                        .map(|t| wb.doc(t.doc).map(|d| d.file_name()).unwrap_or_default())
                        .collect()
                })
                .collect()
        })
        .unwrap()
}

fn menu(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    use nv_widgets::context_menu::Entry;
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .map(|entries| {
            entries
                .iter()
                .map(|e| match e {
                    Entry::Separator => "|".to_string(),
                    Entry::Item(i) => format!("{}{}", i.label, if i.enabled { "" } else { "~" }),
                    Entry::Submenu(s) => format!("{} >", s.label),
                })
                .collect()
        })
}

fn drag(
    h: &Harness,
    cx: &mut TestAppContext,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
}

#[gpui::test]
fn the_view_is_hidden_by_default(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt"]);
    assert!(h.bounds(cx, "open-editors").is_none());
    assert!(h.bounds(cx, "explorer").is_some() || h.bounds(cx, "sidebar").is_some());
    // The key is true while the view is registered, shown or not: the chord shows it.
    assert!(h.context_true(cx, "workbench.explorer.openEditorsView.active"));
    assert!(!h.context_true(cx, "openEditorsVisible"));
}

#[gpui::test]
fn focus_open_editors_shows_the_view_and_focuses_its_list(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-k e");
    assert!(
        h.bounds(cx, "open-editors").is_some(),
        "the chord shows the hidden view"
    );
    assert!(h.context_true(cx, "openEditorsVisible"));
    assert!(h.context_true(cx, "openEditorsFocus"));
    assert!(h.context_true(cx, "listFocus"));
    assert!(!h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn it_lists_every_open_editor_with_name_and_dimmed_path(cx: &mut TestAppContext) {
    let h = setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::write(ws.join("src/main.rs"), "fn main() {}").unwrap();
    std::fs::write(ws.join("top.txt"), "t").unwrap();
    let dir = ws.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    h.open(cx, &ws.join("src/main.rs"));
    h.open(cx, &ws.join("top.txt"));
    show_view(&h, cx);
    assert_eq!(texts(&h, cx), ["main.rs (src)", "top.txt"]);
    assert!(h.bounds(cx, "open-editors-row-0").is_some());
    h.assert_row_fills(
        cx,
        "open-editors-row-1",
        "open-editors",
        nv_shell::layout::LIST_ROW_INSET,
    );
    assert!(h.bounds(cx, "open-editors-row-1").is_some());
    assert!(h.bounds(cx, "open-editors-description-0").is_some());
    assert!(h.bounds(cx, "open-editors-description-1").is_none());
}

#[gpui::test]
fn there_is_no_group_row_with_one_group_and_one_per_group_with_two(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    show_view(&h, cx);
    assert_eq!(texts(&h, cx), ["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-\\");
    assert_eq!(
        texts(&h, cx),
        ["Group 1", "a.txt", "b.txt", "Group 2", "b.txt"]
    );
}

#[gpui::test]
fn a_preview_row_is_italic_and_a_pinned_row_has_the_unpin_action(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_with(&h, cx, "a.txt", OpenMode::Pinned);
    open_with(&h, cx, "b.txt", OpenMode::Preview);
    show_view(&h, cx);
    assert_eq!(texts(&h, cx), ["a.txt", "b.txt~"]);
    assert!(h.bounds(cx, "open-editors-close-0").is_some());
    assert!(h.bounds(cx, "open-editors-unpin-0").is_none());
    h.window
        .update(cx, |wb, _, _| {
            let doc = wb.groups.groups()[0].tabs()[0].doc;
            wb.groups.stick(0, doc);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(texts(&h, cx), ["a.txt^", "b.txt~"]);
    assert!(h.bounds(cx, "open-editors-unpin-0").is_some());
    assert!(h.bounds(cx, "open-editors-close-0").is_none());
    // The unpin action unpins.
    h.click(cx, "open-editors-action-0");
    assert_eq!(texts(&h, cx), ["a.txt", "b.txt~"]);
}

#[gpui::test]
fn a_dirty_row_shows_a_dot_and_the_cross_on_hover(cx: &mut TestAppContext) {
    use nv_shell::parts::tab_close_glyphs;
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    cx.simulate_input(h.any, "x");
    show_view(&h, cx);
    assert_eq!(texts(&h, cx), ["a.txt", "b.txt*"]);
    // Both glyphs are drawn; the dirty dot shows, and the pointer swaps it for the cross.
    assert!(h.bounds(cx, "open-editors-dirty-1").is_some());
    assert!(h.bounds(cx, "open-editors-close-1").is_some());
    assert_eq!(tab_close_glyphs(false, true, false), (1., 0.));
    assert_eq!(tab_close_glyphs(false, true, true), (0., 1.));
    assert_eq!(tab_close_glyphs(false, false, false), (0., 0.));
}

#[gpui::test]
fn clicking_a_row_activates_that_editor_in_its_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    show_view(&h, cx);
    h.click(cx, "open-editors-row-0");
    assert!(h.title(cx).starts_with("a.txt"));
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.groups.active_group().active_index(), Some(0));
        })
        .unwrap();
    // A click does not move the focus to the editor.
    assert!(!h.context_true(cx, "editorTextFocus"));
    // A double click does.
    let b = h.bounds(cx, "open-editors-row-2").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::MouseDownEvent {
        position: b,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        position: b,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
    });
    vcx.run_until_parked();
    assert!(h.title(cx).starts_with("c.txt"));
    assert!(h.context_true(cx, "editorTextFocus"));
}

#[gpui::test]
fn the_close_button_closes_the_editor_and_the_row_disappears(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    show_view(&h, cx);
    h.click(cx, "open-editors-action-0");
    assert_eq!(texts(&h, cx), ["b.txt"]);
    assert!(h.bounds(cx, "open-editors-row-1").is_none());
    assert_eq!(h.tabs(cx), 1);
}

#[gpui::test]
fn middle_click_closes_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    show_view(&h, cx);
    let at = h.bounds(cx, "open-editors-row-0").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Middle, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(texts(&h, cx), ["b.txt"]);
}

#[gpui::test]
fn sort_order_alphabetical_orders_rows_by_name_within_a_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["c.txt", "a.txt", "B.txt", "a10.txt", "a2.txt"]);
    show_view(&h, cx);
    assert_eq!(
        texts(&h, cx),
        ["c.txt", "a.txt", "B.txt", "a10.txt", "a2.txt"]
    );
    set(
        &h,
        cx,
        r#"{"explorer.openEditors.sortOrder":"alphabetical"}"#,
    );
    // The collator is numeric and puts `a` before `B`.
    assert_eq!(
        texts(&h, cx),
        ["a.txt", "a2.txt", "a10.txt", "B.txt", "c.txt"]
    );
    // The tabs themselves keep their order.
    assert_eq!(
        tab_names(&h, cx),
        [["c.txt", "a.txt", "B.txt", "a10.txt", "a2.txt"]]
    );
}

#[gpui::test]
fn sort_order_full_path_orders_rows_by_path_with_untitled_first(cx: &mut TestAppContext) {
    // The bundle's comparator (`openEditorsView.getElements`) puts a resource that is not a
    // file, an untitled editor, before the files; the brief said last.
    let h = setup(cx);
    open_ws(&h, cx);
    let zed = h.dir.join("z");
    std::fs::create_dir_all(&zed).unwrap();
    std::fs::write(zed.join("a.txt"), "a").unwrap();
    std::fs::write(h.dir.join("m.txt"), "m").unwrap();
    h.open(cx, &zed.join("a.txt"));
    h.open(cx, &h.dir.join("m.txt"));
    h.window
        .update(cx, |wb, window, cx| wb.new_untitled(window, cx))
        .unwrap();
    cx.run_until_parked();
    show_view(&h, cx);
    set(&h, cx, r#"{"explorer.openEditors.sortOrder":"fullPath"}"#);
    let names: Vec<String> = all_rows(&h, cx)
        .into_iter()
        .filter_map(|r| match r {
            Row::Editor { name, .. } => Some(name),
            _ => None,
        })
        .collect();
    assert_eq!(names.len(), 3);
    assert!(names[0].starts_with("Untitled"), "{names:?}");
    assert_eq!(&names[1..], ["m.txt", "a.txt"]);
}

#[gpui::test]
fn dragging_a_row_reorders_the_tabs_only_in_editor_order(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    show_view(&h, cx);
    let from = h.bounds(cx, "open-editors-row-2").unwrap().center();
    let to = h.bounds(cx, "open-editors-row-0").unwrap().center();
    drag(&h, cx, from, to);
    assert_eq!(tab_names(&h, cx), [["c.txt", "a.txt", "b.txt"]]);
    // In another order the drop is refused.
    set(
        &h,
        cx,
        r#"{"explorer.openEditors.sortOrder":"alphabetical"}"#,
    );
    let from = h.bounds(cx, "open-editors-row-2").unwrap().center();
    let to = h.bounds(cx, "open-editors-row-0").unwrap().center();
    drag(&h, cx, from, to);
    assert_eq!(tab_names(&h, cx), [["c.txt", "a.txt", "b.txt"]]);
}

#[gpui::test]
fn the_view_follows_tab_changes_open_close_dirty_and_preview_to_pinned(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    show_view(&h, cx);
    assert!(texts(&h, cx).is_empty());
    open_with(&h, cx, "a.txt", OpenMode::Preview);
    assert_eq!(texts(&h, cx), ["a.txt~"]);
    cx.simulate_input(h.any, "x");
    assert_eq!(
        texts(&h, cx),
        ["a.txt*"],
        "an edit pins the preview and dirties it"
    );
    open_with(&h, cx, "b.txt", OpenMode::Pinned);
    assert_eq!(texts(&h, cx), ["a.txt*", "b.txt"]);
    h.window
        .update(cx, |wb, _, _| {
            let doc = wb.groups.groups()[0].tabs()[1].doc;
            wb.forget_document(doc);
        })
        .unwrap();
    assert_eq!(texts(&h, cx), ["a.txt*"]);
}

#[gpui::test]
fn more_than_nine_editors_scroll_inside_a_198_point_body(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    let names: Vec<String> = (0..12).map(|i| format!("f{i:02}.txt")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    open_all(&h, cx, &refs);
    show_view(&h, cx);
    let list = h.bounds(cx, "open-editors-list").expect("drawn");
    assert_eq!(f32::from(list.size.height), 198.);
    assert!(h.bounds(cx, "open-editors-row-0").is_some());
    assert!(
        h.bounds(cx, "open-editors-row-11").is_none(),
        "only the rows in view are built"
    );
}

#[gpui::test]
fn the_settings_visible_and_min_visible_change_the_body_height(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    show_view(&h, cx);
    let height = |h: &Harness, cx: &mut TestAppContext| {
        f32::from(h.bounds(cx, "open-editors-list").unwrap().size.height)
    };
    assert_eq!(height(&h, cx), 66.);
    set(&h, cx, r#"{"explorer.openEditors.visible":2}"#);
    assert_eq!(height(&h, cx), 44.);
    set(
        &h,
        cx,
        r#"{"explorer.openEditors.visible":9,"explorer.openEditors.minVisible":5}"#,
    );
    assert_eq!(height(&h, cx), 110.);
    // Below the minimum the setting is raised to it.
    set(&h, cx, r#"{"explorer.openEditors.visible":0}"#);
    assert_eq!(height(&h, cx), 22.);
}

#[gpui::test]
fn save_all_and_close_all_in_the_title_run_their_commands(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    cx.simulate_input(h.any, "x");
    keys(&h, cx, "cmd-k e");
    assert_eq!(texts(&h, cx), ["a.txt", "b.txt*"]);
    h.click(cx, "open-editors-save-all");
    cx.run_until_parked();
    assert_eq!(texts(&h, cx), ["a.txt", "b.txt"]);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("b.txt")).unwrap(),
        "xb.txt"
    );
    h.click(cx, "open-editors-close-all");
    assert!(texts(&h, cx).is_empty());
    h.click(cx, "open-editors-new-file");
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(texts(&h, cx).len(), 1);
}

#[gpui::test]
fn the_flip_layout_action_shows_only_with_two_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "cmd-k e");
    assert!(h.bounds(cx, "open-editors-flip").is_none());
    keys(&h, cx, "cmd-k e");
    keys(&h, cx, "cmd-\\");
    keys(&h, cx, "cmd-k e");
    assert!(h.bounds(cx, "open-editors-flip").is_some());
    // The action runs Toggle Vertical/Horizontal Editor Layout: two columns become two rows.
    h.click(cx, "open-editors-flip");
    let axis = h
        .window
        .update(cx, |wb, _, _| wb.groups.grid().axis())
        .unwrap();
    assert_eq!(axis, nv_workspace::grid::Axis::Vertical);
}

#[gpui::test]
fn the_context_menu_lists_vs_codes_items_in_order(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    show_view(&h, cx);
    let at = h.bounds(cx, "open-editors-row-0").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
    // A clean file: Save, Revert File and Compare with Saved are disabled (the bundle's
    // precondition is a dirty editor).
    assert_eq!(
        menu(&h, cx).unwrap(),
        [
            "Open to the Side",
            "|",
            "Copy Path",
            "Copy Relative Path",
            "|",
            "Save~",
            "Revert File~",
            "|",
            "Compare with Saved~",
            "|",
            "Close",
            "Close Others",
            "Close Saved",
            "Close All",
        ]
    );
    // It acts on the row clicked, not on the active editor: Close removes a.txt.
    let entries = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .unwrap();
    let close = entries
        .iter()
        .filter(|e| matches!(e, nv_widgets::context_menu::Entry::Item(i) if i.enabled))
        .position(|e| matches!(e, nv_widgets::context_menu::Entry::Item(i) if i.label == "Close"))
        .unwrap();
    for _ in 0..=close {
        cx.simulate_keystrokes(h.any, "down");
    }
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(texts(&h, cx), ["b.txt"]);
}

#[gpui::test]
fn a_collapsed_view_shows_the_unsaved_counter(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    cx.simulate_input(h.any, "x");
    show_view(&h, cx);
    assert!(
        h.bounds(cx, "open-editors-unsaved").is_none(),
        "expanded: no counter"
    );
    h.click(cx, "open-editors-header");
    assert!(h.bounds(cx, "open-editors-list").is_none(), "collapsed");
    assert!(h.bounds(cx, "open-editors-unsaved").is_some());
    h.click(cx, "open-editors-header");
    assert!(h.bounds(cx, "open-editors-list").is_some());
}

#[gpui::test]
fn enter_opens_the_focused_row_and_focuses_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    keys(&h, cx, "cmd-k e");
    // The focus starts on the active editor's row; Up moves it.
    keys(&h, cx, "up");
    keys(&h, cx, "up");
    keys(&h, cx, "enter");
    assert!(h.title(cx).starts_with("a.txt"));
    assert!(h.context_true(cx, "editorTextFocus"));
    keys(&h, cx, "cmd-k e");
    keys(&h, cx, "end");
    keys(&h, cx, "enter");
    assert!(h.title(cx).starts_with("c.txt"));
    keys(&h, cx, "cmd-k e");
    keys(&h, cx, "home");
    keys(&h, cx, "down");
    keys(&h, cx, "enter");
    assert!(h.title(cx).starts_with("b.txt"));
}

#[test]
fn the_sort_order_setting_maps_to_the_three_orders() {
    assert_eq!(SortOrder::from_setting(None), SortOrder::EditorOrder);
    assert_eq!(
        SortOrder::from_setting(Some("editorOrder")),
        SortOrder::EditorOrder
    );
    assert_eq!(
        SortOrder::from_setting(Some("alphabetical")),
        SortOrder::Alphabetical
    );
    assert_eq!(
        SortOrder::from_setting(Some("fullPath")),
        SortOrder::FullPath
    );
    assert_eq!(SortOrder::from_setting(Some("x")), SortOrder::EditorOrder);
}

fn save_all_in_group(h: &Harness, cx: &mut TestAppContext, group: Option<usize>) {
    let args = group.map_or_else(nv_command::Args::none, |g| {
        nv_command::Args(serde_json::json!({ "group": g }))
    });
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.files.action.saveAllInGroup",
                &args,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn save_all_in_group_saves_only_dirty_editors_and_never_asks_for_a_clean_untitled(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_ws(&h, cx);
    h.window
        .update(cx, |wb, window, cx| wb.new_untitled(window, cx))
        .unwrap();
    cx.run_until_parked();
    // b.txt is the active editor and gets an edit; a.txt and the untitled editor stay clean.
    open_all(&h, cx, &["a.txt", "b.txt"]);
    cx.simulate_input(h.any, "x");
    let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    let clean = h.dir.join("a.txt");
    std::fs::File::options()
        .write(true)
        .open(&clean)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    let bytes = std::fs::read(&clean).unwrap();
    save_all_in_group(&h, cx, None);
    assert!(
        !cx.did_prompt_for_new_path(),
        "no Save As for a clean untitled editor"
    );
    assert_eq!(
        std::fs::read_to_string(h.dir.join("b.txt")).unwrap(),
        "xb.txt"
    );
    assert_eq!(std::fs::read(&clean).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&clean).unwrap().modified().unwrap(),
        long_ago,
        "the clean file is not written again"
    );
}

#[gpui::test]
fn save_all_in_group_with_a_context_group_saves_that_group_and_without_one_every_group(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_ws(&h, cx);
    open_all(&h, cx, &["a.txt"]);
    cx.simulate_input(h.any, "x");
    keys(&h, cx, "cmd-\\");
    open_all(&h, cx, &["b.txt"]);
    cx.simulate_input(h.any, "y");
    // Group 0 only.
    save_all_in_group(&h, cx, Some(0));
    assert_eq!(
        std::fs::read_to_string(h.dir.join("a.txt")).unwrap(),
        "xa.txt"
    );
    assert_eq!(
        std::fs::read_to_string(h.dir.join("b.txt")).unwrap(),
        "b.txt"
    );
    // No context: every group.
    save_all_in_group(&h, cx, None);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("b.txt")).unwrap(),
        "yb.txt"
    );
}
