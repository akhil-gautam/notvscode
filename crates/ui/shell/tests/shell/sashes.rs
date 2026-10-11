//! The sashes between the parts: dragging them resizes the side bar, the panel and the
//! secondary side bar, within VS Code's limits and with its snap; a double click restores the
//! default; and a window too small for every part gives them up before the editor.
use crate::support;

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, point, px, size,
};
use nv_shell::layout;
use support::{Harness, setup};

fn reference_window(h: &Harness, cx: &mut TestAppContext) {
    let (w, hgt) = layout::REFERENCE_WINDOW;
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    cx.run_until_parked();
}

fn width(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> f32 {
    f32::from(
        h.bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} not drawn"))
            .size
            .width,
    )
}

fn height(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> f32 {
    f32::from(
        h.bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} not drawn"))
            .size
            .height,
    )
}

fn center(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> Point<Pixels> {
    h.bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} not drawn"))
        .center()
}

/// Press on `from`, move to `to` (twice, as the harness's drags do) and release at `release`.
fn drag(
    h: &Harness,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    to: Point<Pixels>,
    release: Point<Pixels>,
) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(release, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
}

/// Drag the sash `selector` by `(dx, dy)`.
fn drag_by(h: &Harness, cx: &mut TestAppContext, selector: &'static str, dx: f32, dy: f32) {
    let from = center(h, cx, selector);
    let to = point(from.x + px(dx), from.y + px(dy));
    drag(h, cx, from, to, to);
}

fn double_click(h: &Harness, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    for count in [1, 2] {
        vcx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        vcx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
        });
    }
    vcx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn sizes(h: &Harness, cx: &mut TestAppContext) -> (f32, f32, f32) {
    h.window
        .update(cx, |wb, _, _| {
            let s = wb.part_sizes();
            (s.sidebar, s.aux, s.panel)
        })
        .unwrap()
}

#[gpui::test]
fn dragging_the_side_bar_sash_resizes_the_card(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    assert_eq!(width(&h, cx, "sidebar"), 300.0);
    drag_by(&h, cx, "sash-sidebar", 100.0, 0.0);
    assert_eq!(width(&h, cx, "sidebar"), 400.0);
    assert_eq!(sizes(&h, cx).0, 400.0);
    // The editor card gave the width up.
    let editor = h.bounds(cx, "editor-card").unwrap();
    assert_eq!(f32::from(editor.origin.x), 452.0);
}

#[gpui::test]
fn dragging_the_side_bar_sash_far_left_hides_it_and_cmd_b_brings_it_back_at_its_old_width(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    drag_by(&h, cx, "sash-sidebar", 100.0, 0.0);
    assert_eq!(width(&h, cx, "sidebar"), 400.0);
    drag_by(&h, cx, "sash-sidebar", -380.0, 0.0);
    assert!(h.bounds(cx, "sidebar").is_none(), "snapped shut");
    assert_eq!(sizes(&h, cx).0, 400.0, "its size is kept");
    cx.simulate_keystrokes(h.any, "cmd-b");
    cx.run_until_parked();
    assert_eq!(width(&h, cx, "sidebar"), 400.0);
}

#[gpui::test]
fn a_hidden_side_bar_comes_back_when_its_sash_is_dragged_out(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-b");
    cx.run_until_parked();
    assert!(h.bounds(cx, "sidebar").is_none());
    drag_by(&h, cx, "sash-sidebar", 250.0, 0.0);
    assert_eq!(width(&h, cx, "sidebar"), 250.0);
}

#[gpui::test]
fn double_clicking_a_sash_restores_the_default_size(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    drag_by(&h, cx, "sash-sidebar", 100.0, 0.0);
    assert_eq!(width(&h, cx, "sidebar"), 400.0);
    let at = center(&h, cx, "sash-sidebar");
    double_click(&h, cx, at);
    assert_eq!(width(&h, cx, "sidebar"), 300.0);
}

#[gpui::test]
fn the_panel_sash_resizes_the_panel_height_and_cannot_cross_the_editors_minimum(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    assert_eq!(
        height(&h, cx, "panel-card"),
        (layout::REFERENCE_WINDOW.1 / 3.0)
    );
    drag_by(&h, cx, "sash-panel", 0.0, -100.0);
    assert_eq!(
        height(&h, cx, "panel-card"),
        (layout::REFERENCE_WINDOW.1 / 3.0) + 100.0
    );
    // Dragged to the top of the window the editor keeps its minimum height.
    let from = center(&h, cx, "sash-panel");
    let top = point(from.x, px(0.0));
    drag(&h, cx, from, top, top);
    let editor = height(&h, cx, "editor-card");
    assert!(
        editor >= nv_shell::part_sizes::EDITOR_MIN_HEIGHT,
        "the editor kept {editor}"
    );
    assert!(height(&h, cx, "panel-card") > (layout::REFERENCE_WINDOW.1 / 3.0) + 100.0);
}

#[gpui::test]
fn the_secondary_side_bar_sash_resizes_the_chat_card(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    assert_eq!(width(&h, cx, "aux-card"), 292.0);
    drag_by(&h, cx, "sash-aux", -50.0, 0.0);
    assert_eq!(width(&h, cx, "aux-card"), 342.0);
    assert_eq!(sizes(&h, cx).1, 342.0);
}

#[gpui::test]
fn shrinking_the_window_shrinks_the_parts_to_their_minimums_and_hides_none(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    assert!(h.bounds(cx, "aux-card").is_some());
    // VS Code's split view clamps to minimums; it has no rule that hides a part.
    // (`distributeEmptySpace` in the bundle only clamps each view to its minimum size.)
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(700.0), px(600.0)));
    cx.run_until_parked();
    assert!(
        h.bounds(cx, "aux-card").is_some(),
        "the secondary side bar stays"
    );
    assert!(h.bounds(cx, "sidebar").is_some(), "the side bar stays");
    assert!(width(&h, cx, "sidebar") >= nv_shell::part_sizes::SIDEBAR_MIN);
    assert!(width(&h, cx, "aux-card") >= nv_shell::part_sizes::AUX_BAR_MIN);
    assert!(
        width(&h, cx, "editor-card") >= nv_shell::part_sizes::EDITOR_MIN_WIDTH - 1.0,
        "the editor kept {}",
        width(&h, cx, "editor-card")
    );
    // The window's own minimum is smaller than the parts' minimums: the editor is squeezed
    // and nothing is hidden or toggled.
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(400.0), px(600.0)));
    cx.run_until_parked();
    assert!(h.bounds(cx, "sidebar").is_some());
    assert!(h.bounds(cx, "editor-card").is_some());
    let (sidebar_visible, aux_visible) = h
        .window
        .update(cx, |wb, _, _| (wb.sidebar_visible, wb.aux_visible))
        .unwrap();
    assert!(
        sidebar_visible && aux_visible,
        "no visibility flag was changed"
    );
    // Growing the window again gives the user's sizes back.
    reference_window(&h, cx);
    assert_eq!(width(&h, cx, "sidebar"), 300.0);
}

#[gpui::test]
fn a_sash_drag_released_outside_the_window_ends_the_drag(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    let from = center(&h, cx, "sash-sidebar");
    drag(
        &h,
        cx,
        from,
        point(px(-50.0), px(-50.0)),
        point(px(-50.0), px(-50.0)),
    );
    let (sidebar, aux, panel) = sizes(&h, cx);
    for s in [sidebar, aux, panel] {
        assert!(s.is_finite() && s >= 0.0, "{sidebar} {aux} {panel}");
    }
    // The next press is not part of the old drag.
    drag_by(&h, cx, "sash-aux", -10.0, 0.0);
    assert_eq!(width(&h, cx, "aux-card"), 302.0);
}

#[gpui::test]
fn increase_and_decrease_current_view_size_change_the_focused_part_by_60(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    run(&h, cx, "workbench.action.focusSideBar");
    run(&h, cx, "workbench.action.increaseViewSize");
    assert_eq!(sizes(&h, cx).0, 360.0);
    assert_eq!(width(&h, cx, "sidebar"), 360.0);
    for expected in [300.0, 240.0, 180.0, 170.0, 170.0] {
        run(&h, cx, "workbench.action.decreaseViewSize");
        assert_eq!(sizes(&h, cx).0, expected);
    }
}

#[gpui::test]
fn the_view_size_commands_do_nothing_without_a_focused_part(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    let before = sizes(&h, cx);
    run(&h, cx, "workbench.action.increaseViewSize");
    assert_eq!(sizes(&h, cx), before);
}

/// `resizePart("workbench.parts.editor")` with one group: the editor part grows by what its
/// neighbour (the secondary side bar) gives up.
#[gpui::test]
fn the_view_size_commands_resize_the_editor_part_when_the_editor_has_focus(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    let p = h.file("a.txt", "a\n");
    h.open(cx, &p);
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    let aux = width(&h, cx, "aux-card");
    run(&h, cx, "workbench.action.increaseViewSize");
    assert_eq!(width(&h, cx, "aux-card"), aux - 60.0);
    run(&h, cx, "workbench.action.decreaseViewSize");
    assert_eq!(width(&h, cx, "aux-card"), aux);
}

/// With several groups the active one is resized (`mainPart.setSize(activeGroup, ...)`).
#[gpui::test]
fn the_view_size_commands_resize_the_active_group_when_there_are_several(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    let p = h.file("a.txt", "a\n");
    h.open(cx, &p);
    run(&h, cx, "workbench.action.splitEditorRight");
    run(&h, cx, "workbench.action.focusActiveEditorGroup");
    let group_width = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| {
                wb.groups.rect_of(wb.groups.active_index()).map(|r| r.w)
            })
            .unwrap()
            .unwrap()
    };
    let aux = width(&h, cx, "aux-card");
    let before = group_width(&h, cx);
    run(&h, cx, "workbench.action.increaseViewSize");
    let after = group_width(&h, cx);
    assert!((after - before - 60.0).abs() < 0.5, "{before} -> {after}");
    assert_eq!(
        width(&h, cx, "aux-card"),
        aux,
        "the side parts are untouched"
    );
}

fn with_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn hover_painted(h: &Harness, cx: &mut TestAppContext) -> bool {
    h.bounds(cx, "sash-hover-sash-sidebar").is_some()
}

#[gpui::test]
fn the_hover_delay_setting_sets_when_the_sash_lights_up(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_settings(&h, cx, r#"{ "workbench.sash.hoverDelay": 1000 }"#);
    reference_window(&h, cx);
    let at = center(&h, cx, "sash-sidebar");
    VisualTestContext::from_window(h.any, cx).simulate_mouse_move(at, None, Modifiers::none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert!(!hover_painted(&h, cx), "not at 500ms with a delay of 1000");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert!(hover_painted(&h, cx), "at 1000ms");
}

#[gpui::test]
fn the_sash_size_setting_sets_the_strip_and_its_hover_paint(cx: &mut TestAppContext) {
    let h = setup(cx);
    with_settings(&h, cx, r#"{ "workbench.sash.size": 12 }"#);
    reference_window(&h, cx);
    // The strip is 12 wide (clamped 4 to 20); the hover paint 8 (clamped 1 to 8).
    assert_eq!(width(&h, cx, "sash-sidebar"), 12.0);
    let at = center(&h, cx, "sash-sidebar");
    VisualTestContext::from_window(h.any, cx).simulate_mouse_move(at, None, Modifiers::none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(width(&h, cx, "sash-hover-sash-sidebar"), 8.0);
    // Centred on the gap between the cards: the sidebar card's edge plus half the gap.
    let sidebar = h.bounds(cx, "sidebar").unwrap();
    let strip = h.bounds(cx, "sash-sidebar").unwrap();
    assert_eq!(
        f32::from(strip.center().x),
        f32::from(sidebar.right()) + layout::CARD_MARGIN / 2.0
    );
    with_settings(&h, cx, r#"{ "workbench.sash.size": 100 }"#);
    assert_eq!(width(&h, cx, "sash-sidebar"), 20.0, "at most 20");
    with_settings(&h, cx, r#"{ "workbench.sash.size": 1 }"#);
    assert_eq!(width(&h, cx, "sash-sidebar"), 4.0, "at least 4");
}

#[gpui::test]
fn set_part_sizes_sets_the_drawn_sizes_whatever_the_window_does(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    h.window
        .update(cx, |wb, _, cx| {
            wb.set_part_sizes(
                nv_shell::part_sizes::PartSizes {
                    sidebar: 250.0,
                    aux: 200.0,
                    panel: 150.0,
                    panel_width: 300.0,
                },
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(width(&h, cx, "sidebar"), 250.0);
    assert_eq!(width(&h, cx, "aux-card"), 200.0);
    assert_eq!(height(&h, cx, "panel-card"), 150.0);
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(1000.0), px(700.0)));
    cx.run_until_parked();
    assert_eq!(width(&h, cx, "sidebar"), 250.0);
    assert_eq!(sizes(&h, cx), (250.0, 200.0, 150.0));
}

#[gpui::test]
fn dragging_the_secondary_side_bar_sash_far_right_hides_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    drag_by(&h, cx, "sash-aux", 400.0, 0.0);
    assert!(h.bounds(cx, "aux-card").is_none(), "snapped shut");
    assert!(!h.window.update(cx, |wb, _, _| wb.aux_visible).unwrap());
    assert_eq!(sizes(&h, cx).1, 292.0, "its size is kept");
}

#[gpui::test]
fn dragging_the_panel_sash_far_down_hides_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    drag_by(&h, cx, "sash-panel", 0.0, 400.0);
    assert!(h.bounds(cx, "panel-card").is_none(), "snapped shut");
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn the_panel_can_be_dragged_up_to_the_editors_minimum_height_exactly(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    cx.simulate_keystrokes(h.any, "cmd-j");
    cx.run_until_parked();
    let from = center(&h, cx, "sash-panel");
    let top = point(from.x, px(0.0));
    drag(&h, cx, from, top, top);
    let column = layout::REFERENCE_WINDOW.1
        - layout::TITLE_BAR_HEIGHT
        - layout::STATUS_BAR_HEIGHT
        - 2.0 * layout::CARD_MARGIN;
    assert_eq!(
        height(&h, cx, "panel-card"),
        column - nv_shell::part_sizes::EDITOR_MIN_HEIGHT,
        "the panel reached its maximum"
    );
}
