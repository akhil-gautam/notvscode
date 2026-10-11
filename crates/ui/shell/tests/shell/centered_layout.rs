//! Centered Layout: the margins around the editor grid, the auto-resize rule, the margin
//! sashes. Golden numbers come from VS Code 1.141.0's `CenteredViewLayout` (`qIt`).
use crate::support;

use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, px, size};
use nv_shell::centered_layout::{
    CenteredLayout, DEFAULT_MARGIN_RATIO, DEFAULT_TARGET_WIDTH, MARGIN_MIN, Side, is_effective,
};
use support::{Harness, setup};

#[track_caller]
fn close(a: f32, b: f32) {
    // The golden values are rounded to a tenth (0.1909 * 400 = 76.36 is written 76.4).
    assert!((a - b).abs() < 0.05, "{a} vs {b}");
}

#[track_caller]
fn sizes_are(got: (f32, f32, f32), want: (f32, f32, f32)) {
    close(got.0, want.0);
    close(got.1, want.1);
    close(got.2, want.2);
}

#[test]
fn the_defaults_are_the_bundle_constants() {
    let d = CenteredLayout::default();
    assert_eq!(d.target_width, 900.0);
    assert_eq!(d.left_ratio, 0.1909);
    assert_eq!(d.right_ratio, 0.1909);
    assert_eq!(DEFAULT_TARGET_WIDTH, 900.0);
    assert_eq!(DEFAULT_MARGIN_RATIO, 0.1909);
    assert_eq!(MARGIN_MIN, 60.0);
}

#[test]
fn proportional_margins_are_19_percent_of_the_width() {
    sizes_are(
        CenteredLayout::default().sizes(1000.0, false, 220.0),
        (190.9, 618.2, 190.9),
    );
}

#[test]
fn fixed_width_centers_900_px_and_floors_the_left_margin() {
    let d = CenteredLayout::default();
    assert_eq!(d.sizes(1301.0, true, 220.0), (200.0, 900.0, 201.0));
    assert_eq!(d.sizes(800.0, true, 220.0), (0.0, 800.0, 0.0));
}

#[test]
fn a_narrow_row_lets_the_margins_give_way_instead_of_squeezing_the_editor() {
    let d = CenteredLayout::default();
    sizes_are(d.sizes(300.0, false, 220.0), (40.0, 220.0, 40.0));
    sizes_are(d.sizes(200.0, false, 220.0), (0.0, 200.0, 0.0));
    let zero = d.sizes(0.0, false, 220.0);
    assert_eq!(zero, (0.0, 0.0, 0.0));
    assert!(!zero.0.is_nan() && !zero.1.is_nan() && !zero.2.is_nan());
    let nan = d.sizes(f32::NAN, false, 220.0);
    assert_eq!(nan, (0.0, 0.0, 0.0));
}

#[test]
fn margins_are_never_below_60_and_keep_their_ratio_when_there_is_room() {
    let d = CenteredLayout::default();
    sizes_are(d.sizes(400.0, false, 220.0), (76.4, 247.3, 76.4));
    sizes_are(d.sizes(340.0, false, 220.0), (60.0, 220.0, 60.0));
}

#[test]
fn dragging_a_margin_moves_both_margins_symmetrically() {
    let mut d = CenteredLayout::default();
    let applied = d.drag(Side::Left, 50.0, 1000.0, false, 220.0, false);
    close(applied, 50.0);
    sizes_are(d.sizes(1000.0, false, 220.0), (240.9, 518.2, 240.9));
    close(d.left_ratio, 0.2409);
    close(d.right_ratio, 0.2409);
    // The right sash dragged right shrinks both.
    let applied = d.drag(Side::Right, 50.0, 1000.0, false, 220.0, false);
    close(applied, 50.0);
    sizes_are(d.sizes(1000.0, false, 220.0), (190.9, 618.2, 190.9));
}

#[test]
fn dragging_with_alt_moves_only_the_margin_beside_the_sash() {
    let mut d = CenteredLayout::default();
    let applied = d.drag(Side::Left, 50.0, 1000.0, false, 220.0, true);
    close(applied, 50.0);
    sizes_are(d.sizes(1000.0, false, 220.0), (240.9, 568.2, 190.9));
    let mut d = CenteredLayout::default();
    d.drag(Side::Right, -50.0, 1000.0, false, 220.0, true);
    sizes_are(d.sizes(1000.0, false, 220.0), (190.9, 568.2, 240.9));
}

#[test]
fn a_drag_stops_when_the_editor_reaches_its_minimum() {
    let mut d = CenteredLayout::default();
    let applied = d.drag(Side::Left, 10_000.0, 1000.0, false, 220.0, false);
    close(applied, 199.1);
    let (_, middle, _) = d.sizes(1000.0, false, 220.0);
    assert_eq!(middle, 220.0);
    let mut d = CenteredLayout::default();
    let applied = d.drag(Side::Left, -10_000.0, 1000.0, false, 220.0, false);
    close(applied, -130.9);
    let (left, _, right) = d.sizes(1000.0, false, 220.0);
    assert_eq!((left, right), (60.0, 60.0));
}

#[test]
fn double_click_resets_to_the_defaults() {
    let mut d = CenteredLayout::default();
    d.drag(Side::Left, 50.0, 1000.0, false, 220.0, false);
    assert!(!d.is_default(false));
    d.reset();
    assert_eq!(d, CenteredLayout::default());
    assert!(d.is_default(false));
    assert!(d.is_default(true));
}

#[test]
fn auto_resize_turns_centering_off_for_side_by_side_groups_unless_maximized() {
    assert!(is_effective(true, true, false, false, false));
    assert!(!is_effective(true, true, true, false, false));
    assert!(is_effective(true, true, true, true, false));
    assert!(!is_effective(true, true, false, false, true));
    assert!(is_effective(true, false, true, false, true));
    for auto in [false, true] {
        for multiple in [false, true] {
            for maximized in [false, true] {
                for diff in [false, true] {
                    assert!(!is_effective(false, auto, multiple, maximized, diff));
                }
            }
        }
    }
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn set(h: &Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn resize(h: &Harness, cx: &mut TestAppContext, w: f32, hgt: f32) {
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    cx.run_until_parked();
}

fn open_a(h: &Harness, cx: &mut TestAppContext) {
    let path = h.file("a.txt", "a");
    h.open(cx, &path);
}

fn f(p: gpui::Pixels) -> f32 {
    f32::from(p)
}

#[track_caller]
fn near(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 1.5, "{what}: {a} vs {b}");
}

fn card_inner(h: &Harness, cx: &mut TestAppContext) -> gpui::Bounds<gpui::Pixels> {
    h.bounds(cx, "editor-card").unwrap().dilate(px(-1.))
}

/// The group's inset from the card's left edge and its width.
fn g0(h: &Harness, cx: &mut TestAppContext) -> (f32, f32) {
    group(h, cx, "group-0")
}

fn group(h: &Harness, cx: &mut TestAppContext, selector: &'static str) -> (f32, f32) {
    let inner = card_inner(h, cx);
    let g = h.bounds(cx, selector).expect("the group is drawn");
    (f(g.origin.x) - f(inner.origin.x), f(g.size.width))
}

fn centered(h: &Harness, cx: &mut TestAppContext) -> (bool, bool) {
    h.window
        .update(cx, |wb, _, _| (wb.centered_flag(), wb.is_centered()))
        .unwrap()
}

#[gpui::test]
fn toggle_centered_layout_puts_margins_around_the_editor_and_sets_the_context_key(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    open_a(&h, cx);
    assert!(!h.context_true(cx, "isCenteredLayout"));
    let inner = card_inner(&h, cx);
    let (x, w) = g0(&h, cx);
    near(x, 0., "no margin");
    near(w, f(inner.size.width), "full width");
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    assert!(h.context_true(cx, "isCenteredLayout"));
    let total = f(inner.size.width);
    let (x, w) = g0(&h, cx);
    near(x, 0.1909 * total, "left margin");
    near(w, total - 2. * 0.1909 * total, "middle");
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    assert!(!h.context_true(cx, "isCenteredLayout"));
    let (x, w) = g0(&h, cx);
    near(x, 0., "no margin again");
    near(w, total, "full width again");
}

#[gpui::test]
fn a_second_side_by_side_group_turns_centering_off_and_closing_it_turns_it_back_on(
    cx: &mut TestAppContext,
) {
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    assert_eq!(centered(&h, cx), (true, true));
    run(&h, cx, "workbench.action.splitEditor");
    assert!(!h.context_true(cx, "isCenteredLayout"));
    assert_eq!(centered(&h, cx), (true, false), "the flag survives");
    let inner = card_inner(&h, cx);
    let (x, w) = g0(&h, cx);
    near(x, 0., "group 0 starts at the card");
    near(w, f(inner.size.width) / 2., "half the card");
    run(&h, cx, "workbench.action.joinTwoGroups");
    assert_eq!(centered(&h, cx), (true, true));
    let (x, _) = g0(&h, cx);
    assert!(x > 100., "the margin is back: {x}");
}

#[gpui::test]
fn centered_layout_stays_on_when_a_group_is_maximized(cx: &mut TestAppContext) {
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    run(&h, cx, "workbench.action.splitEditor");
    assert!(!h.context_true(cx, "isCenteredLayout"));
    run(&h, cx, "workbench.action.toggleMaximizeEditorGroup");
    assert!(h.context_true(cx, "isCenteredLayout"));
    let total = f(card_inner(&h, cx).size.width);
    // The new (active) group is the maximized one.
    let (x, w) = group(&h, cx, "group-1");
    near(x, 0.1909 * total, "margin around the maximized group");
    near(w, total - 2. * 0.1909 * total, "middle");
    run(&h, cx, "workbench.action.toggleMaximizeEditorGroup");
    assert!(!h.context_true(cx, "isCenteredLayout"));
}

#[gpui::test]
fn turning_auto_resize_off_keeps_the_margins_with_two_groups(cx: &mut TestAppContext) {
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    open_a(&h, cx);
    set(
        &h,
        cx,
        r#"{"workbench.editor.centeredLayoutAutoResize": false}"#,
    );
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    run(&h, cx, "workbench.action.splitEditor");
    assert!(h.context_true(cx, "isCenteredLayout"));
    let total = f(card_inner(&h, cx).size.width);
    let (x, w) = g0(&h, cx);
    near(x, 0.1909 * total, "margin");
    near(w, (total - 2. * 0.1909 * total) / 2., "half of the middle");
}

#[gpui::test]
fn fixed_width_mode_keeps_the_editor_900_wide_when_the_window_grows(cx: &mut TestAppContext) {
    let h = setup(cx);
    // A window whose editor card is wider than 900 (the side bars take 650 px of it).
    resize(&h, cx, 1800., 900.);
    open_a(&h, cx);
    set(
        &h,
        cx,
        r#"{"workbench.editor.centeredLayoutFixedWidth": true}"#,
    );
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    assert!(f(card_inner(&h, cx).size.width) > 1000.);
    let (_, w) = g0(&h, cx);
    near(w, 900., "1800 wide window");
    resize(&h, cx, 2200., 900.);
    let (x, w) = g0(&h, cx);
    near(w, 900., "2200 wide window");
    near(
        x,
        (f(card_inner(&h, cx).size.width) - 900.) / 2.,
        "centered",
    );
}

#[gpui::test]
fn dragging_the_margin_sash_moves_both_margins_and_a_double_click_resets(cx: &mut TestAppContext) {
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    let inner = card_inner(&h, cx);
    let total = f(inner.size.width);
    let (x0, w0) = g0(&h, cx);
    let from = h.bounds(cx, "margin-sash-0").unwrap().center();
    {
        let to = gpui::point(from.x + px(40.), from.y);
        let mut vcx = VisualTestContext::from_window(h.any, cx);
        vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        vcx.run_until_parked();
    }
    let (x1, w1) = g0(&h, cx);
    near(x1, x0 + 40., "left margin grew");
    near(w1, w0 - 80., "the right margin grew as much");
    near(x1 + w1 + (x1), total, "symmetric");
    // A double click on the sash is a reset.
    let at = h.bounds(cx, "margin-sash-0").unwrap().center();
    {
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
    let (x2, w2) = g0(&h, cx);
    near(x2, x0, "back to the default margin");
    near(w2, w0, "back to the default middle");
}

#[gpui::test]
fn dragging_with_alt_moves_one_margin_in_the_window(cx: &mut TestAppContext) {
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    let (x0, w0) = g0(&h, cx);
    let from = h.bounds(cx, "margin-sash-0").unwrap().center();
    let to = gpui::point(from.x + px(40.), from.y);
    let alt = Modifiers {
        alt: true,
        ..Modifiers::none()
    };
    let mut vcx = VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, MouseButton::Left, alt);
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), alt);
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), alt);
    vcx.simulate_mouse_up(to, MouseButton::Left, alt);
    vcx.run_until_parked();
    let (x1, w1) = g0(&h, cx);
    near(x1, x0 + 40., "left margin grew");
    near(w1, w0 - 40., "only the left margin");
}

#[gpui::test]
fn a_side_by_side_diff_editor_turns_centering_off(cx: &mut TestAppContext) {
    let h = setup(cx);
    support::git::changed_repo(&h, cx);
    resize(&h, cx, 1440., 900.);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    h.click(cx, "scm-row-3");
    assert!(
        h.window
            .update(cx, |wb, _, _| wb
                .active_document()
                .is_some_and(|d| d.diff.is_some()))
            .unwrap()
    );
    assert!(!h.context_true(cx, "isCenteredLayout"));
    set(&h, cx, r#"{"diffEditor.renderSideBySide": false}"#);
    assert!(h.context_true(cx, "isCenteredLayout"));
    set(&h, cx, r#"{"diffEditor.renderSideBySide": true}"#);
    assert!(!h.context_true(cx, "isCenteredLayout"));
}

#[gpui::test]
fn centered_layout_never_squeezes_the_editor_below_220_in_a_narrow_window(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    for width in [900., 600., 500., 420.] {
        resize(&h, cx, width, 600.);
        let total = f(card_inner(&h, cx).size.width);
        let (_, w) = g0(&h, cx);
        assert!(
            w >= 219.5 || (w - total).abs() < 1.5,
            "{width}: {w} of {total}"
        );
    }
}

#[gpui::test]
fn the_appearance_menu_item_is_toggled_by_the_context_key(cx: &mut TestAppContext) {
    let h = setup(cx);
    open_a(&h, cx);
    let checked = |cx: &mut TestAppContext| {
        support::menus::entries(cx)
            .into_iter()
            .find(|e| e.id == Some("workbench.action.toggleCenteredLayout"))
            .map(|e| e.checked)
    };
    assert_eq!(checked(cx), Some(false));
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    assert_eq!(checked(cx), Some(true));
}

fn shares(h: &Harness, cx: &mut TestAppContext) -> Vec<f32> {
    h.window
        .update(cx, |wb, _, _| wb.groups.grid().root_shares())
        .unwrap()
}

/// Two groups with the first one narrow enough that a centered (narrower) row would clamp it.
fn uneven_split(h: &Harness, cx: &mut TestAppContext) -> Vec<f32> {
    open_a(h, cx);
    run(h, cx, "workbench.action.splitEditor");
    h.window
        .update(cx, |wb, _, _| {
            let w = wb.groups.rect_of(0).unwrap().w * 2.;
            wb.groups.drag_sash(&[], 0, -0.3 * w);
        })
        .unwrap();
    cx.run_until_parked();
    let s = shares(h, cx);
    assert!(s[0] < 0.35, "{s:?}");
    s
}

#[gpui::test]
fn maximize_with_centered_layout_restores_uneven_group_sizes_exactly(cx: &mut TestAppContext) {
    // Bundle `SplitView.layout` clamps for the drawing but never `saveProportions`.
    let h = setup(cx);
    resize(&h, cx, 1440., 900.);
    let before = uneven_split(&h, cx);
    run(&h, cx, "workbench.action.toggleCenteredLayout");
    run(&h, cx, "workbench.action.toggleMaximizeEditorGroup");
    assert!(h.context_true(cx, "isCenteredLayout"));
    run(&h, cx, "workbench.action.toggleMaximizeEditorGroup");
    assert!(!h.context_true(cx, "isCenteredLayout"));
    assert_eq!(
        shares(&h, cx),
        before,
        "the shares are the ones the user set"
    );
    let total = f(card_inner(&h, cx).size.width);
    let (_, w0) = g0(&h, cx);
    near(w0, before[0] * total, "group 0 is back at its share");
}
