//! Split commands, layout presets and the group commands on the editor grid.
use crate::support;

use gpui::{TestAppContext, VisualTestContext, px, size};
use nv_shell::editor_layout::{
    JOIN_ORDER, PRESETS, move_candidates, orthogonal_direction, preset_layout,
    side_by_side_direction, sizing_from,
};
use nv_workspace::OpenMode;
use nv_workspace::grid::{Direction, Layout, LayoutGroup, Rect, Sizing, leaf_count};
use support::{Harness, setup};

/// A layout's shape: a leaf is ".", a branch "H(...)" for orientation 0 or "V(...)".
fn structure(l: &Layout) -> String {
    fn branch(entries: &[LayoutGroup], orientation: u8) -> String {
        let letter = if orientation == 0 { 'H' } else { 'V' };
        let inner: String = entries
            .iter()
            .map(|e| match &e.groups {
                Some(g) if !g.is_empty() => branch(g, 1 - orientation),
                _ => ".".to_string(),
            })
            .collect();
        format!("{letter}({inner})")
    }
    branch(&l.groups, l.orientation)
}

#[test]
fn every_preset_has_the_bundle_layout() {
    let want = [
        (
            "workbench.action.editorLayoutSingle",
            "Single Column Editor Layout",
            "H(.)",
            1,
        ),
        (
            "workbench.action.editorLayoutTwoColumns",
            "Two Columns Editor Layout",
            "H(..)",
            2,
        ),
        (
            "workbench.action.editorLayoutThreeColumns",
            "Three Columns Editor Layout",
            "H(...)",
            3,
        ),
        (
            "workbench.action.editorLayoutTwoRows",
            "Two Rows Editor Layout",
            "V(..)",
            2,
        ),
        (
            "workbench.action.editorLayoutThreeRows",
            "Three Rows Editor Layout",
            "V(...)",
            3,
        ),
        (
            "workbench.action.editorLayoutTwoByTwoGrid",
            "Grid Editor Layout (2x2)",
            "H(V(..)V(..))",
            4,
        ),
        (
            "workbench.action.editorLayoutTwoColumnsBottom",
            "Two Columns Bottom Editor Layout",
            "V(.H(..))",
            3,
        ),
        (
            "workbench.action.editorLayoutTwoRowsRight",
            "Two Rows Right Editor Layout",
            "H(.V(..))",
            3,
        ),
    ];
    assert_eq!(PRESETS.len(), want.len());
    for ((id, title, json), (wid, wtitle, shape, leaves)) in PRESETS.iter().zip(want) {
        assert_eq!((*id, *title), (wid, wtitle));
        let layout = preset_layout(id).unwrap_or_else(|| panic!("{json}"));
        assert_eq!(structure(&layout), shape, "{id}");
        assert_eq!(leaf_count(&layout), leaves, "{id}");
    }
    assert!(preset_layout("nope").is_none());
}

#[test]
fn side_by_side_follows_the_setting() {
    assert_eq!(side_by_side_direction(None), Direction::Right);
    assert_eq!(side_by_side_direction(Some("right")), Direction::Right);
    assert_eq!(side_by_side_direction(Some("down")), Direction::Down);
    assert_eq!(side_by_side_direction(Some("diagonal")), Direction::Right);
    assert_eq!(orthogonal_direction(None), Direction::Down);
    assert_eq!(orthogonal_direction(Some("down")), Direction::Right);
}

#[test]
fn the_sizing_setting_maps_to_the_three_styles() {
    assert_eq!(sizing_from(None), Sizing::Auto);
    assert_eq!(sizing_from(Some("auto")), Sizing::Auto);
    assert_eq!(sizing_from(Some("distribute")), Sizing::Distribute);
    assert_eq!(sizing_from(Some("split")), Sizing::Split);
    assert_eq!(sizing_from(Some("x")), Sizing::Auto);
}

#[test]
fn join_tries_right_then_down_then_left_then_up() {
    use Direction::*;
    assert_eq!(JOIN_ORDER, [Right, Down, Left, Up]);
}

#[test]
fn a_moved_group_falls_back_to_the_other_axis_when_the_direction_has_no_neighbour() {
    use Direction::*;
    assert_eq!(move_candidates(Left), [Left, Up, Down]);
    assert_eq!(move_candidates(Right), [Right, Up, Down]);
    assert_eq!(move_candidates(Up), [Up, Left, Right]);
    assert_eq!(move_candidates(Down), [Down, Left, Right]);
}

fn show(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .enumerate()
                .map(|(gi, g)| {
                    let tabs: Vec<String> = g
                        .tabs()
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            let active = if g.active_index() == Some(i) { "*" } else { "" };
                            let name = wb.doc(t.doc).map(|d| d.file_name()).unwrap_or_default();
                            format!("{active}{name}")
                        })
                        .collect();
                    let mark = if gi == wb.groups.active_index() {
                        ">"
                    } else {
                        ""
                    };
                    format!("{mark}[{}]", tabs.join(" "))
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap()
}

fn open_all(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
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

fn keys(h: &Harness, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(h.any, keys);
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn grid_shape(h: &Harness, cx: &mut TestAppContext) -> String {
    h.window
        .update(cx, |wb, _, _| structure(&wb.groups.get_layout()))
        .unwrap()
}

fn set(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, _, _| wb.settings.set_user(Some(json)).unwrap())
        .unwrap();
    cx.run_until_parked();
}

/// Views of document number `doc` (in open order).
fn views_of(h: &Harness, cx: &mut TestAppContext, name: &str) -> usize {
    h.window
        .update(cx, |wb, _, _| {
            wb.documents
                .iter()
                .find(|d| d.file_name() == name)
                .map_or(0, |d| d.views().count())
        })
        .unwrap()
}

fn groups_showing(h: &Harness, cx: &mut TestAppContext, name: &str) -> usize {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .filter(|g| {
                    g.tabs()
                        .iter()
                        .any(|t| wb.doc(t.doc).is_some_and(|d| d.file_name() == name))
                })
                .count()
        })
        .unwrap()
}

fn tabs_of(h: &Harness, cx: &mut TestAppContext) -> Vec<Vec<String>> {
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

fn active_group(h: &Harness, cx: &mut TestAppContext) -> usize {
    h.window
        .update(cx, |wb, _, _| wb.groups.active_index())
        .unwrap()
}

/// The rectangle of group `i` once the frame has been drawn.
fn rect(h: &Harness, cx: &mut TestAppContext, i: usize) -> Option<Rect> {
    h.bounds(cx, "editor-card");
    h.window
        .update(cx, |wb, _, _| wb.groups.rect_of(i))
        .unwrap()
}

#[track_caller]
fn near(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 1.5, "{what}: {a} vs {b}");
}

fn extent(h: &Harness, cx: &mut TestAppContext) -> (f32, f32) {
    h.bounds(cx, "editor-card");
    h.window
        .update(cx, |wb, window, _| wb.editor_extent(window))
        .unwrap()
}

/// `n` columns showing a.txt, b.txt, c.txt... in order, group 0 active.
fn columns(h: &Harness, cx: &mut TestAppContext, names: &[&str]) {
    open_all(h, cx, &names[..1]);
    for n in &names[1..] {
        run(h, cx, "workbench.action.newGroupRight");
        open_all(h, cx, &[n]);
    }
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(0, window, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn cmd_backslash_copies_the_editor_into_a_new_group_on_the_right_and_focuses_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    keys(&h, cx, "cmd-\\");
    assert_eq!(show(&h, cx), "[*a.txt] >[*a.txt]");
    assert_eq!(views_of(&h, cx, "a.txt"), 2);
    let (r0, r1) = (rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap());
    near(r0.x, 0., "x");
    near(r1.x, r0.w, "adjacent");
    near(r0.w, r1.w, "equal widths");
    assert_eq!(active_group(&h, cx), 1);
}

#[gpui::test]
fn cmd_backslash_on_an_empty_window_adds_an_empty_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    keys(&h, cx, "cmd-\\");
    assert_eq!(show(&h, cx), "[] >[]");
}

#[gpui::test]
fn the_open_side_by_side_direction_setting_down_makes_cmd_backslash_split_downwards(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    set(
        &h,
        cx,
        r#"{"workbench.editor.openSideBySideDirection":"down"}"#,
    );
    keys(&h, cx, "cmd-\\");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    let (r0, r1) = (rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap());
    near(r1.y, r0.h, "below");
}

#[gpui::test]
fn split_orthogonal_goes_the_other_way(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.splitEditorOrthogonal");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    let h2 = setup(cx);
    open_all(&h2, cx, &["a.txt"]);
    set(
        &h2,
        cx,
        r#"{"workbench.editor.openSideBySideDirection":"down"}"#,
    );
    run(&h2, cx, "workbench.action.splitEditorOrthogonal");
    assert_eq!(grid_shape(&h2, cx), "H(..)");
}

#[gpui::test]
fn the_four_directional_splits_place_the_new_group_on_that_side(cx: &mut TestAppContext) {
    for (id, new_first, vertical) in [
        ("workbench.action.splitEditorUp", true, true),
        ("workbench.action.splitEditorDown", false, true),
        ("workbench.action.splitEditorLeft", true, false),
        ("workbench.action.splitEditorRight", false, false),
    ] {
        let h = setup(cx);
        open_all(&h, cx, &["a.txt"]);
        run(&h, cx, id);
        assert_eq!(
            grid_shape(&h, cx),
            if vertical { "V(..)" } else { "H(..)" },
            "{id}"
        );
        let new = if new_first { 0 } else { 1 };
        assert_eq!(active_group(&h, cx), new, "{id}: the new group is active");
        assert_eq!(tabs_of(&h, cx), vec![vec!["a.txt".to_string()]; 2], "{id}");
        let (first, second) = (rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap());
        if vertical {
            assert!(second.y > first.y, "{id}");
        } else {
            assert!(second.x > first.x, "{id}");
        }
    }
}

#[gpui::test]
fn cmd_k_cmd_backslash_runs_split_editor_up(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    // Five commands share the chord; the keymap keeps the last id in ascending order.
    let ctx = h.context(cx);
    let chords: Vec<_> = ["cmd-k", "cmd-\\"]
        .into_iter()
        .map(|k| nv_shell::keys::to_chord(&gpui::Keystroke::parse(k).unwrap()).unwrap())
        .collect();
    let resolved = cx.update(|cx| {
        let km = &cx.global::<nv_shell::KeymapGlobal>().keymap;
        match km.resolve_chords(&chords[..1], &chords[1..], &ctx).0 {
            nv_keymap::Resolution::Match { command, .. } => Some(command),
            _ => None,
        }
    });
    assert_eq!(resolved.as_deref(), Some("workbench.action.splitEditorUp"));
    keys(&h, cx, "cmd-k cmd-\\");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    assert_eq!(active_group(&h, cx), 0);
}

#[gpui::test]
fn a_split_next_to_a_nested_group_nests_when_the_axis_differs(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    run(&h, cx, "workbench.action.splitEditorDown");
    assert_eq!(grid_shape(&h, cx), "H(.V(..))");
    assert_eq!(tabs_of(&h, cx).len(), 3);
    let (a, b, c) = (
        rect(&h, cx, 0).unwrap(),
        rect(&h, cx, 1).unwrap(),
        rect(&h, cx, 2).unwrap(),
    );
    assert!(b.x > a.x && near_eq(b.x, c.x) && c.y > b.y);
}

fn near_eq(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.5
}

#[gpui::test]
fn splitting_a_right_clicked_tab_copies_that_tab_not_the_active_one(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    let doc = h.window.update(cx, |wb, _, _| wb.group_docs(0)[0]).unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.splitEditor",
                &nv_shell::groups::target_args(0, doc),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    let tabs = tabs_of(&h, cx);
    assert_eq!(tabs[1], vec!["a.txt".to_string()], "{tabs:?}");
    assert_eq!(tabs[0], vec!["a.txt".to_string(), "b.txt".to_string()]);
}

#[gpui::test]
fn splitting_with_auto_sizing_equalises_equal_groups_and_halves_the_active_one_otherwise(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.splitEditor");
    run(&h, cx, "workbench.action.splitEditor");
    let w = extent(&h, cx).0;
    for i in 0..3 {
        near(rect(&h, cx, i).unwrap().w, w / 3., "thirds");
    }
    // Uneven groups: the active one halves, the first keeps its size. The last group grows
    // first so that its halves stay over the 220 px minimum (a halve under it would be raised
    // by `SplitView`'s resize clamp, taking the room from the others).
    h.window
        .update(cx, |wb, _, _| wb.groups.drag_sash(&[], 1, -100.))
        .unwrap();
    let before = rect(&h, cx, 0).unwrap().w;
    run(&h, cx, "workbench.action.splitEditor");
    near(rect(&h, cx, 0).unwrap().w, before, "first group unchanged");
    let (third, fourth) = (rect(&h, cx, 2).unwrap().w, rect(&h, cx, 3).unwrap().w);
    near(third, fourth, "the split group halves");
}

#[gpui::test]
fn each_preset_builds_its_shape_and_keeps_every_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    let shapes = [
        "H(.)",
        "H(..)",
        "H(...)",
        "V(..)",
        "V(...)",
        "H(V(..)V(..))",
        "V(.H(..))",
        "H(.V(..))",
    ];
    for ((id, _, _), shape) in PRESETS.iter().zip(shapes) {
        let id: &'static str = id;
        run(&h, cx, id);
        assert_eq!(grid_shape(&h, cx), shape, "{id}");
        let mut all: Vec<String> = tabs_of(&h, cx).into_iter().flatten().collect();
        all.sort();
        all.dedup();
        assert_eq!(all, ["a.txt", "b.txt", "c.txt"], "{id}");
    }
    run(&h, cx, "workbench.action.editorLayoutSingle");
    let tabs = tabs_of(&h, cx);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].len(), 3);
}

#[gpui::test]
fn going_from_four_groups_to_two_columns_merges_the_extra_groups_into_the_last_one(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.editorLayoutTwoByTwoGrid");
    for (i, name) in ["a.txt", "b.txt", "c.txt", "d.txt"].into_iter().enumerate() {
        let path = h.file(name, name);
        h.window
            .update(cx, |wb, window, cx| {
                wb.groups.focus_group(i);
                wb.open_path_with(path, OpenMode::Pinned, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
    }
    assert_eq!(tabs_of(&h, cx).len(), 4);
    run(&h, cx, "workbench.action.editorLayoutTwoColumns");
    let tabs = tabs_of(&h, cx);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[0], ["a.txt"]);
    assert_eq!(tabs[1], ["b.txt", "c.txt", "d.txt"]);
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        assert_eq!(
            views_of(&h, cx, name),
            groups_showing(&h, cx, name),
            "{name}"
        );
    }
}

#[gpui::test]
fn new_group_commands_add_an_empty_group_and_activate_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.newGroupRight");
    assert_eq!(show(&h, cx), "[*a.txt] >[]");
    run(&h, cx, "workbench.action.newGroupLeft");
    // The new group goes left of the active (empty) one.
    assert_eq!(show(&h, cx), "[*a.txt] >[] []");
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.newGroupBelow");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    assert_eq!(show(&h, cx), "[*a.txt] >[]");
    run(&h, cx, "workbench.action.newGroupAbove");
    assert_eq!(show(&h, cx), "[*a.txt] >[] []");
}

#[gpui::test]
fn join_two_groups_merges_into_the_neighbour_on_the_right_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    assert_eq!(active_group(&h, cx), 0);
    run(&h, cx, "workbench.action.joinTwoGroups");
    assert_eq!(tabs_of(&h, cx), vec![vec!["b.txt", "a.txt"], vec!["c.txt"]]);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.joinTwoGroups");
    assert_eq!(tabs_of(&h, cx), vec![vec!["b.txt", "a.txt", "c.txt"]]);
    assert_eq!(grid_shape(&h, cx), "H(.)");
}

#[gpui::test]
fn join_all_groups_collapses_to_the_active_group_in_recency_order(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    for g in [0, 2, 1] {
        h.window
            .update(cx, |wb, window, cx| wb.focus_group(g, window, cx))
            .unwrap();
    }
    run(&h, cx, "workbench.action.joinAllGroups");
    assert_eq!(tabs_of(&h, cx), vec![vec!["b.txt", "c.txt", "a.txt"]]);
    // The active group's visible editor stays visible (`mergeAllGroups`' `inactive: true`).
    assert_eq!(show(&h, cx), ">[*b.txt c.txt a.txt]");
    assert_eq!(grid_shape(&h, cx), "H(.)");
}

#[gpui::test]
fn move_active_group_left_swaps_with_the_left_neighbour(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.moveActiveEditorGroupLeft");
    assert_eq!(show(&h, cx), ">[*b.txt] [*a.txt]");
    // The left edge, with no other neighbour: nothing changes.
    run(&h, cx, "workbench.action.moveActiveEditorGroupLeft");
    assert_eq!(show(&h, cx), ">[*b.txt] [*a.txt]");
    // In a 2x2 grid Left from the left column goes through the Up/Down neighbour.
    let h = setup(cx);
    run(&h, cx, "workbench.action.editorLayoutTwoByTwoGrid");
    open_all(&h, cx, &["a.txt"]);
    assert_eq!(grid_shape(&h, cx), "H(V(..)V(..))");
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(0, window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.moveActiveEditorGroupLeft");
    // Up has no neighbour for the top-left group, Down is the bottom-left group; the group
    // re-inserts on its Left side: its own column opens a new column to the left.
    assert_eq!(tabs_of(&h, cx).len(), 4);
    assert_eq!(active_group(&h, cx), 0);
}

#[gpui::test]
fn move_active_group_up_in_a_row_uses_the_orthogonal_fallback(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.moveActiveEditorGroupUp");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    let (e_w, e_h) = extent(&h, cx);
    let (a, b) = (rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap());
    near(a.y, 0., "a on top");
    near(a.h, e_h / 2., "a half");
    near(b.y, e_h / 2., "b below");
    near(a.w, e_w, "full width");
    assert_eq!(tabs_of(&h, cx)[0], ["a.txt"]);
    assert_eq!(active_group(&h, cx), 0);
}

#[gpui::test]
fn duplicate_active_group_right_copies_every_tab_into_a_new_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.duplicateActiveEditorGroupRight");
    assert_eq!(show(&h, cx), "[a.txt *b.txt] >[a.txt *b.txt]");
}

#[gpui::test]
fn focus_commands_wrap_around_the_edges(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    let focus = |h: &Harness, cx: &mut TestAppContext, g: usize| {
        h.window
            .update(cx, |wb, window, cx| wb.focus_group(g, window, cx))
            .unwrap()
    };
    focus(&h, cx, 2);
    run(&h, cx, "workbench.action.focusRightGroup");
    assert_eq!(active_group(&h, cx), 0);
    run(&h, cx, "workbench.action.focusLeftGroup");
    assert_eq!(active_group(&h, cx), 2);
    run(&h, cx, "workbench.action.focusRightGroupWithoutWrap");
    assert_eq!(active_group(&h, cx), 2);
    focus(&h, cx, 0);
    run(&h, cx, "workbench.action.focusLeftGroupWithoutWrap");
    assert_eq!(active_group(&h, cx), 0);
    run(&h, cx, "workbench.action.focusRightGroupWithoutWrap");
    assert_eq!(active_group(&h, cx), 1);
}

#[gpui::test]
fn focus_above_and_below_follow_the_grid(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.editorLayoutTwoRows");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.focusAboveGroup");
    assert_eq!(active_group(&h, cx), 0);
    run(&h, cx, "workbench.action.focusBelowGroup");
    assert_eq!(active_group(&h, cx), 1);
    keys(&h, cx, "cmd-k cmd-up");
    assert_eq!(active_group(&h, cx), 0);
    keys(&h, cx, "cmd-k cmd-down");
    assert_eq!(active_group(&h, cx), 1);
    // H(V(..).) from the lower-left group, Right is the right group.
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.editorLayoutTwoColumns");
    run(&h, cx, "workbench.action.focusFirstEditorGroup");
    run(&h, cx, "workbench.action.splitEditorDown");
    assert_eq!(grid_shape(&h, cx), "H(V(..).)");
    assert_eq!(active_group(&h, cx), 1);
    run(&h, cx, "workbench.action.focusRightGroup");
    assert_eq!(active_group(&h, cx), 2);
}

#[gpui::test]
fn cmd_k_arrow_moves_the_group_and_cmd_k_shift_cmd_w_closes_all_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    keys(&h, cx, "cmd-k left");
    assert_eq!(show(&h, cx), ">[*b.txt] [*a.txt]");
    // A dirty editor: one confirmation.
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    keys(&h, cx, "cmd-k shift-cmd-w");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(show(&h, cx), ">[*b.txt] [*a.txt]");
    keys(&h, cx, "cmd-k shift-cmd-w");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(show(&h, cx), ">[]");
}

#[gpui::test]
fn close_all_groups_closes_pinned_editors_too_and_keeps_one_empty_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.pinEditor");
    run(&h, cx, "workbench.action.closeAllGroups");
    assert_eq!(grid_shape(&h, cx), "H(.)");
    assert_eq!(h.tabs(cx), 0);
    assert_eq!(show(&h, cx), ">[]");
}

#[gpui::test]
fn toggle_maximize_hides_the_other_groups_and_the_keys_follow(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    assert!(h.context_true(cx, "editorPartMultipleEditorGroups"));
    assert!(!h.context_true(cx, "editorPartMaximizedEditorGroup"));
    let before = (rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap());
    keys(&h, cx, "cmd-k cmd-m");
    assert!(h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert!(rect(&h, cx, 1).is_none());
    let (w, hh) = extent(&h, cx);
    let r = rect(&h, cx, 0).unwrap();
    near(r.w, w, "fills");
    near(r.h, hh, "fills");
    keys(&h, cx, "cmd-k cmd-m");
    assert!(!h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert_eq!((rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap()), before);
}

#[gpui::test]
fn toggle_maximize_with_one_group_does_nothing(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.toggleMaximizeEditorGroup");
    assert!(!h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert!(!h.context_true(cx, "editorPartMultipleEditorGroups"));
}

#[gpui::test]
fn expand_gives_the_active_group_the_room_and_toggle_widths_reverts_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(1, window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.minimizeOtherEditors");
    near(rect(&h, cx, 0).unwrap().w, 220., "a at its minimum");
    near(rect(&h, cx, 2).unwrap().w, 220., "c at its minimum");
    run(&h, cx, "workbench.action.toggleEditorWidths");
    let w = extent(&h, cx).0;
    for i in 0..3 {
        near(rect(&h, cx, i).unwrap().w, w / 3., "thirds");
    }
    run(&h, cx, "workbench.action.minimizeOtherEditors");
    run(&h, cx, "workbench.action.evenEditorWidths");
    for i in 0..3 {
        near(rect(&h, cx, i).unwrap().w, w / 3., "thirds again");
    }
}

#[gpui::test]
fn even_editor_widths_has_the_vs_151_1_cmd_k_equal_binding(cx: &mut TestAppContext) {
    use nv_keymap::{
        Resolution,
        editor_model::{Show, Sort},
    };

    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);

    let rows = h
        .window
        .update(cx, |wb, _, cx| {
            wb.keybindings_model(cx).rows(
                "workbench.action.evenEditorWidths",
                Sort::Alphabetical,
                Show::All,
            )
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label(), "View: Reset Editor Group Sizes");
    assert_eq!(rows[0].key.as_deref(), Some("cmd+k ="));
    assert_eq!(
        rows[0].when.as_deref(),
        Some("editorPartMultipleEditorGroups")
    );

    let defaults: serde_json::Value = serde_json::from_str(&nv_jsonc::strip_comments(
        nv_keymap::Keymap::default_macos_json(),
    ))
    .unwrap();
    let with_chord: Vec<_> = defaults
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["key"].as_str() == Some("cmd+k ="))
        .collect();
    assert_eq!(with_chord.len(), 1, "only this default uses cmd+k =");

    let cmd_k = nv_keymap::parse_key_sequence("cmd+k").unwrap();
    let eq = nv_keymap::parse_key_sequence("=").unwrap().remove(0);
    assert!(h.context_true(cx, "editorPartMultipleEditorGroups"));
    let multi_ctx = h.context(cx);
    let r = h
        .window
        .update(cx, |_, _, cx| {
            cx.global::<nv_shell::KeymapGlobal>()
                .keymap
                .resolve(&cmd_k, &eq, &multi_ctx)
        })
        .unwrap();
    assert!(
        matches!(r, Resolution::Match { ref command, .. } if command == "workbench.action.evenEditorWidths"),
        "cmd+k then = resolves to evenEditorWidths with multiple groups: {r:?}"
    );

    keys(&h, cx, "cmd-shift-p");
    cx.simulate_input(h.any, "reset editor group sizes");
    let (label, binding) = h
        .window
        .update(cx, |wb, _, cx| {
            let p = wb.quick.as_ref().unwrap().picker.read(cx);
            let i = p.active().unwrap();
            (p.items()[i].label.clone(), p.items()[i].keybinding.clone())
        })
        .unwrap();
    assert_eq!(label, "View: Reset Editor Group Sizes");
    assert_eq!(binding.as_deref(), Some("⌘K ="));
    keys(&h, cx, "escape");

    h.window
        .update(cx, |wb, _, _| {
            wb.groups.drag_sash(&[], 0, 150.);
        })
        .unwrap();
    cx.run_until_parked();
    keys(&h, cx, "cmd-k =");
    let w = extent(&h, cx).0;
    near(
        rect(&h, cx, 0).unwrap().w,
        w / 2.,
        "left half after cmd+k =",
    );
    near(
        rect(&h, cx, 1).unwrap().w,
        w / 2.,
        "right half after cmd+k =",
    );

    let mut one_group = h.context(cx);
    one_group.set_bool("editorPartMultipleEditorGroups", false);
    let r = h
        .window
        .update(cx, |_, _, cx| {
            cx.global::<nv_shell::KeymapGlobal>()
                .keymap
                .resolve(&cmd_k, &eq, &one_group)
        })
        .unwrap();
    assert!(
        !matches!(r, Resolution::Match { ref command, .. } if command == "workbench.action.evenEditorWidths"),
        "when clause gates the binding on one group: {r:?}"
    );
}

#[gpui::test]
fn maximize_editor_hide_sidebar_hides_both_side_bars_and_maximizes(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.maximizeEditorHideSidebar");
    let (side, aux) = h
        .window
        .update(cx, |wb, _, _| (wb.sidebar_visible, wb.aux_visible))
        .unwrap();
    assert!(side, "no editor open: nothing changes");
    assert!(aux);
    columns(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.maximizeEditorHideSidebar");
    let (side, aux) = h
        .window
        .update(cx, |wb, _, _| (wb.sidebar_visible, wb.aux_visible))
        .unwrap();
    assert!(!side && !aux);
    assert!(h.context_true(cx, "editorPartMaximizedEditorGroup"));
}

#[gpui::test]
fn a_group_created_while_the_active_one_is_expanded_is_expanded_too(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    run(&h, cx, "workbench.action.minimizeOtherEditors");
    run(&h, cx, "workbench.action.newGroupRight");
    let (a, new) = h
        .window
        .update(cx, |wb, _, _| {
            (
                wb.groups.is_group_expanded(0),
                wb.groups.is_group_expanded(1),
            )
        })
        .unwrap();
    assert!(new && !a);
}

#[gpui::test]
fn flip_layout_turns_columns_into_rows_and_back(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "alt-cmd-0");
    assert_eq!(grid_shape(&h, cx), "V(..)");
    let (_, e_h) = extent(&h, cx);
    near(rect(&h, cx, 0).unwrap().h, e_h / 2., "equal");
    keys(&h, cx, "alt-cmd-0");
    assert_eq!(grid_shape(&h, cx), "H(..)");
}

#[gpui::test]
fn applying_a_layout_never_leaves_a_view_for_a_missing_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    for (id, _, _) in PRESETS.iter().chain(PRESETS.iter().rev()) {
        let id: &'static str = id;
        run(&h, cx, id);
        for name in ["a.txt", "b.txt"] {
            assert_eq!(
                views_of(&h, cx, name),
                groups_showing(&h, cx, name),
                "{id} {name}"
            );
        }
    }
}

#[gpui::test]
fn shrinking_the_window_with_a_grid_keeps_every_group_at_its_minimum(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.editorLayoutTwoByTwoGrid");
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(500.), px(300.)));
    cx.run_until_parked();
    for i in 0..4 {
        let r = rect(&h, cx, i).unwrap();
        assert!(r.w >= 219.5 && r.h >= 69.5, "{r:?}");
    }
}

#[gpui::test]
fn the_maximize_button_shows_only_while_a_group_is_maximized_and_click_restores(
    cx: &mut TestAppContext,
) {
    // `toggleMaximizeEditorGroup`'s EditorTitle item has `when: editorPartMaximizedEditorGroup`,
    // the `screen-full` icon and the toggled title "Unmaximize Group".
    assert_eq!(
        nv_shell::editor_layout::UNMAXIMIZE_TITLE,
        "Unmaximize Group"
    );
    assert_eq!(
        nv_shell::editor_layout::UNMAXIMIZE_ICON,
        nv_icons::Icon::ScreenFull
    );
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    assert!(
        h.bounds(cx, "editor-maximize").is_none(),
        "one group: no button"
    );
    run(&h, cx, "workbench.action.splitEditor");
    assert!(
        h.bounds(cx, "editor-maximize").is_none() && h.bounds(cx, "editor-maximize-n").is_none(),
        "two groups, none maximized: no button"
    );
    keys(&h, cx, "cmd-k cmd-m");
    assert!(h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert!(
        h.bounds(cx, "editor-maximize").is_some() || h.bounds(cx, "editor-maximize-n").is_some(),
        "the maximized group's title has the button"
    );
    let button = if h.bounds(cx, "editor-maximize").is_some() {
        "editor-maximize"
    } else {
        "editor-maximize-n"
    };
    h.click(cx, button);
    assert!(!h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert!(
        h.bounds(cx, "editor-maximize").is_none() && h.bounds(cx, "editor-maximize-n").is_none()
    );
}

#[gpui::test]
fn an_empty_maximized_group_draws_the_button_too(cx: &mut TestAppContext) {
    let h = setup(cx);
    run(&h, cx, "workbench.action.newGroupRight");
    keys(&h, cx, "cmd-k cmd-m");
    assert!(h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert!(
        h.bounds(cx, "editor-maximize").is_some() || h.bounds(cx, "editor-maximize-n").is_some()
    );
}

#[gpui::test]
fn activating_a_group_while_another_is_maximized_leaves_maximize_and_shows_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt"]);
    keys(&h, cx, "cmd-k cmd-m");
    assert!(h.context_true(cx, "editorPartMaximizedEditorGroup"));
    assert!(rect(&h, cx, 1).is_none());
    keys(&h, cx, "cmd-2");
    assert_eq!(active_group(&h, cx), 1);
    assert!(
        !h.context_true(cx, "editorPartMaximizedEditorGroup"),
        "the grid left maximize"
    );
    let r = rect(&h, cx, 1).expect("group 2 is visible");
    assert!(r.w > 0. && r.h > 0., "{r:?}");
    assert!(rect(&h, cx, 0).is_some());
    cx.simulate_input(h.any, "z");
    assert!(
        h.text(cx).starts_with('z'),
        "typed into the visible editor: {}",
        h.text(cx)
    );
}

#[gpui::test]
fn join_all_and_layout_presets_keep_the_targets_visible_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    // Group 0 (a.txt) is active: Join All keeps a.txt showing (`mergeAllGroups`, `inactive`).
    run(&h, cx, "workbench.action.joinAllGroups");
    assert_eq!(tabs_of(&h, cx), vec![vec!["a.txt", "c.txt", "b.txt"]]);
    assert_eq!(show(&h, cx), ">[*a.txt c.txt b.txt]");
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    run(&h, cx, "workbench.action.editorLayoutSingle");
    assert_eq!(show(&h, cx), ">[*a.txt b.txt c.txt]");
}

#[gpui::test]
fn closing_a_group_follows_the_split_sizing_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    set(&h, cx, r#"{"workbench.editor.splitSizing":"distribute"}"#);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    // Uneven widths, then close the middle group: `distribute` evens the rest.
    h.window
        .update(cx, |wb, _, _| {
            wb.groups.drag_sash(&[], 0, 150.);
        })
        .unwrap();
    h.window
        .update(cx, |wb, w, cx| wb.close_group(1, w, cx))
        .unwrap();
    cx.run_until_parked();
    let (r0, r1) = (rect(&h, cx, 0).unwrap(), rect(&h, cx, 1).unwrap());
    near(r0.w, r1.w, "distribute evens the remaining groups");
}

#[gpui::test]
fn new_group_activates_but_takes_the_focus_only_when_the_editor_part_had_it(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    h.window
        .update(cx, |wb, window, cx| wb.focus_explorer(window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.newGroupRight");
    assert_eq!(active_group(&h, cx), 1, "the new group is active");
    let explorer_focused = h
        .window
        .update(cx, |wb, window, _| wb.explorer_focus.is_focused(window))
        .unwrap();
    assert!(explorer_focused, "the Explorer keeps the keyboard focus");
    // With the editor focused the new group's editor takes it.
    h.window
        .update(cx, |wb, window, cx| wb.focus_group(0, window, cx))
        .unwrap();
    run(&h, cx, "workbench.action.newGroupRight");
    let explorer_focused = h
        .window
        .update(cx, |wb, window, _| wb.explorer_focus.is_focused(window))
        .unwrap();
    assert!(!explorer_focused);
}

#[gpui::test]
fn maximize_editor_hide_sidebar_needs_an_editor_in_the_active_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    run(&h, cx, "workbench.action.newGroupRight");
    assert_eq!(show(&h, cx), "[*a.txt] >[]");
    run(&h, cx, "workbench.action.maximizeEditorHideSidebar");
    let (side, aux) = h
        .window
        .update(cx, |wb, _, _| (wb.sidebar_visible, wb.aux_visible))
        .unwrap();
    assert!(side && aux, "the active group is empty: nothing changes");
    assert!(!h.context_true(cx, "editorPartMaximizedEditorGroup"));
}

#[gpui::test]
fn join_two_groups_honours_a_context_group(cx: &mut TestAppContext) {
    let h = setup(cx);
    columns(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    // Group 0 is active; the context names group 1 (a `{groupId}` argument).
    let id = h
        .window
        .update(cx, |wb, _, _| wb.groups.groups()[1].id.0)
        .unwrap();
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::globals::dispatch_command(
                "workbench.action.joinTwoGroups",
                &nv_command::Args(serde_json::json!({ "groupId": id })),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(tabs_of(&h, cx), vec![vec!["a.txt"], vec!["c.txt", "b.txt"]]);
}
