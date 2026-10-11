//! `editor.action.fontZoomIn/Out/Reset`: palette-only commands that step the window's editor
//! zoom (`EditorZoom`), from any focus.
use crate::support;

use gpui::TestAppContext;
use nv_editor_view::zoom::EditorZoom;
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
    cx.update(|cx| cx.try_global::<EditorZoom>().map_or(0.0, EditorZoom::level))
}

#[gpui::test]
fn the_three_commands_step_the_global_level(cx: &mut TestAppContext) {
    let h = setup(cx);
    dispatch(&h, cx, "editor.action.fontZoomIn");
    dispatch(&h, cx, "editor.action.fontZoomIn");
    assert_eq!(level(cx), 2.0);
    dispatch(&h, cx, "editor.action.fontZoomOut");
    assert_eq!(level(cx), 1.0);
    dispatch(&h, cx, "editor.action.fontZoomReset");
    assert_eq!(level(cx), 0.0);
    for _ in 0..7 {
        dispatch(&h, cx, "editor.action.fontZoomOut");
    }
    assert_eq!(level(cx), -5.0);
    dispatch(&h, cx, "editor.action.fontZoomReset");
    for _ in 0..30 {
        dispatch(&h, cx, "editor.action.fontZoomIn");
    }
    assert_eq!(level(cx), 20.0);
    dispatch(&h, cx, "editor.action.fontZoomReset");
}

#[gpui::test]
fn the_commands_work_without_editor_focus_and_are_not_editor_commands(cx: &mut TestAppContext) {
    let h = setup(cx);
    // No editor is open, so none has focus.
    dispatch(&h, cx, "editor.action.fontZoomIn");
    assert_eq!(level(cx), 1.0);
    for id in [
        "editor.action.fontZoomIn",
        "editor.action.fontZoomOut",
        "editor.action.fontZoomReset",
    ] {
        assert!(!nv_shell::editor_commands::is_editor_command(id), "{id}");
    }
    dispatch(&h, cx, "editor.action.fontZoomReset");
}

#[gpui::test]
fn the_commands_are_listed_under_the_bundle_titles(cx: &mut TestAppContext) {
    let h = setup(cx);
    let _ = &h;
    for (id, title) in [
        ("editor.action.fontZoomIn", "Increase Editor Font Size"),
        ("editor.action.fontZoomOut", "Decrease Editor Font Size"),
        ("editor.action.fontZoomReset", "Reset Editor Font Size"),
    ] {
        let found = cx.update(|cx| {
            cx.global::<nv_shell::Commands>()
                .0
                .get(id)
                .map(|e| (e.meta.title, e.meta.category))
        });
        assert_eq!(found, Some((title, None)), "{id}");
    }
}
