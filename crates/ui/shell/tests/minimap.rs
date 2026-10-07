//! The minimap beside the scrollbar: on by default, off with `editor.minimap.enabled`,
//! sized by `maxColumn`, its slider always shown with `showSlider: always`, and a click on
//! it scrolls the editor there without moving the cursor.
mod support;

use gpui::{Modifiers, TestAppContext, point, px};
use support::setup;

#[gpui::test]
fn a_click_on_the_minimap_scrolls_there(cx: &mut TestAppContext) {
    let h = setup(cx);
    let text: String = (0..2000).map(|i| format!("line {i}\n")).collect();
    let p = h.file("long.txt", &text);
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    let (width, bounds) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let v = v.read(cx);
            (v.minimap_width(), v.last_bounds())
        })
        .unwrap();
    assert!(width > 8.0, "the minimap is drawn: {width}");
    let bounds = bounds.expect("laid out");
    // Near the bottom of the minimap, just left of the scrollbar.
    let at = point(
        bounds.origin.x + bounds.size.width - px(14. + width / 2.),
        bounds.origin.y + bounds.size.height - px(10.),
    );
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
    let (scroll, cursor) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap();
            let e = v.read(cx).editor();
            (e.scroll_row(), e.selections().primary().head)
        })
        .unwrap();
    assert!(scroll > 100.0, "scrolled to {scroll}");
    assert_eq!(cursor, 0, "the cursor stays");
}

#[gpui::test]
fn the_setting_turns_the_minimap_off(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "editor.minimap.enabled": false }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let p = h.file("a.txt", "one\n");
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    let width = h
        .window
        .update(cx, |wb, _, cx| {
            wb.active_view().unwrap().read(cx).minimap_width()
        })
        .unwrap();
    assert_eq!(width, 0.0);
}

#[gpui::test]
fn max_column_and_show_slider_come_from_the_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{ "editor.minimap.maxColumn": 40, "editor.minimap.showSlider": "always" }"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let p = h.file("a.txt", "one\n");
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    let (width, slider, theme_slider) = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let ms = v.style().minimap.clone().unwrap();
            (v.minimap_width(), v.minimap_slider_color(), ms.slider)
        })
        .unwrap();
    assert_eq!(width, 40.0, "maxColumn caps the width");
    assert_eq!(
        slider,
        Some(theme_slider),
        "always shown, without the pointer over it"
    );
}

#[gpui::test]
fn the_minimap_settings_reach_the_editor(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{ "editor.minimap.side": "left", "editor.minimap.scale": 2,
             "editor.minimap.renderCharacters": false, "editor.minimap.size": "fill" }"#,
    )
    .unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    let p = h.file("a.txt", &"line\n".repeat(100));
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
    let g = h
        .window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            v.last_plan()
                .and_then(|p| p.minimap)
                .expect("the minimap is on")
                .geometry
        })
        .unwrap();
    assert_eq!(g.left, 0.0);
    // The window's scale factor is 2 in the test platform: scale 2 is 4 device pixels.
    let ratio = h
        .window
        .update(cx, |_, window, _| window.scale_factor())
        .unwrap();
    let want = if ratio >= 2.0 { 4 } else { 2 };
    assert_eq!(
        (g.scale, ratio),
        (want, ratio),
        "device scale at ratio {ratio}"
    );
    assert_eq!(g.render, nv_editor_view::minimap::MinimapRender::Blocks);
    assert!(g.height_is_editor_height);
}
