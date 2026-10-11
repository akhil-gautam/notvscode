//! Where the panel and the side bar sit: the panel at the bottom, top, left or right of the
//! editor (`setPanelPosition` in VS Code 1.141.0's `Layout`) and the side bar and activity bar
//! on either side of the window (`workbench.sideBar.location`).
use crate::support;

use gpui::{
    Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px, size,
};
use nv_shell::{
    layout::{self, PanelPosition, SideBarPosition},
    part_position::{
        Cell, Corners, Slot, activity_bar_corners, card_order, middle_order, sidebar_edges,
        sidebar_menu_label,
    },
};
use serde_json::json;
use support::{Harness, menus::find, setup};

#[test]
fn panel_position_parses_the_four_names_and_defaults_to_bottom() {
    use PanelPosition::*;
    let p = |v: serde_json::Value| PanelPosition::parse(Some(&v));
    assert_eq!(p(json!("left")), Left);
    assert_eq!(p(json!("right")), Right);
    assert_eq!(p(json!("bottom")), Bottom);
    assert_eq!(p(json!("top")), Top);
    assert_eq!(p(json!("centre")), Bottom);
    assert_eq!(p(json!(null)), Bottom);
    assert_eq!(p(json!(3)), Bottom);
    assert_eq!(PanelPosition::parse(None), Bottom);
    assert_eq!(
        [Left, Right, Bottom, Top].map(PanelPosition::index),
        [0, 1, 2, 3]
    );
    for pos in [Left, Right, Bottom, Top] {
        assert_eq!(PanelPosition::parse(Some(&json!(pos.as_str()))), pos);
    }
    assert_eq!(
        [Left, Right, Bottom, Top].map(PanelPosition::is_vertical),
        [true, true, false, false]
    );
}

#[test]
fn side_bar_position_parses_and_flips() {
    use SideBarPosition::*;
    assert_eq!(SideBarPosition::parse(Some(&json!("right"))), Right);
    assert_eq!(SideBarPosition::parse(Some(&json!("left"))), Left);
    assert_eq!(SideBarPosition::parse(Some(&json!("junk"))), Left);
    assert_eq!(SideBarPosition::parse(Some(&json!(true))), Left);
    assert_eq!(SideBarPosition::parse(None), Left);
    assert_eq!(Left.flipped(), Right);
    assert_eq!(Right.flipped(), Left);
    assert_eq!(Right.as_str(), "right");
}

#[test]
fn the_cards_are_ordered_from_the_side_bar_position() {
    use Slot::*;
    assert_eq!(
        card_order(SideBarPosition::Left),
        [Activity, SideBar, Middle, Aux]
    );
    assert_eq!(
        card_order(SideBarPosition::Right),
        [Aux, Middle, SideBar, Activity]
    );
}

#[test]
fn the_middle_section_is_ordered_from_the_panel_position() {
    use Cell::*;
    assert_eq!(middle_order(PanelPosition::Bottom), [Editor, Panel]);
    assert_eq!(middle_order(PanelPosition::Top), [Panel, Editor]);
    assert_eq!(middle_order(PanelPosition::Left), [Panel, Editor]);
    assert_eq!(middle_order(PanelPosition::Right), [Editor, Panel]);
}

#[test]
fn the_side_bar_menu_label_names_the_move_not_the_state() {
    assert_eq!(
        sidebar_menu_label(SideBarPosition::Left),
        "Move Primary Side Bar Right"
    );
    assert_eq!(
        sidebar_menu_label(SideBarPosition::Right),
        "Move Primary Side Bar Left"
    );
}

#[test]
fn the_activity_bar_rounds_its_outer_corners_and_its_inner_ones_only_without_a_side_bar() {
    let c = |tl, tr, br, bl| Corners { tl, tr, br, bl };
    assert_eq!(
        activity_bar_corners(SideBarPosition::Left, true),
        c(true, false, false, true)
    );
    assert_eq!(
        activity_bar_corners(SideBarPosition::Left, false),
        c(true, true, true, true)
    );
    assert_eq!(
        activity_bar_corners(SideBarPosition::Right, true),
        c(false, true, true, false)
    );
    assert_eq!(
        activity_bar_corners(SideBarPosition::Right, false),
        c(true, true, true, true)
    );
}

#[test]
fn the_side_bar_card_carries_the_border_and_rounding_on_the_window_side_only() {
    use SideBarPosition::{Left, Right};
    let e = |side, activity| {
        let e = sidebar_edges(side, activity);
        (e.border_left, e.border_right, e.round_left, e.round_right)
    };
    // With an activity bar: the window's edge, the other is the seam.
    assert_eq!(e(Left, true), (false, true, false, true));
    assert_eq!(e(Right, true), (true, false, true, false));
    // Without one the card has both edges of its own.
    assert_eq!(e(Left, false), (true, true, true, true));
    assert_eq!(e(Right, false), (true, true, true, true));
}

// ---- the window ----

fn reference_window(h: &Harness, cx: &mut TestAppContext) {
    resize(h, cx, layout::REFERENCE_WINDOW);
}

fn resize(h: &Harness, cx: &mut TestAppContext, (w, hgt): (f32, f32)) {
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    cx.run_until_parked();
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// `(x, y, width, height)` of an element.
fn rect(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> (f32, f32, f32, f32) {
    let b = h
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} not drawn"));
    (
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
    )
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

fn panel_key(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    match h.context(cx).get("panelPosition") {
        Some(nv_keymap::Value::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn show_panel(h: &Harness, cx: &mut TestAppContext) {
    run(h, cx, "workbench.action.togglePanel");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

fn position(h: &Harness, cx: &mut TestAppContext) -> PanelPosition {
    h.window.update(cx, |wb, _, _| wb.panel_position()).unwrap()
}

fn with_settings(h: &Harness, cx: &mut TestAppContext, json: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn center(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> Point<Pixels> {
    h.bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} not drawn"))
        .center()
}

fn drag_by(h: &Harness, cx: &mut TestAppContext, selector: &'static str, dx: f32, dy: f32) {
    let from = center(h, cx, selector);
    let to = point(from.x + px(dx), from.y + px(dy));
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
}

#[gpui::test]
fn panel_bottom_is_the_default_and_the_editor_sits_above_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    let (ex, ey, ew, eh) = rect(&h, cx, "editor-card");
    let (px_, py, pw, _) = rect(&h, cx, "panel-card");
    assert!(close(ex, px_) && close(ew, pw), "same x and width");
    assert!(close(py, ey + eh + layout::CARD_MARGIN), "below the editor");
    assert_eq!(position(&h, cx), PanelPosition::Bottom);
    assert!(h.context(cx).is_true("panelVisible"));
    assert_eq!(panel_key(&h, cx), Some("bottom".into()));
}

#[gpui::test]
fn panel_left_sits_between_the_side_bar_and_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    run(&h, cx, "workbench.action.positionPanelLeft");
    let (ex, ey, _, eh) = rect(&h, cx, "editor-card");
    let (px_, py, pw, ph) = rect(&h, cx, "panel-card");
    let (lx, _, lw, _) = rect(&h, cx, "left-card");
    assert!(px_ < ex, "left of the editor");
    assert!(
        close(py, ey) && close(ph, eh),
        "the editor's top and height"
    );
    assert!(close(pw, 360.0), "a quarter of the window: {pw}");
    assert!(
        close(lx + lw + layout::CARD_MARGIN, px_),
        "after the side bar"
    );
    assert!(close(px_ + pw + layout::CARD_MARGIN, ex), "then the editor");
    assert_eq!(position(&h, cx), PanelPosition::Left);
    assert_eq!(panel_key(&h, cx), Some("left".into()));
}

#[gpui::test]
fn panel_right_sits_between_the_editor_and_the_secondary_side_bar(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    run(&h, cx, "workbench.action.positionPanelRight");
    let (ex, _, ew, _) = rect(&h, cx, "editor-card");
    let (px_, _, pw, _) = rect(&h, cx, "panel-card");
    let (ax, _, _, _) = rect(&h, cx, "aux-card");
    assert!(
        close(ex + ew + layout::CARD_MARGIN, px_),
        "right of the editor"
    );
    assert!(close(pw, 360.0));
    assert!(
        close(px_ + pw + layout::CARD_MARGIN, ax),
        "before the aux bar"
    );
}

#[gpui::test]
fn panel_top_sits_above_the_editor_with_the_editors_width(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    let (_, _, _, bottom_height) = rect(&h, cx, "panel-card");
    run(&h, cx, "workbench.action.positionPanelTop");
    let (ex, ey, ew, _) = rect(&h, cx, "editor-card");
    let (px_, py, pw, ph) = rect(&h, cx, "panel-card");
    assert!(close(ex, px_) && close(ew, pw));
    assert!(close(ph, bottom_height), "the height it had at the bottom");
    assert!(close(py + ph + layout::CARD_MARGIN, ey), "above the editor");
}

#[gpui::test]
fn moving_the_panel_shows_it_when_it_was_hidden(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    run(&h, cx, "workbench.action.positionPanelRight");
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    assert_eq!(position(&h, cx), PanelPosition::Right);
    assert!(h.bounds(cx, "panel-card").is_some());
}

#[gpui::test]
fn leaving_a_position_remembers_its_extent_for_the_next_visit(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    // Drag the bottom panel's top edge up until it is 260 tall.
    let (_, _, _, before) = rect(&h, cx, "panel-card");
    drag_by(&h, cx, "sash-panel", 0.0, before - 260.0);
    assert!(close(rect(&h, cx, "panel-card").3, 260.0));
    run(&h, cx, "workbench.action.positionPanelLeft");
    assert!(close(rect(&h, cx, "panel-card").2, 360.0));
    run(&h, cx, "workbench.action.positionPanelBottom");
    assert!(
        close(rect(&h, cx, "panel-card").3, 260.0),
        "the bottom height again, not the width"
    );
    // And a width dragged at the side survives a visit to the bottom.
    run(&h, cx, "workbench.action.positionPanelRight");
    drag_by(&h, cx, "sash-panel", -40.0, 0.0);
    let wide = rect(&h, cx, "panel-card").2;
    assert!(close(wide, 400.0), "{wide}");
    run(&h, cx, "workbench.action.positionPanelTop");
    run(&h, cx, "workbench.action.positionPanelLeft");
    assert!(close(rect(&h, cx, "panel-card").2, 400.0));
}

#[gpui::test]
fn a_vertical_panel_has_a_vertical_sash_that_clamps_at_300_and_the_editor_minimum(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    run(&h, cx, "workbench.action.positionPanelLeft");
    let sash = rect(&h, cx, "sash-panel");
    assert!(sash.2 < sash.3, "a vertical strip: {sash:?}");
    let (px_, _, pw, _) = rect(&h, cx, "panel-card");
    assert!(close(
        sash.0 + sash.2 / 2.0,
        px_ + pw + layout::CARD_MARGIN / 2.0
    ));
    // Narrowing it past 300 stops at 300 (the snap to hide starts at 150).
    drag_by(&h, cx, "sash-panel", -100.0, 0.0);
    assert!(close(rect(&h, cx, "panel-card").2, 300.0));
    // Widening it stops where the editor has its 220.
    drag_by(&h, cx, "sash-panel", 2000.0, 0.0);
    assert!(close(rect(&h, cx, "editor-card").2, 220.0));
    assert!(h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
    // On the right the same strip sits before the panel.
    run(&h, cx, "workbench.action.positionPanelRight");
    let sash = rect(&h, cx, "sash-panel");
    let (px_, _, _, _) = rect(&h, cx, "panel-card");
    assert!(close(
        sash.0 + sash.2 / 2.0,
        px_ - layout::CARD_MARGIN / 2.0
    ));
    drag_by(&h, cx, "sash-panel", -2000.0, 0.0);
    assert!(
        close(rect(&h, cx, "editor-card").2, 220.0),
        "widened to the editor's minimum"
    );
    // Pushed far enough to the right it snaps shut, as at the bottom.
    drag_by(&h, cx, "sash-panel", 2000.0, 0.0);
    assert!(h.bounds(cx, "panel-card").is_none(), "snapped shut");
    assert!(!h.window.update(cx, |wb, _, _| wb.panel_visible).unwrap());
}

#[gpui::test]
fn maximizing_a_side_panel_gives_it_the_whole_middle_section(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    show_panel(&h, cx);
    run(&h, cx, "workbench.action.positionPanelLeft");
    let before = rect(&h, cx, "panel-card");
    run(&h, cx, "workbench.action.toggleMaximizedPanel");
    assert!(
        h.bounds(cx, "editor-card").is_none(),
        "the editor is not drawn"
    );
    let (px_, _, pw, _) = rect(&h, cx, "panel-card");
    let (lx, _, lw, _) = rect(&h, cx, "left-card");
    let (ax, _, _, _) = rect(&h, cx, "aux-card");
    assert!(close(px_, lx + lw + layout::CARD_MARGIN));
    assert!(close(px_ + pw + layout::CARD_MARGIN, ax));
    run(&h, cx, "workbench.action.toggleMaximizedPanel");
    assert_eq!(rect(&h, cx, "panel-card"), before, "restored exactly");
}

#[gpui::test]
fn the_default_location_setting_applies_only_when_the_state_is_loaded(cx: &mut TestAppContext) {
    // Bundle: `PANEL_POSITION`'s default is read once, at state load
    // (`new Yw("panel.position", ..., defaultValue: parsePanelPosition(getValue(
    // "workbench.panel.defaultLocation")))`), so editing the setting does not move the panel
    // of an open window.
    let h = setup(cx);
    reference_window(&h, cx);
    assert_eq!(position(&h, cx), PanelPosition::Bottom);
    with_settings(&h, cx, r#"{ "workbench.panel.defaultLocation": "right" }"#);
    assert_eq!(
        position(&h, cx),
        PanelPosition::Bottom,
        "an open window does not follow the setting"
    );
    // A window opened after the setting starts there.
    let second = cx.add_window(nv_shell::Workbench::new);
    cx.run_until_parked();
    assert_eq!(
        second.update(cx, |wb, _, _| wb.panel_position()).unwrap(),
        PanelPosition::Right
    );
    // A position the user chose stays whatever the setting says later.
    run(&h, cx, "workbench.action.positionPanelLeft");
    with_settings(&h, cx, r#"{ "workbench.panel.defaultLocation": "top" }"#);
    assert_eq!(position(&h, cx), PanelPosition::Left);
}

#[gpui::test]
fn the_panel_keeps_focus_when_it_is_moved(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    run(&h, cx, "workbench.action.focusPanel");
    assert!(h.context_true(cx, "panelFocus"));
    run(&h, cx, "workbench.action.positionPanelTop");
    assert!(h.context_true(cx, "panelFocus"));
    run(&h, cx, "workbench.action.positionPanelLeft");
    assert!(h.context_true(cx, "panelFocus"));
}

fn settings_text(h: &Harness) -> String {
    std::fs::read_to_string(h.dir.join("user").join("settings.json")).unwrap_or_default()
}

#[gpui::test]
fn sidebar_right_puts_the_side_bar_and_activity_bar_on_the_right_and_aux_on_the_left(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    with_settings(&h, cx, "{}");
    let (_, _, sidebar_w, _) = rect(&h, cx, "sidebar");
    let (_, _, aux_w, _) = rect(&h, cx, "aux-card");
    run(&h, cx, "workbench.action.moveSideBarRight");
    assert!(
        settings_text(&h).contains(r#""workbench.sideBar.location": "right""#),
        "{}",
        settings_text(&h)
    );
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.sidebar_position())
            .unwrap(),
        SideBarPosition::Right
    );
    let (ax, _, aw, _) = rect(&h, cx, "aux-card");
    let (ex, _, ew, _) = rect(&h, cx, "editor-card");
    let (sx, _, sw, _) = rect(&h, cx, "sidebar");
    let (bx, _, bw, _) = rect(&h, cx, "activity-bar");
    assert!(
        ax < ex && ex < sx && sx < bx,
        "aux, editor, side bar, activity bar"
    );
    assert!(close(bx + bw, 1440.0 - layout::CARD_MARGIN), "outermost");
    assert!(close(sx + sw, bx), "side bar then activity bar");
    assert!(close(ax, layout::CARD_MARGIN) && close(ax + aw + layout::CARD_MARGIN, ex));
    assert!(close(sw, sidebar_w) && close(aw, aux_w), "sizes unchanged");
    assert!(close(ex + ew + layout::CARD_MARGIN, sx));
}

#[gpui::test]
fn toggle_sidebar_position_flips_in_both_directions(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    with_settings(&h, cx, "{}");
    let side = |h: &Harness, cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, _| wb.sidebar_position())
            .unwrap()
    };
    run(&h, cx, "workbench.action.toggleSidebarPosition");
    assert_eq!(side(&h, cx), SideBarPosition::Right);
    run(&h, cx, "workbench.action.toggleSidebarPosition");
    assert_eq!(side(&h, cx), SideBarPosition::Left);
    assert!(settings_text(&h).contains(r#""workbench.sideBar.location": "left""#));
    // Moving to where it already is changes nothing and writes nothing.
    let text = settings_text(&h);
    run(&h, cx, "workbench.action.moveSideBarLeft");
    assert_eq!(settings_text(&h), text);
    run(&h, cx, "workbench.action.moveSideBarRight");
    run(&h, cx, "workbench.action.moveSideBarRight");
    assert_eq!(side(&h, cx), SideBarPosition::Right);
    run(&h, cx, "workbench.action.moveSideBarLeft");
    assert_eq!(side(&h, cx), SideBarPosition::Left);
}

#[gpui::test]
fn the_side_bar_setting_is_read_at_start_and_a_hand_edit_moves_it_live(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    with_settings(&h, cx, r#"{ "workbench.sideBar.location": "right" }"#);
    let (sx, _, _, _) = rect(&h, cx, "sidebar");
    let (ex, _, _, _) = rect(&h, cx, "editor-card");
    assert!(ex < sx, "moved live");
    // A window opened afterwards starts on the right.
    let second = cx.add_window(nv_shell::Workbench::new);
    cx.run_until_parked();
    assert_eq!(
        second.update(cx, |wb, _, _| wb.sidebar_position()).unwrap(),
        SideBarPosition::Right
    );
    with_settings(&h, cx, r#"{ "workbench.sideBar.location": "left" }"#);
    let (sx, _, _, _) = rect(&h, cx, "sidebar");
    let (ex, _, _, _) = rect(&h, cx, "editor-card");
    assert!(sx < ex, "and back");
}

#[gpui::test]
fn a_hidden_side_bar_with_the_position_right_still_lays_out(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    with_settings(&h, cx, r#"{ "workbench.sideBar.location": "right" }"#);
    run(&h, cx, "workbench.action.toggleSidebarVisibility");
    assert!(h.bounds(cx, "sidebar").is_none());
    let (bx, _, bw, _) = rect(&h, cx, "activity-bar");
    assert!(
        close(bx + bw, 1440.0 - layout::CARD_MARGIN),
        "the activity bar stays outermost"
    );
    let (ex, _, ew, _) = rect(&h, cx, "editor-card");
    assert!(close(ex + ew + layout::CARD_MARGIN, bx));
    // Its sash is still on the strip beside the activity bar, so a drag can reopen it.
    assert!(h.bounds(cx, "sash-sidebar").is_some());
}

/// Show or hide the activity bar and the side bar (the activity bar through its command, which
/// writes the setting).
fn set_chrome(h: &Harness, cx: &mut TestAppContext, activity: bool, sidebar: bool) {
    if h.window
        .update(cx, |wb, _, _| wb.activity_bar_shown())
        .unwrap()
        != activity
    {
        run(h, cx, "workbench.action.toggleActivityBarVisibility");
    }
    h.window
        .update(cx, |wb, _, cx| {
            wb.sidebar_visible = sidebar;
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn every_combination_of_positions_keeps_editor_extent_equal_to_the_painted_card(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    let path = h.file("a.txt", "a");
    h.open(cx, &path);
    with_settings(&h, cx, "{}");
    for window in [(1440.0, 900.0), (900.0, 600.0), (600.0, 400.0)] {
        resize(&h, cx, window);
        for side in [
            "workbench.action.moveSideBarLeft",
            "workbench.action.moveSideBarRight",
        ] {
            run(&h, cx, side);
            for (activity, sidebar) in [(true, true), (false, true), (true, false), (false, false)]
            {
                set_chrome(&h, cx, activity, sidebar);
                for pos in [
                    "workbench.action.positionPanelBottom",
                    "workbench.action.positionPanelTop",
                    "workbench.action.positionPanelLeft",
                    "workbench.action.positionPanelRight",
                ] {
                    run(&h, cx, pos);
                    for aux in [true, false] {
                        for panel in [true, false] {
                            h.window
                                .update(cx, |wb, window, cx| {
                                    wb.set_aux_visible(aux, window, cx);
                                    if panel != wb.panel_visible {
                                        wb.toggle_panel(window, cx);
                                    }
                                })
                                .unwrap();
                            cx.run_until_parked();
                            let (_, _, cw, ch) = rect(&h, cx, "editor-card");
                            let (w, hgt) = h
                                .window
                                .update(cx, |wb, window, _| wb.editor_extent(window))
                                .unwrap();
                            let what = format!(
                                "{window:?} {side} {pos} aux={aux} panel={panel} \
                                 activity={activity} sidebar={sidebar}"
                            );
                            assert!(close(w, cw - 2.0), "{what}: width {w} vs card {cw}");
                            assert!(close(hgt, ch - 2.0), "{what}: height {hgt} vs card {ch}");
                        }
                    }
                }
            }
        }
    }
}

#[gpui::test]
fn with_no_activity_bar_and_no_side_bar_the_outer_cards_are_four_px_from_both_edges(
    cx: &mut TestAppContext,
) {
    // An empty left card is not laid out, so it takes no gap: the first and the last card of
    // the row sit `CARD_MARGIN` from the window's edges, on either side bar position.
    let h = setup(cx);
    let path = h.file("a.txt", "a");
    h.open(cx, &path);
    with_settings(&h, cx, "{}");
    reference_window(&h, cx);
    let m = layout::CARD_MARGIN;
    let width = layout::REFERENCE_WINDOW.0;
    set_chrome(&h, cx, false, false);
    h.window
        .update(cx, |wb, window, cx| wb.set_aux_visible(false, window, cx))
        .unwrap();
    for side in [
        "workbench.action.moveSideBarLeft",
        "workbench.action.moveSideBarRight",
    ] {
        run(&h, cx, side);
        for pos in ["Bottom", "Top", "Left", "Right"] {
            let command = match pos {
                "Bottom" => "workbench.action.positionPanelBottom",
                "Top" => "workbench.action.positionPanelTop",
                "Left" => "workbench.action.positionPanelLeft",
                _ => "workbench.action.positionPanelRight",
            };
            run(&h, cx, command);
            let (ex, _, ew, _) = rect(&h, cx, "editor-card");
            let what = format!("{side} panel {pos}");
            match pos {
                "Left" => {
                    let (px_, _, pw, _) = rect(&h, cx, "panel-card");
                    assert!(close(px_, m), "{what}: panel x {px_}");
                    assert!(
                        close(width - (ex + ew), m),
                        "{what}: editor right {}",
                        ex + ew
                    );
                    assert!(close(ex, px_ + pw + m), "{what}: gap");
                }
                "Right" => {
                    let (px_, _, pw, _) = rect(&h, cx, "panel-card");
                    assert!(close(ex, m), "{what}: editor x {ex}");
                    assert!(close(width - (px_ + pw), m), "{what}: panel right");
                    assert!(close(px_, ex + ew + m), "{what}: gap");
                }
                _ => {
                    assert!(close(ex, m), "{what}: editor x {ex}");
                    assert!(close(width - (ex + ew), m), "{what}: editor right inset");
                }
            }
        }
    }
}

#[gpui::test]
fn a_side_panel_in_a_narrow_window_never_hides_a_part_nor_lets_a_command_act_on_one_not_drawn(
    cx: &mut TestAppContext,
) {
    // VS Code 1.141.0 does not auto-hide a part that does not fit: its split view clamps every
    // view to its minimum and clips. Neither flag nor draw state changes with the window, so
    // F6, Cmd+0, `sideBarFocus` and Cmd+Backspace can only ever reach a part that is drawn.
    let h = setup(cx);
    let file = h.file("a.txt", "a");
    h.open(cx, &file);
    reference_window(&h, cx);
    show_panel(&h, cx);
    run(&h, cx, "workbench.action.positionPanelLeft");
    for window in [
        (1440.0, 900.0),
        (900.0, 600.0),
        (700.0, 600.0),
        (500.0, 500.0),
    ] {
        resize(&h, cx, window);
        let what = format!("{window:?}");
        assert!(h.bounds(cx, "sidebar").is_some(), "{what}: side bar drawn");
        assert!(h.bounds(cx, "aux-card").is_some(), "{what}: aux bar drawn");
        assert!(h.bounds(cx, "panel-card").is_some(), "{what}: panel drawn");
        assert!(
            h.bounds(cx, "editor-card").is_some(),
            "{what}: editor drawn"
        );
        let keys = h.context(cx);
        assert!(keys.is_true("sideBarVisible") && keys.is_true("auxiliaryBarVisible"));
        for focus in [
            "workbench.action.focusSideBar",
            "workbench.action.focusAuxiliaryBar",
        ] {
            run(&h, cx, focus);
            let (side, aux) = (
                h.context_true(cx, "sideBarFocus"),
                h.context_true(cx, "auxiliaryBarFocus"),
            );
            assert!(
                !side || h.bounds(cx, "sidebar").is_some(),
                "{what}: Explorer focused but not drawn"
            );
            assert!(
                !aux || h.bounds(cx, "aux-card").is_some(),
                "{what}: aux focused but not drawn"
            );
            assert!(side || aux, "{what}: {focus} focused nothing");
        }
    }
    // Cmd+Backspace in the Explorer only ever deletes what the user can see selected.
    resize(&h, cx, (700.0, 600.0));
    cx.simulate_keystrokes(h.any, "cmd-0");
    assert!(h.context_true(cx, "sideBarFocus"));
    assert!(
        h.bounds(cx, "sidebar").is_some(),
        "the Explorer is on screen"
    );
    assert!(
        h.window
            .update(cx, |wb, _, _| wb.sidebar_visible && wb.aux_visible)
            .unwrap()
    );
}

#[gpui::test]
fn the_appearance_menu_toggles_follow_the_panel_position_and_the_side_bar_label(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    with_settings(&h, cx, "{}");
    let checked = |cx: &mut TestAppContext| {
        ["Top", "Left", "Right", "Bottom"]
            .map(|n| find(cx, "View > Appearance > Panel Position", n).checked)
    };
    cx.update(nv_shell::menus::refresh_dynamic);
    assert_eq!(checked(cx), [false, false, false, true]);
    run(&h, cx, "workbench.action.positionPanelLeft");
    cx.update(nv_shell::menus::refresh_dynamic);
    assert_eq!(checked(cx), [false, true, false, false]);
    run(&h, cx, "workbench.action.positionPanelTop");
    cx.update(nv_shell::menus::refresh_dynamic);
    assert_eq!(checked(cx), [true, false, false, false]);
    let has = |cx: &mut TestAppContext, name: &str| {
        support::menus::entries(cx)
            .iter()
            .any(|e| e.path == "View > Appearance" && e.name == name)
    };
    assert!(has(cx, "Move Primary Side Bar Right") && !has(cx, "Move Primary Side Bar Left"));
    run(&h, cx, "workbench.action.moveSideBarRight");
    cx.update(nv_shell::menus::refresh_dynamic);
    assert!(has(cx, "Move Primary Side Bar Left") && !has(cx, "Move Primary Side Bar Right"));
}

#[gpui::test]
fn the_context_key_panel_position_follows(cx: &mut TestAppContext) {
    let h = setup(cx);
    reference_window(&h, cx);
    for (id, want) in [
        ("workbench.action.positionPanelLeft", "left"),
        ("workbench.action.positionPanelRight", "right"),
        ("workbench.action.positionPanelTop", "top"),
        ("workbench.action.positionPanelBottom", "bottom"),
    ] {
        run(&h, cx, id);
        assert_eq!(panel_key(&h, cx), Some(want.to_string()), "{id}");
    }
}

#[gpui::test]
fn the_menus_follow_the_window_when_the_setting_could_not_be_written(cx: &mut TestAppContext) {
    // No settings file is loaded, so the write fails and only the window moves: the menu bar
    // is refreshed by the frame (no manual refresh) and reads the window's position.
    let h = setup(cx);
    reference_window(&h, cx);
    let has = |cx: &mut TestAppContext, name: &str| {
        support::menus::entries(cx)
            .iter()
            .any(|e| e.path == "View > Appearance" && e.name == name)
    };
    cx.update(nv_shell::menus::refresh_dynamic);
    assert!(has(cx, "Move Primary Side Bar Right"));
    run(&h, cx, "workbench.action.moveSideBarRight");
    cx.run_until_parked();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.sidebar_position())
            .unwrap(),
        SideBarPosition::Right
    );
    assert!(
        has(cx, "Move Primary Side Bar Left") && !has(cx, "Move Primary Side Bar Right"),
        "the Appearance item names the window's side"
    );
    run(&h, cx, "workbench.action.toggleSidebarPosition");
    cx.run_until_parked();
    assert!(has(cx, "Move Primary Side Bar Right") && !has(cx, "Move Primary Side Bar Left"));
}

#[gpui::test]
fn with_the_side_bar_on_the_right_the_activity_bar_is_the_outermost_and_the_seam_mirrors(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    reference_window(&h, cx);
    let m = layout::CARD_MARGIN;
    let width = layout::REFERENCE_WINDOW.0;
    let (sx, _, sw, _) = rect(&h, cx, "sidebar");
    let (ax, _, aw, _) = rect(&h, cx, "activity-bar");
    let (lx, _, _, _) = rect(&h, cx, "sidebar-title-label");
    assert!(close(ax, m), "left: the activity bar is the outer card");
    assert!(close(sx, ax + aw), "and the side bar is inside it");
    let left_inset = lx - sx;
    run(&h, cx, "workbench.action.moveSideBarRight");
    let (sx, _, sw2, _) = rect(&h, cx, "sidebar");
    let (ax, _, aw, _) = rect(&h, cx, "activity-bar");
    let (lx, _, _, _) = rect(&h, cx, "sidebar-title-label");
    assert!(close(sw, sw2));
    assert!(
        close(ax + aw, width - m),
        "right: the activity bar is outermost"
    );
    assert!(close(sx + sw2, ax), "and the side bar is inside it");
    // The seam (`SIDEBAR_SEAM`) takes room on the activity bar's side and the border on the
    // other: mirrored, the title is inset the same either way (a seam kept on the left would
    // make it one pixel more on the right).
    let right_inset = lx - sx;
    assert!(
        close(left_inset, right_inset) && (left_inset - right_inset).abs() < 0.01,
        "left {left_inset} right {right_inset}"
    );
    let (ex, _, ew, _) = rect(&h, cx, "editor-card");
    assert!(
        ex + ew < sx,
        "the editor is left of the side bar and does not overlap it"
    );
}
