//! The minimap beside the scrollbar: on by default, off with `editor.minimap.enabled`,
//! sized by `maxColumn`, its slider always shown with `showSlider: always`, and a click on
//! it scrolls the editor there without moving the cursor.
use crate::support;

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
    // A document that can scroll: the slider is `display: none` otherwise.
    let p = h.file("a.txt", &"one\n".repeat(100));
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

// Task 24: Toggle Minimap and the scrollbar's context menu.

use gpui::{Focusable, MouseButton, Point, VisualTestContext};
use nv_widgets::context_menu::Entry;
use support::Harness;

fn user_settings(cx: &mut TestAppContext, h: &Harness, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    let p = path.clone();
    cx.update(|cx| nv_shell::load_user_settings(cx, p));
    cx.run_until_parked();
    path
}

fn dispatch(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(id, &nv_command::Args::none(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn label(e: &Entry) -> String {
    match e {
        Entry::Separator => "|".to_string(),
        Entry::Item(i) => format!(
            "{}{}{}",
            if i.checked { "✓ " } else { "" },
            i.label,
            if i.enabled { "" } else { "~" }
        ),
        Entry::Submenu(s) => format!("{} >", s.label),
    }
}

fn menu(h: &Harness, cx: &mut TestAppContext) -> Option<Vec<String>> {
    h.window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .map(|entries| entries.iter().map(label).collect())
}

/// The entries of the submenu called `name` in the open menu.
fn submenu(h: &Harness, cx: &mut TestAppContext, name: &str) -> Vec<String> {
    let entries = h
        .window
        .update(cx, |wb, _, cx| wb.context_menu_entries(cx))
        .unwrap()
        .expect("a menu is open");
    entries
        .iter()
        .find_map(|e| match e {
            Entry::Submenu(s) if s.label.as_ref() == name => {
                Some(s.entries.iter().map(label).collect())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no submenu {name}"))
}

fn right_click(h: &Harness, cx: &mut TestAppContext, at: Point<gpui::Pixels>) {
    let vcx = &mut VisualTestContext::from_window(h.any, cx);
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
}

fn long_file(h: &Harness, cx: &mut TestAppContext) {
    let p = h.file("long.txt", &"line\n".repeat(300));
    h.open(cx, &p);
    h.bounds(cx, "editor-card").expect("drawn");
}

/// A window point on the minimap and one on the vertical scrollbar.
fn points(h: &Harness, cx: &mut TestAppContext) -> (Point<gpui::Pixels>, Point<gpui::Pixels>) {
    h.window
        .update(cx, |wb, _, cx| {
            let v = wb.active_view().unwrap().read(cx);
            let b = v.last_bounds().unwrap();
            let mm = v.last_plan().and_then(|p| p.minimap).expect("minimap");
            (
                point(
                    b.origin.x + px(mm.x + mm.width / 2.0),
                    b.origin.y + px(300.),
                ),
                point(b.origin.x + b.size.width - px(5.), b.origin.y + px(300.)),
            )
        })
        .unwrap()
}

fn minimap_width(h: &Harness, cx: &mut TestAppContext) -> f32 {
    h.window
        .update(cx, |wb, window, cx| {
            window.refresh();
            wb.active_view().unwrap().read(cx).minimap_width()
        })
        .unwrap()
}

#[gpui::test]
fn toggle_minimap_is_a_palette_command_that_writes_the_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{}\n");
    long_file(&h, cx);
    let title = cx.update(|cx| {
        cx.global::<nv_shell::Commands>()
            .0
            .iter()
            .find(|e| e.meta.id.0 == "editor.action.toggleMinimap")
            .map(|e| e.meta.display_title())
    });
    assert_eq!(title.as_deref(), Some("View: Toggle Minimap"));
    assert!(!nv_shell::editor_commands::is_editor_command(
        "editor.action.toggleMinimap"
    ));
    assert!(minimap_width(&h, cx) > 0.0);
    dispatch(&h, cx, "editor.action.toggleMinimap");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#""editor.minimap.enabled": false"#),
        "{text}"
    );
    h.bounds(cx, "editor-card");
    assert_eq!(minimap_width(&h, cx), 0.0);
    dispatch(&h, cx, "editor.action.toggleMinimap");
    h.bounds(cx, "editor-card");
    assert!(minimap_width(&h, cx) > 0.0);
}

#[gpui::test]
fn a_right_click_on_the_minimap_shows_the_minimap_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    long_file(&h, cx);
    let (minimap, _) = points(&h, cx);
    right_click(&h, cx, minimap);
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "✓ Minimap",
            "|",
            "✓ Render Characters",
            "Vertical size >",
            "Slider >",
            "Side >"
        ]
    );
    assert_eq!(
        submenu(&h, cx, "Vertical size"),
        ["✓ Proportional", "Fill", "Fit"]
    );
    assert_eq!(submenu(&h, cx, "Slider"), ["✓ Mouse Over", "Always"]);
    assert_eq!(submenu(&h, cx, "Side"), ["✓ Right", "Left"]);
}

#[gpui::test]
fn a_right_click_on_the_vertical_scrollbar_shows_the_same_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    long_file(&h, cx);
    let (_, bar) = points(&h, cx);
    right_click(&h, cx, bar);
    assert_eq!(menu(&h, cx).expect("a menu opened").len(), 6);
}

#[gpui::test]
fn a_right_click_on_the_text_still_shows_the_editor_menu(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, "{}\n");
    long_file(&h, cx);
    let b = h.bounds(cx, "editor-text").expect("editor drawn");
    right_click(&h, cx, point(b.origin.x + px(90.), b.origin.y + px(8.)));
    let entries = menu(&h, cx).expect("a menu opened");
    assert!(entries.iter().any(|e| e.starts_with("Cut")), "{entries:?}");
    assert!(
        !entries.iter().any(|e| e.contains("Minimap")),
        "{entries:?}"
    );
}

fn settings_text(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[gpui::test]
fn choosing_an_entry_writes_the_user_setting_and_returns_the_focus(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = user_settings(cx, &h, "{}\n");
    long_file(&h, cx);
    let (minimap, _) = points(&h, cx);
    // Vertical size > Fill: Minimap, Render Characters, Vertical size, then into it.
    right_click(&h, cx, minimap);
    cx.simulate_keystrokes(h.any, "down down down enter down enter");
    cx.run_until_parked();
    assert!(
        settings_text(&path).contains(r#""editor.minimap.size": "fill""#),
        "{}",
        settings_text(&path)
    );
    assert!(
        !h.window
            .update(cx, |wb, _, _| wb.context_menu_open())
            .unwrap()
    );
    h.bounds(cx, "editor-card");
    let (fill, focused) = h
        .window
        .update(cx, |wb, window, cx| {
            window.refresh();
            let v = wb.active_view().unwrap().clone();
            let plan_fill = v
                .read(cx)
                .last_plan()
                .and_then(|p| p.minimap)
                .map(|m| m.geometry.height_is_editor_height);
            (plan_fill, v.read(cx).focus_handle(cx).is_focused(window))
        })
        .unwrap();
    assert_eq!(fill, Some(true));
    assert!(focused, "the editor has the focus again");
    // Side > Left (the third submenu: Minimap, Render, Size, Slider, Side).
    let (minimap, _) = points(&h, cx);
    right_click(&h, cx, minimap);
    cx.simulate_keystrokes(h.any, "down down down down down enter down enter");
    cx.run_until_parked();
    assert!(settings_text(&path).contains(r#""editor.minimap.side": "left""#));
    h.bounds(cx, "editor-card");
    let x = h
        .window
        .update(cx, |wb, window, cx| {
            window.refresh();
            wb.active_view()
                .unwrap()
                .read(cx)
                .last_plan()
                .and_then(|p| p.minimap)
                .map(|m| m.x)
        })
        .unwrap();
    assert_eq!(x, Some(0.0));
    // Slider > Always.
    let (minimap, _) = points(&h, cx);
    right_click(&h, cx, minimap);
    cx.simulate_keystrokes(h.any, "down down down down enter down enter");
    cx.run_until_parked();
    assert!(settings_text(&path).contains(r#""editor.minimap.showSlider": "always""#));
    // Render Characters, then Minimap.
    let (minimap, _) = points(&h, cx);
    right_click(&h, cx, minimap);
    cx.simulate_keystrokes(h.any, "down down enter");
    cx.run_until_parked();
    assert!(settings_text(&path).contains(r#""editor.minimap.renderCharacters": false"#));
    let (minimap, _) = points(&h, cx);
    right_click(&h, cx, minimap);
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    assert!(settings_text(&path).contains(r#""editor.minimap.enabled": false"#));
}

#[gpui::test]
fn with_the_minimap_off_the_other_entries_are_disabled(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(cx, &h, r#"{ "editor.minimap.enabled": false }"#);
    long_file(&h, cx);
    let b = h.bounds(cx, "editor-card").expect("drawn");
    let bar = point(b.origin.x + b.size.width - px(5.), b.origin.y + px(300.));
    right_click(&h, cx, bar);
    assert_eq!(
        menu(&h, cx).expect("a menu opened"),
        [
            "Minimap",
            "|",
            "✓ Render Characters~",
            "Vertical size~",
            "Slider~",
            "Side~"
        ]
    );
    cx.simulate_keystrokes(h.any, "down enter");
    cx.run_until_parked();
    h.bounds(cx, "editor-card");
    assert!(minimap_width(&h, cx) > 0.0, "choosing Minimap turned it on");
}

#[gpui::test]
fn the_checked_state_follows_a_changed_setting(cx: &mut TestAppContext) {
    let h = setup(cx);
    user_settings(
        &mut *cx,
        &h,
        r#"{ "editor.minimap.size": "fit", "editor.minimap.showSlider": "always",
             "editor.minimap.side": "left" }"#,
    );
    long_file(&h, cx);
    let (minimap, _) = points(&h, cx);
    right_click(&h, cx, minimap);
    assert_eq!(
        submenu(&h, cx, "Vertical size"),
        ["Proportional", "Fill", "✓ Fit"]
    );
    assert_eq!(submenu(&h, cx, "Slider"), ["Mouse Over", "✓ Always"]);
    assert_eq!(submenu(&h, cx, "Side"), ["Right", "✓ Left"]);
}
