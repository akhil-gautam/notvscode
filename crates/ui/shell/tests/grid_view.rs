//! The editor grid drawn: nested groups placed from the grid, a sash per boundary, maximize.
mod support;

use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, px, size};
use nv_shell::grid_view::{group_border_sides, sash_target_delta};
use nv_workspace::grid::{Axis, Rect, SashSpec};
use nv_workspace::{Arrange, OpenMode};
use support::{Harness, setup};

const TWO_BY_TWO: &str = r#"{"orientation":0,"groups":[{"groups":[{},{}]},{"groups":[{},{}]}]}"#;
const T_SHAPE: &str = r#"{"orientation":0,"groups":[{},{"groups":[{},{}]}]}"#;

fn rect(x: f32, y: f32) -> Rect {
    Rect {
        x,
        y,
        w: 100.,
        h: 100.,
    }
}

#[test]
fn borders_are_drawn_on_the_left_and_top_of_groups_that_have_a_neighbour_there() {
    assert_eq!(group_border_sides(rect(0., 0.)), (false, false));
    assert_eq!(group_border_sides(rect(500., 0.)), (true, false));
    assert_eq!(group_border_sides(rect(500., 400.)), (true, true));
    assert_eq!(group_border_sides(rect(0.3, 0.)), (false, false));
    assert_eq!(group_border_sides(rect(0., 70.)), (false, true));
}

#[test]
fn the_sash_delta_is_the_pointer_minus_the_line() {
    let side_by_side = SashSpec {
        path: vec![],
        index: 0,
        axis: Axis::Horizontal,
        rect: Rect {
            x: 500.,
            y: 0.,
            w: 0.,
            h: 800.,
        },
    };
    assert_eq!(sash_target_delta(&side_by_side, 620.), 120.);
    assert_eq!(sash_target_delta(&side_by_side, 480.), -20.);
    let stacked = SashSpec {
        axis: Axis::Vertical,
        rect: Rect {
            x: 0.,
            y: 400.,
            w: 1000.,
            h: 0.,
        },
        ..side_by_side
    };
    assert_eq!(sash_target_delta(&stacked, 450.), 50.);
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

fn layout(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let layout = serde_json::from_str(json).unwrap();
    h.window
        .update(cx, |wb, _, cx| {
            wb.groups.apply_layout(&layout);
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
}

fn card_inner(h: &Harness, cx: &mut TestAppContext) -> gpui::Bounds<gpui::Pixels> {
    h.bounds(cx, "editor-card").unwrap().dilate(px(-1.))
}

fn group_sel(i: usize) -> &'static str {
    ["group-0", "group-1", "group-2", "group-3", "group-4"][i]
}

fn sash_sel(i: usize) -> &'static str {
    ["sash-0", "sash-1", "sash-2", "sash-3"][i]
}

fn g(h: &Harness, cx: &mut TestAppContext, i: usize) -> gpui::Bounds<gpui::Pixels> {
    h.bounds(cx, group_sel(i))
        .unwrap_or_else(|| panic!("group-{i} was not drawn"))
}

/// A point on the root sash a quarter of the way down, clear of the crossing with the sashes
/// of the nested branches (which sit at its middle).
fn root_sash_point(h: &Harness, cx: &mut TestAppContext) -> gpui::Point<gpui::Pixels> {
    let b = h.bounds(cx, "sash-0").unwrap();
    gpui::point(b.center().x, b.origin.y + b.size.height / 4.)
}

fn f(p: gpui::Pixels) -> f32 {
    f32::from(p)
}

#[track_caller]
fn near(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 1.5, "{what}: {a} vs {b}");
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

fn double_click(h: &Harness, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
    });
    vcx.run_until_parked();
}

fn rects(h: &Harness, cx: &mut TestAppContext) -> Vec<Rect> {
    h.window
        .update(cx, |wb, _, _| {
            (0..wb.groups.len())
                .map(|i| wb.groups.rect_of(i).unwrap_or_default())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn one_group_fills_the_card_exactly_like_before(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    let inner = card_inner(&h, cx);
    let g0 = g(&h, cx, 0);
    near(f(g0.origin.x), f(inner.origin.x), "x");
    near(f(g0.origin.y), f(inner.origin.y), "y");
    near(f(g0.size.width), f(inner.size.width), "w");
    near(f(g0.size.height), f(inner.size.height), "h");
    assert!(h.bounds(cx, "sash-0").is_none());
}

#[gpui::test]
fn two_columns_split_the_card_in_half_with_one_vertical_sash(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt"]);
    layout(&h, cx, r#"{"orientation":0,"groups":[{},{}]}"#);
    let inner = card_inner(&h, cx);
    let (g0, g1) = (g(&h, cx, 0), g(&h, cx, 1));
    near(f(g0.size.width), f(inner.size.width) / 2., "g0 w");
    near(f(g1.size.width), f(inner.size.width) / 2., "g1 w");
    near(f(g1.origin.x), f(g0.origin.x + g0.size.width), "adjacent");
    let sash = h.bounds(cx, "sash-0").unwrap();
    near(f(sash.size.width), 4., "sash w");
    near(f(sash.size.height), f(inner.size.height), "sash h");
    assert!(h.bounds(cx, "sash-1").is_none());
}

#[gpui::test]
fn a_two_by_two_grid_has_two_sashes_and_four_equal_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    let inner = card_inner(&h, cx);
    let (w, hh) = (f(inner.size.width) / 2., f(inner.size.height) / 2.);
    for i in 0..4 {
        let b = g(&h, cx, i);
        near(f(b.size.width), w, "w");
        near(f(b.size.height), hh, "h");
    }
    let root = h.bounds(cx, "sash-0").unwrap();
    near(f(root.size.width), 4., "root sash w");
    near(f(root.size.height), f(inner.size.height), "root sash h");
    let left = h.bounds(cx, "sash-1").unwrap();
    near(f(left.size.height), 4., "left sash h");
    near(f(left.size.width), w, "left sash w");
    assert!(left.center().x < root.center().x);
    let right = h.bounds(cx, "sash-2").unwrap();
    assert!(right.center().x > root.center().x);
    assert!(h.bounds(cx, "sash-3").is_none());
}

#[gpui::test]
fn dragging_a_sash_in_a_nested_branch_only_resizes_that_branch(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, T_SHAPE);
    let before = rects(&h, cx);
    let sash = h.bounds(cx, "sash-1").unwrap().center();
    drag(&h, cx, sash, gpui::point(sash.x, sash.y + px(100.)));
    let after = rects(&h, cx);
    near(after[1].h, before[1].h + 100., "g2 taller");
    near(after[2].h, before[2].h - 100., "g3 shorter");
    assert_eq!(after[0], before[0], "g1 untouched");
    near(after[1].w, before[1].w, "widths kept");
}

#[gpui::test]
fn dragging_the_root_sash_resizes_both_columns_of_a_two_by_two_grid_together(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    let before = rects(&h, cx);
    let sash = root_sash_point(&h, cx);
    drag(&h, cx, sash, gpui::point(sash.x + px(100.), sash.y));
    let after = rects(&h, cx);
    for i in [0, 1] {
        near(after[i].w, before[i].w + 100., "left column wider");
    }
    for i in [2, 3] {
        near(after[i].w, before[i].w - 100., "right column narrower");
        near(after[i].x, before[i].x + 100., "right column moved");
    }
}

#[gpui::test]
fn a_drag_cannot_make_a_group_narrower_than_220_or_shorter_than_70(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, T_SHAPE);
    let sash = root_sash_point(&h, cx);
    drag(&h, cx, sash, gpui::point(sash.x + px(5000.), sash.y));
    let after = rects(&h, cx);
    near(after[1].w, 220., "narrowest column");
    let sash = h.bounds(cx, "sash-1").unwrap().center();
    drag(&h, cx, sash, gpui::point(sash.x, sash.y + px(5000.)));
    let after = rects(&h, cx);
    near(after[2].h, 70., "shortest group");
    let sash = h.bounds(cx, "sash-1").unwrap().center();
    drag(&h, cx, sash, gpui::point(sash.x, sash.y - px(5000.)));
    let after = rects(&h, cx);
    near(after[1].h, 70., "shortest group above");
}

#[gpui::test]
fn a_drag_ended_outside_the_window_leaves_valid_sizes(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    let sash = root_sash_point(&h, cx);
    drag(&h, cx, sash, gpui::point(px(-3000.), px(-3000.)));
    for r in rects(&h, cx) {
        assert!(
            r.w >= 219.5 && r.h >= 69.5 && r.w.is_finite() && r.h.is_finite(),
            "{r:?}"
        );
    }
    let sash = h.bounds(cx, "sash-1").unwrap().center();
    drag(&h, cx, sash, gpui::point(px(9000.), px(9000.)));
    for r in rects(&h, cx) {
        assert!(r.w >= 219.5 && r.h >= 69.5, "{r:?}");
    }
}

#[gpui::test]
fn double_clicking_a_sash_equalises_every_child_of_its_branch(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(
        &h,
        cx,
        r#"{"orientation":0,"groups":[{"size":200},{"size":300},{"size":500}]}"#,
    );
    let r = rects(&h, cx);
    assert!(r[0].w < r[1].w && r[1].w < r[2].w);
    let at = h.bounds(cx, "sash-0").unwrap().center();
    double_click(&h, cx, at);
    let r = rects(&h, cx);
    near(r[0].w, r[1].w, "equal");
    near(r[1].w, r[2].w, "equal");
}

#[gpui::test]
fn closing_a_group_in_a_grid_removes_its_sash_and_gives_the_space_to_a_neighbour(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, r#"{"orientation":0,"groups":[{},{},{}]}"#);
    assert!(h.bounds(cx, "sash-1").is_some());
    h.window
        .update(cx, |wb, _, cx| {
            wb.groups.close_group(1);
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "sash-0").is_some());
    assert!(h.bounds(cx, "sash-1").is_none());
    assert!(h.bounds(cx, "group-2").is_none());
    let inner = card_inner(&h, cx);
    near(
        f(g(&h, cx, 0).size.width + g(&h, cx, 1).size.width),
        f(inner.size.width),
        "fills",
    );
}

#[gpui::test]
fn a_maximized_group_fills_the_card_and_hides_the_others_and_the_sashes(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    h.window
        .update(cx, |wb, _, cx| {
            wb.groups.arrange(Arrange::Maximize, 3);
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    let inner = card_inner(&h, cx);
    let b = g(&h, cx, 3);
    near(f(b.size.width), f(inner.size.width), "w");
    near(f(b.size.height), f(inner.size.height), "h");
    for i in 0..3 {
        assert!(h.bounds(cx, group_sel(i)).is_none(), "group-{i} drawn");
    }
    for i in 0..3 {
        assert!(h.bounds(cx, sash_sel(i)).is_none(), "sash-{i} drawn");
    }
    // The tab strip stays.
    assert!(h.bounds(cx, "tab-0").is_some() || h.bounds(cx, "editor-text-3").is_some());
}

#[gpui::test]
fn exiting_maximize_restores_the_previous_bounds_exactly(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, T_SHAPE);
    let sash = root_sash_point(&h, cx);
    drag(&h, cx, sash, gpui::point(sash.x + px(60.), sash.y));
    let before: Vec<_> = (0..3).map(|i| g(&h, cx, i)).collect();
    let grid_before = rects(&h, cx);
    h.window
        .update(cx, |wb, _, cx| {
            wb.groups.toggle_maximize(1);
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(h.bounds(cx, "group-0").is_none());
    h.window
        .update(cx, |wb, _, cx| {
            wb.groups.toggle_maximize(1);
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    let after: Vec<_> = (0..3).map(|i| g(&h, cx, i)).collect();
    assert_eq!(before, after);
    assert_eq!(grid_before, rects(&h, cx));
}

#[gpui::test]
fn group_borders_follow_the_rule_in_a_two_by_two_grid(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    // Groups in order: left top, left bottom, right top, right bottom.
    assert!(h.bounds(cx, "group-0-border-left").is_none());
    assert!(h.bounds(cx, "group-0-border-top").is_none());
    assert!(h.bounds(cx, "group-1-border-left").is_none());
    assert!(h.bounds(cx, "group-1-border-top").is_some());
    assert!(h.bounds(cx, "group-2-border-left").is_some());
    assert!(h.bounds(cx, "group-2-border-top").is_none());
    assert!(h.bounds(cx, "group-3-border-left").is_some());
    assert!(h.bounds(cx, "group-3-border-top").is_some());
    let line = h.bounds(cx, "group-2-border-left").unwrap();
    near(f(line.size.width), 1., "1px");
    near(
        f(line.size.height),
        f(g(&h, cx, 2).size.height),
        "full height",
    );
}

#[gpui::test]
fn shrinking_the_window_keeps_every_group_at_220_by_70_or_more(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, r#"{"orientation":0,"groups":[{},{},{}]}"#);
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(500.), px(300.)));
    cx.run_until_parked();
    h.bounds(cx, "editor-card");
    for r in rects(&h, cx) {
        assert!(r.w >= 219.5 && r.h >= 69.5, "{r:?}");
        assert!(r.w.is_finite() && r.h.is_finite());
    }
}

#[gpui::test]
fn editor_extent_matches_the_painted_card_in_every_part_layout(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    for (w, hgt) in [(1440., 900.), (900., 600.), (600., 400.)] {
        VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
        for sidebar in [true, false] {
            for aux in [true, false] {
                for panel in [true, false] {
                    h.window
                        .update(cx, |wb, window, cx| {
                            wb.sidebar_visible = sidebar;
                            wb.aux_visible = aux;
                            wb.panel_visible = panel;
                            let _ = window;
                            cx.notify();
                        })
                        .unwrap();
                    cx.run_until_parked();
                    let inner = card_inner(&h, cx);
                    let (ew, eh) = h
                        .window
                        .update(cx, |wb, window, _| wb.editor_extent(window))
                        .unwrap();
                    let label = format!("{w}x{hgt} sidebar {sidebar} aux {aux} panel {panel}");
                    near(ew, f(inner.size.width), &format!("width {label}"));
                    near(eh, f(inner.size.height), &format!("height {label}"));
                }
            }
        }
    }
}

#[gpui::test]
fn the_sash_shows_its_hover_paint_after_the_hover_delay(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    let at = h.bounds(cx, "sash-0").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    let selector = "sash-hover-grid-sash::0";
    assert!(h.bounds(cx, selector).is_none(), "not before the delay");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    let paint = h.bounds(cx, selector).expect("shown after the delay");
    near(f(paint.size.width), 4., "paint width");
    // `sash.hoverBorder` is what is painted over the strip (the 100 ms fade-in runs on the
    // real clock, so only its colour, not its final opacity, is pinned).
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    let paint = h.bounds(cx, selector).expect("still shown");
    let want = h
        .window
        .update(cx, |_, _, cx| {
            nv_shell::theme_ext::color(nv_shell::ThemeExt::theme(&**cx), "sash.hoverBorder")
        })
        .unwrap();
    let painted = h
        .window
        .update(cx, |_, window, _| {
            let s = window.scale_factor();
            let near =
                |a: gpui::ScaledPixels, b: gpui::Pixels| (a.as_f32() / s - b.as_f32()).abs() < 0.5;
            window
                .painted_quads()
                .into_iter()
                .filter(|q| {
                    near(q.bounds.origin.x, paint.origin.x)
                        && near(q.bounds.size.width, paint.size.width)
                        && near(q.bounds.size.height, paint.size.height)
                })
                .filter_map(|q| q.background.as_solid())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert!(
        painted.iter().any(|c| {
            (c.h - want.h).abs() < 0.01
                && (c.s - want.s).abs() < 0.01
                && (c.l - want.l).abs() < 0.01
                && c.a > 0.
                && c.a <= want.a + 0.001
        }),
        "sash.hoverBorder {want:?} not among {painted:?}"
    );
}

#[test]
fn a_sash_shows_the_resize_cursor_of_its_axis() {
    // gpui's test platform keeps the active cursor private, so the strip's cursor is pinned
    // through the function that picks it.
    use nv_widgets::sash::{SashAxis, resize_cursor};
    assert_eq!(
        resize_cursor(SashAxis::Vertical),
        gpui::CursorStyle::ResizeColumn
    );
    assert_eq!(
        resize_cursor(SashAxis::Horizontal),
        gpui::CursorStyle::ResizeRow
    );
}

#[test]
fn a_sash_id_names_its_branch_path_and_index() {
    use nv_shell::grid_view::{parse_sash_id, sash_id};
    for (path, index) in [(vec![], 0), (vec![1], 2), (vec![0, 3, 1], 0)] {
        assert_eq!(parse_sash_id(&sash_id(&path, index)), Some((path, index)));
    }
    assert_eq!(parse_sash_id("sash-sidebar"), None);
}

#[gpui::test]
fn a_drag_follows_the_sash_it_started_on_when_the_sash_list_changes_mid_drag(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    // sash-2 is the right column's: its (path, index) is ([1], 0).
    let from = h.bounds(cx, "sash-2").unwrap().center();
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(
        gpui::point(from.x, from.y + px(10.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    vcx.run_until_parked();
    // The left column gains a group: the list now has the left column's two sashes before
    // the right column's, which is no longer number 2.
    h.window
        .update(&mut vcx, |wb, _, cx| {
            wb.groups.add_group(
                1,
                nv_workspace::grid::Direction::Down,
                nv_workspace::Sizing::Auto,
            );
            cx.notify();
        })
        .unwrap();
    vcx.run_until_parked();
    let before = rects(&h, &mut vcx);
    assert_eq!(before.len(), 5);
    vcx.simulate_mouse_move(
        gpui::point(from.x, from.y + px(60.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    vcx.simulate_mouse_up(
        gpui::point(from.x, from.y + px(60.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    vcx.run_until_parked();
    let after = rects(&h, &mut vcx);
    for i in 0..3 {
        assert_eq!(after[i], before[i], "left column group {i} untouched");
    }
    assert!(
        (after[3].h - before[3].h).abs() > 20.,
        "the right column's sash moved: {:?} -> {:?}",
        before[3],
        after[3]
    );
}
#[gpui::test]
fn tabs_drag_between_groups_in_the_grid_still_works(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt", "b.txt", "c.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    h.window
        .update(cx, |wb, window, cx| {
            wb.groups.focus_group(0);
            wb.focus_active_editor(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let docs: Vec<_> = h
        .window
        .update(cx, |wb, _, _| {
            wb.groups.groups().iter().map(|g| g.tabs().len()).collect()
        })
        .unwrap();
    assert!(docs.iter().sum::<usize>() >= 3, "{docs:?}");
    let from = h.bounds(cx, "tab-0").unwrap().center();
    let to = h.bounds(cx, "editor-text-3").unwrap().center();
    drag(&h, cx, from, to);
    let counts: Vec<_> = h
        .window
        .update(cx, |wb, _, _| {
            wb.groups
                .groups()
                .iter()
                .map(|g| g.tabs().len())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(counts[3], 1, "the tab landed in group 3: {counts:?}");
}

#[gpui::test]
fn the_active_group_is_marked_in_any_cell_of_the_grid(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_all(&h, cx, &["a.txt"]);
    layout(&h, cx, TWO_BY_TWO);
    for (i, sel) in [
        (1, "editor-text-1"),
        (3, "editor-text-3"),
        (2, "editor-text-2"),
    ] {
        h.click(cx, sel);
        let active = h
            .window
            .update(cx, |wb, _, _| wb.groups.active_index())
            .unwrap();
        assert_eq!(active, i, "{sel}");
    }
}
