//! `workbench.action.zoomIn/Out/Reset` and `window.zoomLevel`: the window zoom (`NWt.setZoomLevel`),
//! factor 1.2^level, kept apart from the editor font zoom.
mod support;

use gpui::TestAppContext;
use nv_editor_view::zoom::{EditorZoom, WindowZoom};
use support::{Harness, setup};

fn dispatch(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |_, window, cx| {
            nv_shell::dispatch_command(id, &nv_command::Args::none(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
}

fn level(cx: &mut TestAppContext) -> f64 {
    cx.update(|cx| cx.try_global::<WindowZoom>().map_or(0.0, WindowZoom::level))
}

#[gpui::test]
fn the_three_commands_step_the_window_level(cx: &mut TestAppContext) {
    let h = setup(cx);
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    assert_eq!(level(cx), 2.0);
    dispatch(&h, cx, "workbench.action.zoomOut");
    assert_eq!(level(cx), 1.0);
    dispatch(&h, cx, "workbench.action.zoomReset");
    assert_eq!(level(cx), 0.0);
    for _ in 0..12 {
        dispatch(&h, cx, "workbench.action.zoomOut");
    }
    assert_eq!(level(cx), -8.0, "clamped to the bundle's range");
}

#[gpui::test]
fn the_editor_text_scales_by_1_2_to_the_level_apart_from_the_font_zoom(cx: &mut TestAppContext) {
    let h = setup(cx);
    let p = h.file("a.txt", "x\n");
    h.open(cx, &p);
    let size = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                let v = wb.focused_view(cx).unwrap();
                v.read(cx).effective_font(cx).0.as_f32()
            })
            .unwrap()
    };
    let base = size(cx);
    dispatch(&h, cx, "workbench.action.zoomIn");
    dispatch(&h, cx, "workbench.action.zoomIn");
    assert!((size(cx) - base * 1.44).abs() < 0.01);
    assert_eq!(
        cx.update(|cx| cx.default_global::<EditorZoom>().level()),
        0.0
    );
    dispatch(&h, cx, "editor.action.fontZoomIn");
    assert!((size(cx) - base * 1.1 * 1.44).abs() < 0.01);
    dispatch(&h, cx, "workbench.action.zoomReset");
    assert!((size(cx) - base * 1.1).abs() < 0.01);
}

#[gpui::test]
fn the_setting_applies_live_and_the_keys_resolve(cx: &mut TestAppContext) {
    let h = setup(cx);
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "window.zoomLevel": 3 }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path.clone()));
    cx.run_until_parked();
    assert_eq!(level(cx), 3.0);
    std::fs::write(&path, r#"{ "window.zoomLevel": -2 }"#).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    assert_eq!(level(cx), -2.0);
    assert_eq!(
        h.resolves(cx, "cmd-=").as_deref(),
        Some("workbench.action.zoomIn")
    );
    assert_eq!(
        h.resolves(cx, "cmd--").as_deref(),
        Some("workbench.action.zoomOut")
    );
    assert_eq!(
        h.resolves(cx, "cmd-numpad0").as_deref(),
        Some("workbench.action.zoomReset")
    );
}
