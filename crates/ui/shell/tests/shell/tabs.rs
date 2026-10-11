//! Editor tabs as VS Code 1.139's connected modern tabs.
use crate::support;

use gpui::{Bounds, TestAppContext, VisualTestContext, point, px, size};
use nv_shell::{
    layout,
    parts::{TabStyle, corner_masks, tab_close_glyphs},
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
