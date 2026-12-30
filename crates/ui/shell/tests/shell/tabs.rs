//! Editor tabs as VS Code 1.139's connected modern tabs.
use crate::support;

use gpui::{Bounds, TestAppContext, VisualTestContext, point, px, size};
use nv_shell::{
    layout,
    parts::{TabStyle, corner_masks, tab_close_glyphs, tab_divider_color},
};
use nv_theme::Theme;
use support::setup;

fn hex(c: gpui::Hsla) -> String {
    let c = gpui::Rgba::from(c);
    nv_theme::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .to_hex()
}

#[test]
fn the_active_tab_has_the_modern_colours_and_no_top_border() {
    let t = Theme::dark_2026();
    for group_active in [true, false] {
        let active = TabStyle::resolve(&t, true, group_active);
        // vscode-file.png (inactive window): label #ededed, fill #121314, no top line.
        assert_eq!(hex(active.foreground), "#ededed");
        assert_eq!(active.background.map(hex).as_deref(), Some("#121314"));
        assert_eq!(active.border_top, None);
        let inactive = TabStyle::resolve(&t, false, group_active);
        assert_eq!(hex(inactive.foreground), "#8c8c8c");
        assert_eq!(inactive.background, None);
        assert_eq!(inactive.border_top, None);
    }
}

/// The colours render_tabs gives the tabs follow the group and its active tab, not keyboard
/// focus or the window being active.
#[gpui::test]
fn tab_colours_follow_the_group_not_keyboard_focus_or_window_activation(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    h.open(cx, &b);
    let styles = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| wb.tab_styles(0, cx))
            .unwrap()
    };
    let focused = styles(cx);
    assert_eq!(hex(focused[1].foreground), "#ededed");
    assert_ne!(focused[0], focused[1], "the active tab differs");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(h.context_true(cx, "inQuickOpen"));
    assert_eq!(styles(cx), focused, "focus in the palette");
    cx.simulate_keystrokes(h.any, "escape");
    VisualTestContext::from_window(h.any, cx).deactivate_window();
    cx.run_until_parked();
    assert_eq!(styles(cx), focused, "inactive window");
    // A split makes the other group the active one. The modern layout gives an active and an
    // unfocused group the same tab colours, so the first group's tabs look the same.
    cx.simulate_keystrokes(h.any, "cmd-\\");
    cx.run_until_parked();
    let active_group = h
        .window
        .update(cx, |wb, _, _| wb.groups.active_index())
        .unwrap();
    assert_eq!(active_group, 1);
    assert_eq!(
        styles(cx),
        focused,
        "a group that is not the active one looks the same"
    );
}

#[test]
fn a_dirty_tab_shows_its_close_button_on_hover() {
    // (dot, ×) opacity for (active, dirty, hovered).
    assert_eq!(tab_close_glyphs(true, false, false), (0., 1.));
    assert_eq!(tab_close_glyphs(false, false, false), (0., 0.));
    assert_eq!(tab_close_glyphs(false, false, true), (0., 1.));
    assert_eq!(tab_close_glyphs(true, true, false), (1., 0.));
    assert_eq!(tab_close_glyphs(false, true, false), (1., 0.));
    assert_eq!(tab_close_glyphs(true, true, true), (0., 1.));
    assert_eq!(tab_close_glyphs(false, true, true), (0., 1.));
}

#[gpui::test]
fn the_close_button_sits_where_vs_code_draws_it(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("main.rs", "fn main() {}\n");
    h.open(cx, &p);
    let (w, hgt) = layout::REFERENCE_WINDOW;
    VisualTestContext::from_window(h.any, cx).simulate_resize(size(px(w), px(hgt)));
    let tab = h.bounds(cx, "tab-0").unwrap();
    let close = h.bounds(cx, "tab-close-0").unwrap();
    // A 20pt action label, its × centered 12.25pt before the tab's end (measured).
    assert_eq!(close.size, size(px(20.), px(20.)));
    // Layout snaps to device pixels: within a quarter point.
    let from_end = (tab.right() - close.center().x).as_f32();
    assert!((from_end - 12.25).abs() <= 0.25, "{from_end}");
    assert_eq!(close.center().y, tab.center().y);
    // Both glyphs are drawn, at 16pt, so hover can swap them.
    for s in ["tab-dirty-glyph-0", "tab-close-glyph-0"] {
        assert_eq!(h.bounds(cx, s).unwrap(), close, "{s}");
    }
    assert_eq!(tab.left().as_f32(), 353.);
}

fn open_pinned(h: &support::Harness, cx: &mut TestAppContext, name: &str) {
    let path = h.file(name, "hello\n");
    h.window
        .update(cx, |wb, window, cx| {
            wb.open_path_with(path, nv_workspace::OpenMode::Pinned, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn set_tab_settings(h: &support::Harness, cx: &mut TestAppContext, json: &str) {
    h.window
        .update(cx, |wb, window, cx| {
            wb.settings.set_user(Some(json)).unwrap();
            wb.apply_settings(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
}

const TAB_SELECTORS: [&str; 6] = ["tab-0", "tab-1", "tab-2", "tab-3", "tab-4", "tab-5"];

fn tab_w(h: &support::Harness, cx: &mut TestAppContext, ix: usize) -> f32 {
    h.bounds(cx, TAB_SELECTORS[ix])
        .unwrap_or_else(|| panic!("tab-{ix} is drawn"))
        .size
        .width
        .as_f32()
}

fn tab_order(h: &support::Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            wb.groups.groups()[0]
                .tabs()
                .iter()
                .map(|t| wb.doc(t.doc).unwrap().file_name())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn fit_tabs_cap_long_names_and_keep_the_natural_width(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let max = nv_shell::parts::fit_tab_max_width;
    assert_eq!((max(600., false), max(600., true)), (400., 400.));
    assert_eq!((max(300., false), max(300., true)), (284., 300.));
    assert_eq!(max(10., false), 0.);

    let spec = nv_settings::schema::get("workbench.editor.tabSizing").unwrap();
    assert_eq!(
        spec.enum_descriptions[0],
        "Size tabs to fit their editor labels, up to a maximum width of 400 pixels."
    );

    let long_name = format!("{}.txt", "very-long-file-name-".repeat(10));
    open_pinned(&h, cx, &long_name);
    open_pinned(&h, cx, "medium-length-label-123.txt");
    open_pinned(&h, cx, "b.txt");
    assert_eq!(h.tabs(cx), 3);

    let long_w = tab_w(&h, cx, 0);
    assert!(
        (long_w - 400.).abs() < 0.5,
        "long tab is 400px, got {long_w}"
    );
    let short_w = tab_w(&h, cx, 2);
    assert!(
        short_w < 115.,
        "no 120px minimum in the modern tabs, got {short_w}"
    );

    let fit_medium = tab_w(&h, cx, 1);
    assert!(
        fit_medium > 120. && fit_medium < 400.,
        "medium width {fit_medium}"
    );
    set_tab_settings(&h, cx, r#"{"workbench.editor.tabSizing":"shrink"}"#);
    let natural_medium = tab_w(&h, cx, 1);
    set_tab_settings(&h, cx, r#"{"workbench.editor.tabSizing":"fit"}"#);
    assert!(
        (fit_medium - natural_medium).abs() < 0.5,
        "fit keeps the natural width: {fit_medium} vs {natural_medium}"
    );

    let long_tab = h.bounds(cx, "tab-0").unwrap();
    let label = h.bounds(cx, "tab-label-0").unwrap();
    assert!(label.size.width.as_f32() < long_w - 30.);
    assert!(label.right() <= long_tab.right());
    let close = h.bounds(cx, "tab-close-0").unwrap();
    assert!(close.left() >= long_tab.left() && close.right() <= long_tab.right());

    h.window
        .update(cx, |wb, window, cx| {
            wb.activate(0, 0, window, cx);
            wb.focus_active_editor(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_input(h.any, "x");
    cx.run_until_parked();
    let dirty = h
        .window
        .update(cx, |wb, _, cx| {
            wb.groups.groups()[0]
                .tabs()
                .first()
                .and_then(|t| wb.doc(t.doc))
                .is_some_and(|d| d.is_dirty(cx))
        })
        .unwrap();
    assert!(dirty, "long tab is dirty");
    let dot = h.bounds(cx, "tab-dirty-glyph-0").unwrap();
    assert!(dot.left() >= long_tab.left() && dot.right() <= long_tab.right());

    let long_id = h
        .window
        .update(cx, |wb, _, _| wb.groups.groups()[0].tabs()[0].doc)
        .unwrap();
    assert_eq!(
        h.window
            .update(cx, |wb, _, _| wb.tab_hover_title(long_id))
            .unwrap(),
        Some(long_id_path(&h, &long_name))
    );

    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(label.center(), None, gpui::Modifiers::none());
    vcx.run_until_parked();
    drop(vcx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(700));
    cx.run_until_parked();
    assert!(
        h.bounds(cx, "reason-tip").is_some(),
        "tooltip opens on hover"
    );

    let away = h.bounds(cx, "editor-text").unwrap().center();
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_move(away, None, gpui::Modifiers::none());
    vcx.run_until_parked();
    drop(vcx);
    h.click(cx, "tab-close-0");
    if cx.pending_prompt().is_some() {
        cx.simulate_prompt_answer("Don't Save");
    }
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 2, "the long tab's close button closed it");
}

fn long_id_path(h: &support::Harness, name: &str) -> String {
    h.dir.join(name).display().to_string()
}

#[gpui::test]
fn fit_tabs_scroll_overflow_and_drop_use_capped_widths(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let names: Vec<String> = (0..5)
        .map(|i| format!("tab-{i}-{}", "n".repeat(90) + ".txt"))
        .collect();
    for n in &names {
        open_pinned(&h, cx, n);
    }
    let strip = h.bounds(cx, "tab-strip").unwrap();
    for i in 0..5 {
        assert!((tab_w(&h, cx, i) - 400.).abs() < 0.5);
    }
    let inner_right = strip.right().as_f32() - 56.;
    let max_x = h
        .window
        .update(cx, |wb, _, _| wb.tab_scroll_max_x(0))
        .unwrap();
    assert!(
        max_x > 500.,
        "strip overflows and scrolls: max_offset {max_x}"
    );
    assert!(
        (max_x + (inner_right - strip.left().as_f32()) - 2000.).abs() < 2.,
        "overflow scroll extent is 5 * 400px wide: max_offset {max_x}, inner width {}",
        inner_right - strip.left().as_f32()
    );

    // The active last tab was scrolled into view inside the tabs viewport.
    let last = h.bounds(cx, "tab-4").unwrap();
    assert!(
        last.left().as_f32() >= strip.left().as_f32() - 1.
            && last.right().as_f32() <= inner_right + 1.,
        "active tab visible in {strip:?}: {last:?}"
    );

    h.window
        .update(cx, |wb, window, cx| wb.activate(0, 0, window, cx))
        .unwrap();
    cx.run_until_parked();
    let t0 = h.bounds(cx, "tab-0").unwrap();
    let t2 = h.bounds(cx, "tab-2").unwrap();
    assert!((t0.left() - strip.left()).abs() < gpui::px(2.));
    let from = gpui::point(t2.left() + gpui::px(30.), t2.center().y);
    let to = gpui::point(t0.left() + gpui::px(300.), t0.center().y);
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    vcx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    drop(vcx);
    cx.run_until_parked();
    assert_eq!(
        tab_order(&h, cx),
        vec![
            names[0].clone(),
            names[2].clone(),
            names[1].clone(),
            names[3].clone(),
            names[4].clone(),
        ]
    );
}

#[gpui::test]
fn wrap_tabs_wraps_fit_tabs_into_rows_with_capped_width(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    for i in 0..6 {
        open_pinned(&h, cx, &format!("wrap-{i}-{}.txt", "x".repeat(90)));
    }
    assert!(tab_w(&h, cx, 0) <= 400.5);
    let one_row_height = h.bounds(cx, "tab-strip").unwrap().size.height.as_f32();

    set_tab_settings(&h, cx, r#"{"workbench.editor.wrapTabs":true}"#);
    let mut tops = Vec::new();
    for sel in &TAB_SELECTORS {
        let b = h.bounds(cx, sel).unwrap();
        assert!(b.size.width.as_f32() <= 400.5 && b.size.width.as_f32() >= 120. - 0.5);
        tops.push(b.top().as_f32());
    }
    assert!(
        tops.iter().any(|&t| t > tops[0] + 20.),
        "wrapped tabs start new rows: {tops:?}"
    );
    assert!(h.bounds(cx, "tab-strip").unwrap().size.height.as_f32() >= 2. * 32. - 1.);
    assert!(one_row_height < 2. * 32.);
    let strip = h.bounds(cx, "tab-strip").unwrap();
    for (i, sel) in TAB_SELECTORS.iter().enumerate() {
        let b = h.bounds(cx, sel).unwrap();
        assert!(
            b.right() <= strip.right() + gpui::px(1.),
            "wrapped tab {i} stays inside the strip horizontally: {b:?} vs {strip:?}"
        );
    }
}

#[test]
fn tab_divider_colours_follow_vs_code_1_151_1_rules() {
    let light = Theme::light_2026();
    assert_eq!(
        tab_divider_color(&light, Some(false), false)
            .map(hex)
            .as_deref(),
        Some("#cecece")
    );
    // Hidden on the first tab, beside the active tab, and in high-contrast themes.
    assert_eq!(tab_divider_color(&light, None, false), None);
    assert_eq!(tab_divider_color(&light, Some(true), false), None);
    assert_eq!(tab_divider_color(&light, Some(false), true), None);
    let dark = Theme::dark_2026();
    assert_eq!(
        tab_divider_color(&dark, Some(false), false)
            .map(hex)
            .as_deref(),
        Some("#2a2b2c")
    );
    let hc = Theme::builtin("Default High Contrast").unwrap();
    assert_eq!(tab_divider_color(&hc, Some(false), false), None);
}

#[gpui::test]
fn connected_tabs_draw_a_divider_between_adjacent_inactive_tabs(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        let p = h.file(name, name);
        h.open(cx, &p);
    }
    // c (tab 2) is active; a and b (tabs 0 and 1) are adjacent inactive tabs.
    cx.update(|cx| nv_shell::settings::set_theme_by_id(cx, "Light 2026"));
    let tab1 = h.bounds(cx, "tab-1").expect("tab 1 drawn");
    let div1 = h
        .bounds(cx, "tab-divider-1")
        .expect("divider between inactive tabs 0 and 1");
    assert_eq!(div1.left(), tab1.left());
    assert_eq!(div1.size.width.as_f32(), 1.0);
    assert_eq!(div1.size.height.as_f32(), 16.0);
    assert_eq!(div1.center().y, tab1.center().y);
    assert!(h.bounds(cx, "tab-divider-0").is_none());
    assert!(h.bounds(cx, "tab-divider-2").is_none());

    // Activate the middle tab: no pair of adjacent inactive tabs remains.
    h.click(cx, "tab-1");
    for ix in 0..3 {
        assert!(
            h.bounds(cx, ["tab-divider-0", "tab-divider-1", "tab-divider-2"][ix])
                .is_none(),
            "no divider with middle tab active ({ix})"
        );
    }

    // Reactivate tab 2 and check high-contrast hiding and Dark 2026's tab.border default.
    h.click(cx, "tab-2");
    cx.update(|cx| nv_shell::settings::set_theme_by_id(cx, "Default High Contrast"));
    assert!(h.bounds(cx, "tab-divider-1").is_none(), "hidden in HC");
    cx.update(|cx| nv_shell::settings::set_theme_by_id(cx, "Dark 2026"));
    assert!(
        h.bounds(cx, "tab-divider-1").is_some(),
        "drawn in Dark 2026 from tab.divider"
    );
}

#[test]
fn corner_masks_follow_the_card_radius() {
    let b = Bounds::new(point(px(352.), px(35.)), size(px(788.), px(833.)));
    let masks = corner_masks(b, 8.);
    let f = |p: gpui::Point<gpui::Pixels>| (p.x.as_f32(), p.y.as_f32());
    // Top-left: the corner, then along the top edge to the arc and down to the left edge.
    assert_eq!(f(masks[0][0]), (352., 35.));
    assert_eq!(f(masks[0][1]), (360., 35.));
    assert_eq!(f(masks[0][4]), (352., 43.));
    // Bottom-right mirrors it.
    assert_eq!(f(masks[2][0]), (1140., 868.));
    assert_eq!(f(masks[2][1]), (1132., 868.));
    assert_eq!(f(masks[2][4]), (1140., 860.));
    for m in masks {
        let (cx0, cy0) = f(m[0]);
        for p in &m[1..] {
            let (x, y) = f(*p);
            assert!((x - cx0).abs() <= 8. && (y - cy0).abs() <= 8., "{m:?}");
        }
    }
}
