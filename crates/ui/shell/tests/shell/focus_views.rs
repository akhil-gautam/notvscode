//! "Focus on {0} View" for every view the app implements (`registerFocusViewAction`, 1.143.0
//! WB 7651325): `<view>.focus` or the view's `focusCommand`, under the container's title, and
//! `openView(id, true)` when run.
use crate::support::{self, Harness};

use gpui::TestAppContext;
use nv_shell::{
    Commands, panel::PanelView, panes, quick_input::QuickKind, search_view::SidebarView,
};

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The labels the Command Palette lists.
fn palette(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.quick.as_ref().expect("the palette is open");
            assert!(matches!(q.kind, QuickKind::Access(_)));
            q.picker
                .read(cx)
                .items()
                .iter()
                .map(|i| i.label.clone())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn every_implemented_view_has_its_focus_command(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let title = |cx: &mut TestAppContext, id: &str| {
        cx.update(|cx| {
            cx.global::<Commands>()
                .0
                .get(id)
                .map(|e| e.meta.display_title())
        })
    };
    for (id, want) in [
        (
            "workbench.files.action.focusOpenEditorsView",
            "Explorer: Focus on Open Editors View",
        ),
        (
            "workbench.explorer.fileView.focus",
            "Explorer: Focus on Folders View",
        ),
        ("outline.focus", "Explorer: Focus on Outline View"),
        ("timeline.focus", "Explorer: Focus on Timeline View"),
        (
            "workbench.view.search.focus",
            "Search: Focus on Search View",
        ),
        (
            "workbench.scm.focus",
            "Source Control: Focus on Changes View",
        ),
        (
            "workbench.panel.markers.view.focus",
            "Problems: Focus on Problems View",
        ),
        (
            "workbench.panel.output.focus",
            "Output: Focus on Output View",
        ),
        ("terminal.focus", "Terminal: Focus on Terminal View"),
        (
            "references-view.tree.focus",
            "References: Focus on Reference Search Results View",
        ),
    ] {
        assert_eq!(title(cx, id).as_deref(), Some(want), "{id}");
    }
    // Every Explorer pane's focus command is one of them.
    let mut p = panes::Panes::default();
    panes::register_explorer_panes(&mut p);
    for id in [panes::FOLDERS, panes::OUTLINE, panes::TIMELINE] {
        let command = p.spec(id).unwrap().focus_command;
        assert!(title(cx, command).is_some(), "{command}");
    }
}

#[gpui::test]
fn the_palette_lists_the_views_focus_commands(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let rows = palette(&h, cx);
    // No folder open: the Explorer shows the empty view, whose name the same focus command
    // carries (`createEmptyViewDescriptor`, `DO.NAME` = "No Folder Opened", WB 16661037).
    assert!(
        rows.iter()
            .any(|r| r == "Explorer: Focus on No Folder Opened View"),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|r| r == "Explorer: Focus on Folders View"));
    for label in [
        "Explorer: Focus on Open Editors View",
        "Search: Focus on Search View",
        "Source Control: Focus on Changes View",
        "Problems: Focus on Problems View",
        "Output: Focus on Output View",
        "Terminal: Focus on Terminal View",
    ] {
        assert!(rows.iter().any(|r| r == label), "{label} is not listed");
    }
    // Listed while the References view exists (`reference-list.isActive`).
    assert!(
        !rows
            .iter()
            .any(|r| r == "References: Focus on Reference Search Results View")
    );
}

#[gpui::test]
fn focus_on_folders_view_shows_the_explorer_and_expands_the_pane(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let ws = h.dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("a.txt"), "a").unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.open_folder(ws, window, cx))
        .unwrap();
    cx.run_until_parked();
    // With a folder: the Folders view's name.
    let rows = palette(&h, cx);
    assert!(rows.iter().any(|r| r == "Explorer: Focus on Folders View"));
    assert!(
        !rows
            .iter()
            .any(|r| r == "Explorer: Focus on No Folder Opened View")
    );
    cx.simulate_keystrokes(h.any, "escape");
    run(&h, cx, "workbench.view.search.focus");
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.sidebar_view, SidebarView::Search);
            wb.set_explorer_pane_collapsed(panes::FOLDERS, true);
        })
        .unwrap();
    run(&h, cx, "workbench.explorer.fileView.focus");
    h.window
        .update(cx, |wb, window, _| {
            assert!(wb.sidebar_visible);
            assert_eq!(wb.sidebar_view, SidebarView::Explorer);
            assert!(!wb.explorer_pane_collapsed(panes::FOLDERS));
            assert!(
                wb.explorer_focus.is_focused(window),
                "the tree has the focus"
            );
        })
        .unwrap();
}

#[gpui::test]
fn focus_on_a_panel_or_side_bar_view_shows_it_focused(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run(&h, cx, "workbench.panel.output.focus");
    h.window
        .update(cx, |wb, window, cx| {
            assert!(wb.panel_visible);
            assert_eq!(wb.panel_view, PanelView::Output);
            assert!(wb.panel_focus.contains_focused(window, cx));
        })
        .unwrap();
    run(&h, cx, "workbench.panel.markers.view.focus");
    h.window
        .update(cx, |wb, _, _| {
            assert_eq!(wb.panel_view, PanelView::Problems)
        })
        .unwrap();
    run(&h, cx, "workbench.scm.focus");
    h.window
        .update(cx, |wb, _, _| {
            assert!(wb.sidebar_visible);
            assert_eq!(wb.sidebar_view, SidebarView::Scm);
        })
        .unwrap();
}
