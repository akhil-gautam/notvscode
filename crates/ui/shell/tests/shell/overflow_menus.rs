//! The "..." buttons (the editor group's, the Explorer's views menu and the panel's) and the
//! view "Hide" menus: VS Code 1.141.0's `EditorTitle`, `ViewContainerTitle`, `ViewTitleContext`
//! and `PanelTitle` menus minus their `navigation` group.
use crate::support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use nv_command::Registry;
use nv_keymap::{ContextKeys, Keymap};
use nv_shell::{
    context_menus::{
        EDITOR_TITLE, MENU_ITEMS, PANEL_TITLE, VIEW_CONTAINER_TITLE, VIEW_TITLE_CONTEXT, build_menu,
    },
    globals::AppHandler,
    overflow_menus::view_toggle_enabled,
};
use nv_widgets::context_menu::Entry;
use nv_workspace::OpenMode;
use support::{Harness, setup};

// ---- pure ----

#[test]
fn a_view_toggle_is_enabled_only_when_it_may_hide_and_is_not_the_last_visible() {
    assert!(view_toggle_enabled(true, true, 2));
    assert!(!view_toggle_enabled(true, true, 1));
    assert!(
        view_toggle_enabled(true, false, 1),
        "showing is always allowed"
    );
    assert!(!view_toggle_enabled(false, true, 2));
    assert!(!view_toggle_enabled(false, false, 1));
}

fn registry() -> Registry<AppHandler> {
    let mut r = Registry::new();
    nv_shell::commands::register_workbench_commands(&mut r);
    r
}

/// The labels of a menu, `|` for a separator, a leading check mark, a trailing `~` when
/// disabled, and a submenu as `Label > [rows]`.
fn labels(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| match e {
            Entry::Separator => "|".to_string(),
            Entry::Item(i) => format!(
                "{}{}{}",
                if i.checked { "✓ " } else { "" },
                i.label,
                if i.enabled { "" } else { "~" }
            ),
            Entry::Submenu(s) => format!("{} > [{}]", s.label, labels(&s.entries).join(", ")),
        })
        .collect()
}

fn editor_keys(groups: usize, maximized: bool, preview: bool) -> ContextKeys {
    let mut k = ContextKeys::new();
    k.set_bool("editorPartMultipleEditorGroups", groups > 1);
    k.set_bool("editorPartMaximizedEditorGroup", maximized);
    k.set_bool("config.workbench.editor.enablePreview", preview);
    k
}

fn editor_menu(keys: &ContextKeys) -> Vec<String> {
    labels(&build_menu(
        MENU_ITEMS,
        EDITOR_TITLE,
        keys,
        &registry(),
        &Keymap::new(),
    ))
}

#[test]
fn the_editor_overflow_rows_are_the_bundle_rows_in_order() {
    assert_eq!(
        editor_menu(&editor_keys(2, false, true)),
        [
            "Show Opened Editors",
            "|",
            "Close All",
            "Close Saved",
            "|",
            "✓ Enable Preview Editors",
            "|",
            "Maximize Group",
            "|",
            "Configure Editors",
        ]
    );
}

#[test]
fn with_one_group_the_maximize_row_is_absent_and_a_maximized_group_shows_unmaximize() {
    let one = editor_menu(&editor_keys(1, false, true));
    assert!(!one.iter().any(|l| l.contains("aximize")), "{one:?}");
    assert!(!one.contains(&"|".to_string()) || one.len() == 8, "{one:?}");
    let maximized = editor_menu(&editor_keys(2, true, true));
    assert!(
        maximized.contains(&"Unmaximize Group".to_string()),
        "{maximized:?}"
    );
    assert!(!maximized.contains(&"Maximize Group".to_string()));
}

#[test]
fn the_enable_preview_row_is_unchecked_when_the_setting_is_false() {
    let rows = editor_menu(&editor_keys(2, false, false));
    assert!(
        rows.contains(&"Enable Preview Editors".to_string()),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|l| l.starts_with("✓")));
}

fn view_keys(open_editors_visible: bool) -> ContextKeys {
    let mut k = ContextKeys::new();
    let visible = [open_editors_visible, true, true, true];
    let count = visible.iter().filter(|v| **v).count();
    for (i, (id, can)) in [
        ("workbench.explorer.openEditorsView", true),
        ("workbench.explorer.fileView", false),
        ("outline", true),
        ("timeline", true),
    ]
    .into_iter()
    .enumerate()
    {
        k.set_bool(format!("{id}.visible"), visible[i]);
        k.set_bool(
            format!("{id}.enabled"),
            view_toggle_enabled(can, visible[i], count),
        );
    }
    k
}

#[test]
fn the_views_submenu_lists_open_editors_then_folders_with_their_states() {
    let build = |keys: &ContextKeys| {
        labels(&build_menu(
            MENU_ITEMS,
            VIEW_CONTAINER_TITLE,
            keys,
            &registry(),
            &Keymap::new(),
        ))
    };
    assert_eq!(
        build(&view_keys(false)),
        ["Views > [Open Editors, ✓ Folders~, ✓ Outline, ✓ Timeline]"],
        "hidden Open Editors may be shown; Folders cannot be hidden"
    );
    assert_eq!(
        build(&view_keys(true)),
        ["Views > [✓ Open Editors, ✓ Folders~, ✓ Outline, ✓ Timeline]"]
    );
}

#[test]
fn the_view_header_menu_says_hide_with_the_view_name_then_lists_every_view() {
    // The menu is about one view (`view == X`); the toggles list every view.
    let rows = |view: &str, visible: [bool; 2], enabled: [bool; 2]| {
        let mut k = ContextKeys::new();
        k.set("view", view);
        k.set_bool("outline.visible", true);
        k.set_bool("outline.enabled", true);
        k.set_bool("timeline.visible", true);
        k.set_bool("timeline.enabled", true);
        for (i, id) in [
            "workbench.explorer.openEditorsView",
            "workbench.explorer.fileView",
        ]
        .into_iter()
        .enumerate()
        {
            k.set_bool(format!("{id}.visible"), visible[i]);
            k.set_bool(format!("{id}.enabled"), enabled[i]);
        }
        let mut entries = build_menu(
            MENU_ITEMS,
            VIEW_TITLE_CONTEXT,
            &k,
            &registry(),
            &Keymap::new(),
        );
        for e in &mut entries {
            if let Entry::Item(i) = e {
                let name = if view.contains("openEditors") {
                    "Open Editors"
                } else {
                    "Folders"
                };
                i.label = i.label.replace("{0}", name).into();
            }
        }
        labels(&entries)
    };
    let oe = "workbench.explorer.openEditorsView";
    let fv = "workbench.explorer.fileView";
    assert_eq!(
        rows(oe, [true, true], [true, false]),
        [
            "Hide 'Open Editors'",
            "|",
            "✓ Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline"
        ]
    );
    assert_eq!(
        rows(fv, [true, true], [true, false]),
        [
            "Hide 'Folders'~",
            "|",
            "✓ Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline"
        ]
    );
    // A hidden Open Editors may be shown from the Folders header; it has no Hide row.
    assert_eq!(
        rows(fv, [false, true], [true, false]),
        [
            "Hide 'Folders'~",
            "|",
            "Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline"
        ]
    );
    // The other view's visibility does not leak into this view's Hide row.
    assert_eq!(
        rows(fv, [true, true], [true, true]),
        [
            "Hide 'Folders'",
            "|",
            "✓ Open Editors",
            "✓ Folders",
            "✓ Outline",
            "✓ Timeline"
        ]
    );
}

#[test]
fn the_panel_title_menu_has_no_rows_until_a_view_registers_some() {
    let rows = build_menu(
        MENU_ITEMS,
        PANEL_TITLE,
        &ContextKeys::new(),
        &registry(),
        &Keymap::new(),
    );
    assert!(rows.is_empty());
}

// ---- the window ----

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn open_files(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    for n in names {
        let path = h.file(n, n);
        h.window
            .update(cx, |wb, window, cx| {
                wb.open_path_with(path, OpenMode::Pinned, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    }
}

fn menu(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<Entry>> {
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
}

fn menu_labels(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    labels(&menu(h, cx).expect("a menu is open"))
}

fn menu_open(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.window
        .update(cx, |wb, _, _| wb.context_menu_open())
        .unwrap()
}

/// The release of the click that opened a menu runs nothing; its rows take clicks after this.
fn arm(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(nv_widgets::context_menu::MOUSE_UP_ARM_DELAY * 2);
    cx.run_until_parked();
}

/// Click the row labelled `label` of the open menu (its position among the entries, a
/// separator counting as one).
fn choose(h: &Harness, cx: &mut TestAppContext, label: &str) {
    let entries = menu(h, cx).expect("a menu is open");
    let ix = entries
        .iter()
        .position(|e| matches!(e, Entry::Item(i) if i.label == label))
        .unwrap_or_else(|| panic!("no row {label}: {:?}", labels(&entries)));
    let selector: &'static str = Box::leak(format!("context-menu-item-0-{ix}").into_boxed_str());
    arm(cx);
    h.click(cx, selector);
}

/// Open the submenu `label` of the open menu and click `row` in it.
fn choose_in_submenu(h: &Harness, cx: &mut TestAppContext, label: &str, row: &str) {
    let entries = menu(h, cx).expect("a menu is open");
    let ix = entries
        .iter()
        .position(|e| matches!(e, Entry::Submenu(s) if s.label == label))
        .unwrap_or_else(|| panic!("no submenu {label}"));
    let Entry::Submenu(sub) = &entries[ix] else {
        unreachable!()
    };
    let jx = sub
        .entries
        .iter()
        .position(|e| matches!(e, Entry::Item(i) if i.label == row))
        .unwrap_or_else(|| panic!("no row {row}"));
    let outer: &'static str = Box::leak(format!("context-menu-item-0-{ix}").into_boxed_str());
    arm(cx);
    h.click(cx, outer);
    let inner: &'static str = Box::leak(format!("context-menu-item-1-{jx}").into_boxed_str());
    h.click(cx, inner);
}

fn tabs(h: &Harness, cx: &mut TestAppContext) -> Vec<Vec<String>> {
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

#[gpui::test]
fn clicking_the_editor_more_button_opens_the_menu_under_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    let button = h.bounds(cx, "editor-more").expect("the button is drawn");
    h.click(cx, "editor-more");
    assert!(menu_open(&h, cx));
    let b = h.bounds(cx, "context-menu-0").expect("the menu is drawn");
    assert!(
        (f32::from(b.origin.y) - f32::from(button.bottom())).abs() <= 2.0,
        "{b:?} {button:?}"
    );
    assert!(b.origin.x >= button.origin.x - gpui::px(1.) && b.origin.x <= button.right());
    cx.simulate_keystrokes(h.any, "escape");
    assert!(!menu_open(&h, cx));
    assert!(
        h.context_true(cx, "editorTextFocus"),
        "the editor has the focus again"
    );
}

#[gpui::test]
fn the_editor_more_button_of_every_group_acts_on_its_own_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    run(&h, cx, "workbench.action.focusFirstEditorGroup");
    assert_eq!(tabs(&h, cx), vec![vec!["a.txt", "b.txt"], vec!["b.txt"]]);
    h.click(cx, "editor-more-n");
    assert!(menu_labels(&h, cx).contains(&"Close All".to_string()));
    choose(&h, cx, "Close All");
    let groups = tabs(&h, cx);
    assert_eq!(
        groups[0],
        ["a.txt", "b.txt"],
        "the first group kept its editors"
    );
    assert!(groups.get(1).is_none_or(|g| g.is_empty()), "{groups:?}");
}

#[gpui::test]
fn show_opened_editors_opens_the_active_group_picker_with_that_group_active(
    cx: &mut TestAppContext,
) {
    use nv_shell::{editor_picker::Scope, quick_input::QuickKind};
    let h = setup(cx);
    open_files(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    run(&h, cx, "workbench.action.focusFirstEditorGroup");
    open_files(&h, cx, &["c.txt"]);
    h.click(cx, "editor-more-n");
    choose(&h, cx, "Show Opened Editors");
    let (scope, rows) = h
        .window
        .update(cx, |wb, _, _| {
            let q = wb.quick.as_ref().expect("a picker is open");
            let QuickKind::Editors(pick) = &q.kind else {
                panic!("not the editors picker")
            };
            (pick.scope, pick.rows.len())
        })
        .unwrap();
    assert_eq!(scope, Scope::ActiveGroupMru);
    assert_eq!(rows, 1, "group 1 holds only b.txt; c.txt is in group 0");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.groups.active_index())
            .unwrap(),
        1
    );
    assert_eq!(nv_shell::editor_picker::ACTIVE_PREFIX, "edt active ");
}

#[gpui::test]
fn close_all_and_close_saved_from_the_menu_close_the_right_editors(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_files(&h, cx, &["b.txt", "c.txt", "a.txt"]);
    cx.simulate_input(h.any, "x");
    assert!(h.edited(cx), "a.txt is dirty");
    h.click(cx, "editor-more");
    choose(&h, cx, "Close Saved");
    assert_eq!(
        tabs(&h, cx),
        [["a.txt"]],
        "b and c closed, the dirty one stays"
    );
    h.click(cx, "editor-more");
    choose(&h, cx, "Close All");
    assert!(cx.has_pending_prompt(), "the dirty editor is asked about");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(
        tabs(&h, cx),
        vec![vec!["a.txt"]],
        "and stays when the answer is Cancel"
    );
}

#[gpui::test]
fn enable_preview_editors_toggles_the_setting_and_the_check(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    open_files(&h, cx, &["a.txt"]);
    h.click(cx, "editor-more");
    assert!(menu_labels(&h, cx).contains(&"✓ Enable Preview Editors".to_string()));
    choose(&h, cx, "Enable Preview Editors");
    let off = h
        .window
        .update(cx, |wb, _, _| {
            wb.settings.user_value("workbench.editor.enablePreview")
        })
        .unwrap();
    assert_eq!(off, Some(serde_json::json!(false)));
    h.click(cx, "editor-more");
    assert!(menu_labels(&h, cx).contains(&"Enable Preview Editors".to_string()));
    cx.simulate_keystrokes(h.any, "escape");
    // Opened from a preview open, a file is now pinned: its tab is not a preview.
    let b = h.file("b.txt", "b");
    h.window
        .update(cx, |wb, window, cx| wb.open_path(b, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(
        h.window
            .update(cx, |wb, _, _| wb
                .groups
                .active_group()
                .tabs()
                .iter()
                .all(|t| !t.preview))
            .unwrap()
    );
}

#[gpui::test]
fn maximize_group_from_the_menu_maximizes_and_the_row_changes_to_unmaximize(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    h.click(cx, "editor-more-n");
    assert!(menu_labels(&h, cx).contains(&"Maximize Group".to_string()));
    choose(&h, cx, "Maximize Group");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.groups.is_maximized())
            .unwrap()
    );
    h.click(cx, "editor-more-n");
    let rows = menu_labels(&h, cx);
    assert!(rows.contains(&"Unmaximize Group".to_string()), "{rows:?}");
    choose(&h, cx, "Unmaximize Group");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.groups.is_maximized())
            .unwrap()
    );
}

#[gpui::test]
fn configure_editors_opens_the_settings_on_workbench_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    h.click(cx, "editor-more");
    choose(&h, cx, "Configure Editors");
    let pane = h
        .window
        .update(cx, |wb, _, _| {
            wb.active_document()
                .and_then(|d| d.pane.as_ref().map(|p| p.kind.clone()))
        })
        .unwrap();
    assert_eq!(pane, Some(nv_shell::documents::PaneKind::Settings));
    // `openSettings({ jsonEditor: false, query: "workbench.editor" })`: user scope, filtered.
    let state = h
        .window
        .update(cx, |wb, _, cx| wb.settings_editor_state(cx))
        .unwrap();
    assert_eq!(
        state,
        Some((
            nv_settings::editor_model::Scope::User,
            "workbench.editor".into()
        ))
    );
}

#[gpui::test]
fn alt_clicking_the_split_button_splits_down_and_a_plain_click_splits_right(
    cx: &mut TestAppContext,
) {
    let shape = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.groups.get_layout().orientation)
            .unwrap()
    };
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    h.click(cx, "editor-split");
    assert_eq!(h.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(), 2);
    assert_eq!(shape(&h, cx), 0, "side by side: H(..)");
    let h2 = setup(cx);
    open_files(&h2, cx, &["a.txt"]);
    let b = h2.bounds(cx, "editor-split").unwrap();
    {
        let mut vcx = VisualTestContext::from_window(h2.any, cx);
        vcx.simulate_click(b.center(), Modifiers::alt());
    }
    cx.run_until_parked();
    assert_eq!(h2.window.update(cx, |wb, _, _| wb.groups.len()).unwrap(), 2);
    assert_eq!(shape(&h2, cx), 1, "split down: V(..)");
    // With `openSideBySideDirection: down` the roles swap and the icon is the vertical one.
    let h3 = setup(cx);
    open_files(&h3, cx, &["a.txt"]);
    h3.window
        .update(cx, |wb, _, _| {
            wb.settings
                .set_user(Some(
                    r#"{"workbench.editor.openSideBySideDirection":"down"}"#,
                ))
                .unwrap()
        })
        .unwrap();
    cx.run_until_parked();
    h3.click(cx, "editor-split");
    assert_eq!(shape(&h3, cx), 1, "a plain click splits down now");
    assert!(
        h3.window
            .update(cx, |wb, _, _| wb.side_by_side()
                == nv_workspace::grid::Direction::Down)
            .unwrap()
    );
}

#[gpui::test]
fn the_side_bar_more_button_is_drawn_only_for_the_explorer(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(
        h.bounds(cx, "explorer-more").is_some(),
        "the Explorer has it"
    );
    for view in ["workbench.view.search", "workbench.view.scm"] {
        run(&h, cx, view);
        assert!(h.bounds(cx, "explorer-more").is_none(), "{view}");
    }
    run(&h, cx, "workbench.view.explorer");
    assert!(
        h.bounds(cx, "explorer-more").is_some(),
        "back in the Explorer"
    );
}

#[gpui::test]
fn the_views_menu_toggles_open_editors_and_the_view_appears_and_disappears(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    assert!(h.bounds(cx, "open-editors").is_none());
    h.click(cx, "explorer-more");
    assert_eq!(
        menu_labels(&h, cx),
        ["Views > [Open Editors, ✓ Folders~, ✓ Outline, ✓ Timeline]"]
    );
    choose_in_submenu(&h, cx, "Views", "Open Editors");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.open_editors_visible())
            .unwrap()
    );
    let open_editors = h.bounds(cx, "open-editors-header").expect("shown");
    let folders = h.bounds(cx, "explorer-folder-header").expect("Folders");
    assert!(open_editors.origin.y < folders.origin.y, "above Folders");
    h.click(cx, "explorer-more");
    assert_eq!(
        menu_labels(&h, cx),
        ["Views > [✓ Open Editors, ✓ Folders~, ✓ Outline, ✓ Timeline]"]
    );
    choose_in_submenu(&h, cx, "Views", "Open Editors");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.open_editors_visible())
            .unwrap()
    );
    assert!(h.bounds(cx, "open-editors-header").is_none(), "gone");
    // The disabled Folders row does nothing.
    h.click(cx, "explorer-more");
    choose_in_submenu(&h, cx, "Views", "Folders");
    assert!(h.bounds(cx, "explorer-folder-header").is_some());
}

#[gpui::test]
fn right_clicking_the_open_editors_header_offers_hide(cx: &mut TestAppContext) {
    let h = setup(cx);
    // The Folders view is the open folder's tree; with no folder it is the welcome view.
    let dir = h.dir.clone();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(dir, window, cx))
        .unwrap();
    cx.run_until_parked();
    open_files(&h, cx, &["a.txt"]);
    h.window
        .update(cx, |wb, _, cx| wb.set_open_editors_visible(true, cx))
        .unwrap();
    cx.run_until_parked();
    let right_click = |h: &Harness, cx: &mut TestAppContext, selector: &'static str| {
        let at = h.bounds(cx, selector).unwrap().center();
        let vcx = &mut VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
    };
    right_click(&h, cx, "open-editors-header");
    // `registerViewsVisibilityActionsForContainer`: the Hide row (`1_hide`), then every view's
    // toggle in `2_toggleVisibility`, checked while the view shows and disabled as the Hide row.
    assert_eq!(
        menu_labels(&h, cx),
        [
            "Hide 'Open Editors'",
            "|",
            "✓ Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline"
        ]
    );
    choose(&h, cx, "Hide 'Open Editors'");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.open_editors_visible())
            .unwrap()
    );
    // The Folders header's row is disabled.
    right_click(&h, cx, "explorer-folder-header");
    assert_eq!(
        menu_labels(&h, cx),
        [
            "Hide 'Folders'~",
            "|",
            "Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline"
        ]
    );
}

#[gpui::test]
fn right_clicking_the_explorer_title_lists_the_views_and_moves_the_side_bar(
    cx: &mut TestAppContext,
) {
    // `ViewContainerTitleContext`: `1_toggleVisibility` rows, then `3_workbench_layout_move`
    // "Move Primary Side Bar Right/Left" (`toggleSidebarPosition`, nls 7843/7842).
    let h = setup(cx);
    let at = |h: &Harness, cx: &mut TestAppContext| h.bounds(cx, "sidebar-title").unwrap().center();
    let right_click = |h: &Harness, cx: &mut TestAppContext| {
        let at = at(h, cx);
        let vcx = &mut VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
    };
    right_click(&h, cx);
    assert_eq!(
        menu_labels(&h, cx),
        [
            "Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline",
            "|",
            "Activity Bar Position > [✓ Default, Hidden]",
            "Move Primary Side Bar Right",
            "Hide Primary Side Bar"
        ]
    );
    choose(&h, cx, "Move Primary Side Bar Right");
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.sidebar_position())
            .unwrap(),
        nv_shell::layout::SideBarPosition::Right
    );
    right_click(&h, cx);
    assert_eq!(
        menu_labels(&h, cx),
        [
            "Open Editors",
            "✓ Folders~",
            "✓ Outline",
            "✓ Timeline",
            "|",
            "Activity Bar Position > [✓ Default, Hidden]",
            "Move Primary Side Bar Left",
            "Hide Primary Side Bar"
        ]
    );
    choose(&h, cx, "Hide Primary Side Bar");
    assert!(
        !h.window.update(cx, |wb, _, _| wb.sidebar_visible).unwrap(),
        "the row runs toggleSidebarVisibility"
    );
}

#[gpui::test]
fn the_panel_more_button_is_hidden_while_the_active_view_has_no_secondary_actions(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.togglePanel");
    assert!(h.bounds(cx, "panel-title").is_some());
    assert!(h.bounds(cx, "panel-more").is_none(), "no rows, no button");
    // Maximize and Hide still work.
    h.click(cx, "panel-maximize");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_maximized).unwrap());
    h.click(cx, "panel-maximize");
    h.click(cx, "panel-close");
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn no_overflow_button_is_inert(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.togglePanel");
    let mut seen = 0;
    for selector in ["editor-more", "explorer-more", "panel-more"] {
        if h.bounds(cx, selector).is_none() {
            continue;
        }
        seen += 1;
        h.click(cx, selector);
        let entries = menu(&h, cx).unwrap_or_else(|| panic!("{selector} opened nothing"));
        let enabled = |e: &Entry| match e {
            Entry::Item(i) => i.enabled,
            Entry::Submenu(s) => s
                .entries
                .iter()
                .any(|e| matches!(e, Entry::Item(i) if i.enabled)),
            Entry::Separator => false,
        };
        assert!(
            entries.iter().any(enabled),
            "{selector}: {:?}",
            labels(&entries)
        );
        cx.simulate_keystrokes(h.any, "escape");
    }
    assert!(
        seen >= 2,
        "the editor's and the Explorer's buttons are drawn"
    );
}

#[gpui::test]
fn a_menu_for_a_group_that_vanished_closes_cleanly(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    h.click(cx, "editor-more-n");
    assert!(menu_open(&h, cx));
    h.window
        .update(cx, |wb, window, cx| wb.close_group(1, window, cx))
        .unwrap();
    cx.run_until_parked();
    // The next frame notices the group is gone and closes the menu; nothing panics.
    h.bounds(cx, "editor-more");
    assert!(!menu_open(&h, cx));
}

#[gpui::test]
fn the_editor_menu_names_its_group_by_id_so_a_closing_lower_group_cannot_retarget_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    open_files(&h, cx, &["b.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    open_files(&h, cx, &["c.txt"]);
    assert_eq!(
        tabs(&h, cx),
        vec![
            vec!["a.txt"],
            vec!["a.txt", "b.txt"],
            vec!["b.txt", "c.txt"]
        ]
    );
    // What the "..." of group 1 puts in its menu's arguments.
    let args = h
        .window
        .update(cx, |wb, _, _| {
            nv_shell::groups::group_args(wb.groups.groups()[1].id)
        })
        .unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.close_group(0, window, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        tabs(&h, cx),
        vec![vec!["a.txt", "b.txt"], vec!["b.txt", "c.txt"]]
    );
    let target = h
        .window
        .update(cx, |wb, _, _| wb.editor_target(&args))
        .unwrap()
        .expect("the group is still there");
    assert_eq!(target.group, 0, "group 1 is index 0 now");
    // A group id that does not exist (any more) names nothing.
    let gone = nv_shell::groups::group_args(nv_workspace::GroupId(9999));
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.editor_target(&gone))
            .unwrap()
            .is_none()
    );
}

#[gpui::test]
fn the_overflow_buttons_scan_the_menu_table_once_not_every_frame(cx: &mut TestAppContext) {
    // `has_rows` walks the whole menu table; the answer only changes when a command is
    // registered, so it is kept per registry size.
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    h.bounds(cx, "explorer-more");
    let before = nv_shell::overflow_menus::overflow_scan_count();
    for _ in 0..20 {
        h.window
            .update(cx, |_, window, cx| {
                cx.notify();
                window.refresh();
            })
            .unwrap();
        cx.run_until_parked();
        h.bounds(cx, "explorer-more");
    }
    assert_eq!(
        nv_shell::overflow_menus::overflow_scan_count(),
        before,
        "twenty more frames scanned the table again"
    );
}

#[test]
fn the_split_button_shows_the_alternate_command_icon_while_alt_is_held() {
    use nv_icons::Icon;
    use nv_workspace::grid::Direction::{Down, Right};
    let split = nv_shell::editor_layout::split_button;
    // `MenuEntryActionViewItem` with an `alt` action: the icon and the command swap with Alt.
    assert_eq!(
        split(Right, false),
        (Icon::SplitHorizontal, "workbench.action.splitEditor")
    );
    assert_eq!(
        split(Right, true),
        (
            Icon::SplitVertical,
            "workbench.action.splitEditorOrthogonal"
        )
    );
    assert_eq!(
        split(Down, false),
        (Icon::SplitVertical, "workbench.action.splitEditor")
    );
    assert_eq!(
        split(Down, true),
        (
            Icon::SplitHorizontal,
            "workbench.action.splitEditorOrthogonal"
        )
    );
}

#[gpui::test]
fn holding_alt_swaps_the_split_buttons_icon_and_releasing_swaps_it_back(cx: &mut TestAppContext) {
    use nv_icons::Icon;
    let h = setup(cx);
    open_files(&h, cx, &["a.txt"]);
    let icon = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.split_button_icon())
            .unwrap()
    };
    assert_eq!(icon(&h, cx), Icon::SplitHorizontal);
    {
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.simulate_modifiers_change(Modifiers::alt());
    }
    cx.run_until_parked();
    assert_eq!(
        icon(&h, cx),
        Icon::SplitVertical,
        "Alt held: the other split's icon"
    );
    {
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.simulate_modifiers_change(Modifiers::none());
    }
    cx.run_until_parked();
    assert_eq!(icon(&h, cx), Icon::SplitHorizontal, "released");
}
