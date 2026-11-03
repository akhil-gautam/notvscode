//! `workbench.action.zoomIn/Out/Reset` and `window.zoomLevel` / `window.zoomPerWindow`: the window
//! zoom (bundle `NWt.setZoomLevel`), factor 1.2^level, kept apart from the editor font zoom.
use crate::support;

use gpui::{TestAppContext, WindowHandle};
use nv_editor_view::zoom::{EditorZoom, WindowZoom};
use nv_shell::Workbench;
use support::{Harness, setup};

fn dispatch_in(w: WindowHandle<Workbench>, cx: &mut TestAppContext, id: &'static str) {
    w.update(cx, |_, window, cx| {
        nv_shell::dispatch_command(id, &nv_command::Args::none(), window, cx)
    })
    .unwrap();
    cx.run_until_parked();
}

fn dispatch(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    dispatch_in(h.window, cx, id);
}

fn level_of(w: WindowHandle<Workbench>, cx: &mut TestAppContext) -> f64 {
    w.update(cx, |_, window, cx| {
        let id = window.window_handle().window_id();
        cx.try_global::<WindowZoom>().map_or(0.0, |z| z.level(id))
    })
    .unwrap()
}

fn level(h: &Harness, cx: &mut TestAppContext) -> f64 {
    level_of(h.window, cx)
}

fn settings(h: &Harness, cx: &mut TestAppContext, json: &str) -> std::path::PathBuf {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path.clone()));
    cx.run_until_parked();
    path
}

fn second_window(cx: &mut TestAppContext) -> WindowHandle<Workbench> {
    let w = cx.add_window(Workbench::new);
    w.update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    w
}

#[gpui::test]
fn the_three_commands_step_this_window_only_and_write_no_settings(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = settings(&h, cx, "{}");
    let other = second_window(cx);
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    assert_eq!(level(&h, cx), 2.0);
    assert_eq!(level_of(other, cx), 0.0, "another window is not zoomed");
    dispatch(&h, cx, "workbench.action.zoomOut");
    assert_eq!(level(&h, cx), 1.0);
    dispatch(&h, cx, "workbench.action.zoomReset");
    assert_eq!(level(&h, cx), 0.0);
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "{}",
        "zoomPerWindow (the default) never writes the settings"
    );
}

#[gpui::test]
fn a_step_past_the_bundle_range_is_ignored(cx: &mut TestAppContext) {
    let h = setup(cx);
    settings(&h, cx, r#"{ "window.zoomLevel": 8 }"#);
    assert_eq!(level(&h, cx), 8.0);
    dispatch(&h, cx, "workbench.action.zoomIn");
    assert_eq!(level(&h, cx), 8.0);
    settings(&h, cx, r#"{ "window.zoomLevel": -8 }"#);
    dispatch(&h, cx, "workbench.action.zoomOut");
    assert_eq!(level(&h, cx), -8.0);
}

#[gpui::test]
fn the_stepped_level_is_rounded(cx: &mut TestAppContext) {
    let h = setup(cx);
    settings(&h, cx, r#"{ "window.zoomLevel": 0.5 }"#);
    assert_eq!(level(&h, cx), 0.5, "the configured level is kept as is");
    dispatch(&h, cx, "workbench.action.zoomIn");
    assert_eq!(level(&h, cx), 2.0, "Math.round(0.5 + 1)");
}

#[gpui::test]
fn reset_returns_to_the_configured_level(cx: &mut TestAppContext) {
    let h = setup(cx);
    settings(&h, cx, r#"{ "window.zoomLevel": 3 }"#);
    dispatch(&h, cx, "workbench.action.zoomOut");
    dispatch(&h, cx, "workbench.action.zoomOut");
    assert_eq!(level(&h, cx), 1.0);
    dispatch(&h, cx, "workbench.action.zoomReset");
    assert_eq!(level(&h, cx), 3.0);
}

#[gpui::test]
fn the_setting_is_re_applied_only_when_its_value_changes(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = settings(&h, cx, r#"{ "window.zoomLevel": 3 }"#);
    assert_eq!(level(&h, cx), 3.0);
    dispatch(&h, cx, "workbench.action.zoomIn");
    assert_eq!(level(&h, cx), 4.0);
    std::fs::write(&path, r#"{ "window.zoomLevel": 3, "editor.fontSize": 15 }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path.clone()));
    cx.run_until_parked();
    assert_eq!(
        level(&h, cx),
        4.0,
        "an unrelated change keeps this window's zoom"
    );
    std::fs::write(&path, r#"{ "window.zoomLevel": 1 }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    assert_eq!(level(&h, cx), 1.0);
}

#[gpui::test]
fn with_zoom_per_window_off_the_step_is_written_and_reset_goes_to_zero(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = settings(&h, cx, r#"{ "window.zoomPerWindow": false }"#);
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["window.zoomLevel"], 2);
    assert_eq!(level(&h, cx), 2.0);
    dispatch(&h, cx, "workbench.action.zoomReset");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["window.zoomLevel"], 0);
    assert_eq!(level(&h, cx), 0.0);
}

#[gpui::test]
fn the_editor_text_scales_by_1_2_to_the_level_apart_from_the_font_zoom(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    let font = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, window, cx| {
                let v = wb.focused_view(window, cx).unwrap();
                let (f, l) = v.read(cx).effective_font(cx);
                (f.as_f32(), l.as_f32())
            })
            .unwrap()
    };
    let (base, base_lh) = font(cx);
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    let (f, l) = font(cx);
    assert!((f - base * 1.44).abs() < 0.01);
    assert!(
        (l - base_lh * 1.44).abs() < 0.01,
        "the line height is not truncated"
    );
    assert_eq!(
        cx.update(|cx| cx.default_global::<EditorZoom>().level()),
        0.0
    );
    dispatch(&h, cx, "editor.action.fontZoomIn");
    assert!((font(cx).0 - base * 1.1 * 1.44).abs() < 0.01);
    dispatch(&h, cx, "workbench.action.zoomReset");
    assert!((font(cx).0 - base * 1.1).abs() < 0.01);
}

#[gpui::test]
fn the_level_is_kept_per_window_in_the_session(cx: &mut TestAppContext) {
    let h = setup(cx);
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    let session = h
        .window
        .update(cx, |wb, window, cx| {
            nv_shell::session::capture_window(wb, window, cx)
        })
        .unwrap();
    assert_eq!(session.zoom_level, Some(3.0));
    let w2 = second_window(cx);
    w2.update(cx, |wb, window, cx| {
        wb.restore_session(session, true, window, cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(level_of(w2, cx), 3.0);
}

#[gpui::test]
fn the_keys_resolve(cx: &mut TestAppContext) {
    let h = setup(cx);
    for (keys, command) in [
        ("cmd-=", "workbench.action.zoomIn"),
        ("cmd--", "workbench.action.zoomOut"),
        ("cmd-numpad0", "workbench.action.zoomReset"),
    ] {
        assert_eq!(h.resolves(cx, keys).as_deref(), Some(command), "{keys}");
    }
}
