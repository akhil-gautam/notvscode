//! The activity bar: every item does something, the gear opens VS Code's Manage menu, and
//! Run and Debug and Extensions say plainly that they are not here.
use crate::support;

use gpui::TestAppContext;
use nv_icons::Icon;
use nv_shell::search_view::SidebarView;
use nv_widgets::context_menu::Entry;
use support::{Harness, setup};

fn state(h: &Harness, cx: &mut TestAppContext) -> (SidebarView, bool, bool) {
    h.window
        .update(cx, |wb, _, _| {
            (wb.sidebar_view, wb.sidebar_visible, wb.aux_visible)
        })
        .unwrap()
}

/// The open menu's labels, a `|` for each separator; a disabled entry ends in `~`.
fn menu(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .expect("a menu is open")
        .iter()
        .map(|e| match e {
            Entry::Separator => "|".to_string(),
            Entry::Item(i) => format!("{}{}", i.label, if i.enabled { "" } else { "~" }),
            Entry::Submenu(s) => format!("{} >", s.label),
        })
        .collect()
}

#[gpui::test]
fn no_activity_icon_is_inert(cx: &mut TestAppContext) {
    let h = setup(cx);
    for item in [
        "activity-files",
        "activity-search",
        "activity-scm",
        "activity-run",
        "activity-extensions",
        "activity-agents",
    ] {
        let before = state(&h, cx);
        h.click(cx, item);
        assert_ne!(state(&h, cx), before, "{item} did nothing");
    }
}

#[gpui::test]
fn run_and_debug_and_extensions_open_a_view_that_says_they_are_unavailable(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    for (item, view, title, message) in [
        (
            "activity-run",
            SidebarView::RunAndDebug,
            "Run and Debug",
            "Debugging is not available in notvscode.",
        ),
        (
            "activity-extensions",
            SidebarView::Extensions,
            "Extensions",
            "Extensions are not available in notvscode.",
        ),
    ] {
        h.click(cx, item);
        let (shown, visible, _) = state(&h, cx);
        assert_eq!((shown, visible), (view, true));
        let (t, m) = h
            .window
            .update(cx, |wb, _, cx| {
                (wb.sidebar_title(cx).to_string(), wb.sidebar_message())
            })
            .unwrap();
        assert_eq!(t, title);
        assert_eq!(m, Some(message));
        assert!(h.bounds(cx, "sidebar-message").is_some());
    }
}

#[gpui::test]
fn the_commands_for_those_views_open_them(cx: &mut TestAppContext) {
    let h = setup(cx);
    for (id, view) in [
        ("workbench.view.debug", SidebarView::RunAndDebug),
        ("workbench.view.extensions", SidebarView::Extensions),
    ] {
        h.window
            .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
            .unwrap();
        assert_eq!(state(&h, cx).0, view);
    }
    assert_eq!(
        h.resolves(cx, "cmd-shift-d").as_deref(),
        Some("workbench.view.debug")
    );
    assert_eq!(
        h.resolves(cx, "cmd-shift-x").as_deref(),
        Some("workbench.view.extensions")
    );
}

#[gpui::test]
fn the_agents_icon_toggles_the_secondary_side_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(state(&h, cx).2);
    h.click(cx, "activity-agents");
    assert!(!state(&h, cx).2);
    h.click(cx, "activity-agents");
    assert!(state(&h, cx).2);
}

#[gpui::test]
fn the_gear_opens_the_manage_menu_with_the_bundles_labels(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.click(cx, "activity-manage");
    assert_eq!(
        menu(&h, cx),
        [
            "Command Palette...",
            "|",
            "Settings",
            "Keyboard Shortcuts",
            "Snippets~",
            "Themes >",
        ]
    );
}

#[gpui::test]
fn the_themes_submenu_lists_the_color_theme_and_the_icon_theme(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.click(cx, "activity-manage");
    let entries = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .unwrap();
    let Some(Entry::Submenu(themes)) = entries.last() else {
        panic!("Themes is the last row");
    };
    let rows: Vec<(String, bool)> = themes
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some((i.label.to_string(), i.enabled)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Color Theme".to_string(), true),
            ("File Icon Theme".to_string(), true)
        ]
    );
}

#[test]
fn the_gear_is_the_only_bottom_item_and_is_called_manage() {
    assert_eq!(
        nv_shell::activity_bar::ACTIVITY_BOTTOM_ITEMS.map(|(_, label)| label),
        ["Manage"]
    );
}

#[gpui::test]
fn a_pending_entry_is_exactly_a_command_that_is_not_registered(cx: &mut TestAppContext) {
    let _h = setup(cx);
    fn check(entries: &[nv_shell::activity_bar::ManageEntry], cx: &mut TestAppContext) {
        use nv_shell::activity_bar::ManageEntry::*;
        for e in entries {
            match e {
                Command(id, _, pending) => {
                    let registered =
                        cx.update(|cx| cx.global::<nv_shell::globals::Commands>().0.contains(id));
                    assert_eq!(*pending, !registered, "{id}");
                }
                Submenu(_, inner) => check(inner, cx),
                Separator => {}
            }
        }
    }
    check(nv_shell::activity_bar::MANAGE_MENU, cx);
}

#[gpui::test]
fn choosing_settings_from_the_manage_menu_runs_open_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    cx.update(|cx| nv_shell::load_user_settings(cx, path.clone()));
    h.click(cx, "activity-manage");
    // The release that opened the menu runs nothing; rows take clicks after.
    cx.executor()
        .advance_clock(nv_widgets::context_menu::MOUSE_UP_ARM_DELAY * 2);
    cx.run_until_parked();
    // Command Palette..., a separator, Settings.
    h.click(cx, "context-menu-item-0-2");
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap()
    );
    // Open Settings now opens the Settings editor (`workbench.settings.editor` is `ui`).
    assert_eq!(h.title(cx), "Settings");
}

#[gpui::test]
fn there_is_no_accounts_icon(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(h.bounds(cx, "activity-accounts").is_none());
    assert!(h.bounds(cx, "activity-account").is_none());
    assert!(h.bounds(cx, "activity-manage").is_some());
}

fn title(h: &Harness, cx: &mut TestAppContext, icon: Icon, label: &str) -> String {
    h.window
        .update(cx, |wb, _, cx| wb.activity_title(icon, label, cx))
        .unwrap()
}

/// The titles (a keymap scan and a String each) are built when a tooltip opens, not while the
/// bar is drawn.
#[gpui::test]
fn drawing_the_activity_bar_builds_no_tooltip_titles(cx: &mut TestAppContext) {
    let h = setup(cx);
    let before = nv_shell::activity_bar::activity_title_builds();
    for _ in 0..3 {
        h.window
            .update(cx, |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
    }
    assert!(h.bounds(cx, "activity-manage").is_some());
    assert_eq!(nv_shell::activity_bar::activity_title_builds(), before);
    let _ = title(&h, cx, Icon::Files, "Explorer");
    assert_eq!(nv_shell::activity_bar::activity_title_builds(), before + 1);
}

#[gpui::test]
fn an_items_tooltip_is_its_name_and_its_keybinding(cx: &mut TestAppContext) {
    // `computeTitle`: `name (keybinding)`; the gear has no binding.
    let h = setup(cx);
    assert_eq!(
        title(&h, cx, Icon::Files, "Explorer"),
        "Explorer (\u{21e7}\u{2318}E)"
    );
    assert_eq!(
        title(&h, cx, Icon::SearchLarge, "Search"),
        "Search (\u{21e7}\u{2318}F)"
    );
    assert_eq!(title(&h, cx, Icon::SettingsGear, "Manage"), "Manage");
    assert_eq!(title(&h, cx, Icon::Agent, "Agents"), "Agents");
}

#[gpui::test]
fn agents_is_drawn_active_while_the_secondary_side_bar_shows(cx: &mut TestAppContext) {
    let h = setup(cx);
    assert!(state(&h, cx).2, "the default window shows it");
    assert!(h.bounds(cx, "activity-agents-indicator").is_some());
    h.click(cx, "activity-agents");
    assert!(h.bounds(cx, "activity-agents-indicator").is_none());
    h.click(cx, "activity-agents");
    assert!(h.bounds(cx, "activity-agents-indicator").is_some());
}

#[gpui::test]
fn focus_side_bar_keeps_the_references_view(cx: &mut TestAppContext) {
    let h = setup(cx);
    h.window
        .update(cx, |wb, _, _| wb.sidebar_view = SidebarView::References)
        .unwrap();
    cx.update(|cx| {
        h.window
            .update(cx, |wb, window, cx| {
                wb.run_command("workbench.action.focusSideBar", window, cx)
            })
            .unwrap()
    });
    cx.run_until_parked();
    assert_eq!(state(&h, cx).0, SidebarView::References);
}
