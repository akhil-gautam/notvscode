//! New Window (`workbench.action.newWindow`, Shift+Cmd+N): an empty window with its own
//! backup id, placed by `window.newWindowDimensions` (nls 24796) when another window is open.
mod support;

use gpui::{Bounds, Pixels, TestAppContext, WindowBounds, WindowHandle, point, px, size};
use nv_settings::NewWindowDimensions as Mode;
use nv_shell::{
    Workbench,
    window::{NEW_WINDOW_OFFSET, new_window_bounds, open_new_window, window_bounds_for},
};

fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

fn rect(b: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
    ]
}

const AREA: (f32, f32, f32, f32) = (0., 33., 1512., 949.);

fn area() -> Bounds<Pixels> {
    b(AREA.0, AREA.1, AREA.2, AREA.3)
}

fn default_size() -> gpui::Size<Pixels> {
    size(px(1200.), px(800.))
}

fn windowed(w: WindowBounds) -> [f32; 4] {
    match w {
        WindowBounds::Windowed(b) => rect(b),
        other => panic!("not a normal window: {other:?}"),
    }
}

fn workbenches(cx: &mut TestAppContext) -> Vec<WindowHandle<Workbench>> {
    cx.update(|cx| {
        cx.windows()
            .into_iter()
            .filter_map(|w| w.downcast::<Workbench>())
            .collect()
    })
}

#[gpui::test]
fn shift_cmd_n_is_bound_and_opens_an_empty_window(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    h.file("a.txt", "a\n");
    let first_backup = h.window.update(cx, |wb, _, _| wb.backup_id()).unwrap();
    cx.simulate_keystrokes(h.any, "shift-cmd-n");
    cx.run_until_parked();
    let all = workbenches(cx);
    assert_eq!(all.len(), 2, "a second window opened");
    let new = all.into_iter().find(|w| *w != h.window).unwrap();
    let (docs, folder, backup) = new
        .update(cx, |wb, _, _| {
            (wb.documents.len(), wb.folder.clone(), wb.backup_id())
        })
        .unwrap();
    assert_eq!(docs, 0, "no editors are restored");
    assert_eq!(folder, None, "an empty window");
    assert_ne!(backup, first_backup, "its own backup id");
}

#[test]
fn default_centres_the_new_window_on_the_display() {
    // The work area's centre, Math.round like `doGetNewWindowState`.
    let got = window_bounds_for(
        Mode::Default,
        Some(b(10., 50., 800., 600.)),
        area(),
        default_size(),
    );
    assert_eq!(windowed(got), [156., 108., 1200., 800.]);
    // A window larger than the work area shrinks to it.
    let got = window_bounds_for(Mode::Default, None, b(0., 25., 1000., 700.), default_size());
    assert_eq!(windowed(got), [0., 25., 1000., 700.]);
}

#[test]
fn offset_shifts_30px_right_and_down_and_clamps_to_the_work_area() {
    assert_eq!(NEW_WINDOW_OFFSET, 30.);
    let active = b(100., 100., 800., 600.);
    let got = window_bounds_for(Mode::Offset, Some(active), area(), default_size());
    assert_eq!(windowed(got), [130., 130., 800., 600.]);
    // Pushed past the right and bottom edges: pulled back inside.
    let active = b(700., 400., 800., 600.);
    let got = window_bounds_for(Mode::Offset, Some(active), area(), default_size());
    assert_eq!(windowed(got), [712., 382., 800., 600.]);
    // Wider than the work area: the size shrinks and the origin is the area's.
    let active = b(0., 33., 1600., 1000.);
    let got = window_bounds_for(Mode::Offset, Some(active), area(), default_size());
    assert_eq!(windowed(got), [0., 33., 1512., 949.]);
}

#[test]
fn inherit_uses_the_active_windows_bounds_and_maximized_and_fullscreen_follow_the_mode() {
    let active = b(40., 60., 900., 700.);
    let got = window_bounds_for(Mode::Inherit, Some(active), area(), default_size());
    assert_eq!(windowed(got), [40., 60., 900., 700.]);
    // Nothing to inherit from: the default.
    let got = window_bounds_for(Mode::Inherit, None, area(), default_size());
    assert_eq!(windowed(got), [156., 108., 1200., 800.]);
    // The restore size of a maximized or fullscreen window is the centred default.
    match window_bounds_for(Mode::Maximized, Some(active), area(), default_size()) {
        WindowBounds::Maximized(r) => assert_eq!(rect(r), [156., 108., 1200., 800.]),
        other => panic!("{other:?}"),
    }
    match window_bounds_for(Mode::Fullscreen, Some(active), area(), default_size()) {
        WindowBounds::Fullscreen(r) => assert_eq!(rect(r), [156., 108., 1200., 800.]),
        other => panic!("{other:?}"),
    }
}

fn user_settings(cx: &mut TestAppContext, json: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, json).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
    dir
}

#[gpui::test]
fn the_first_window_ignores_the_setting(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let _dir = user_settings(cx, r#"{ "window.newWindowDimensions": "maximized" }"#);
    assert!(workbenches(cx).is_empty());
    let first = cx.update(|cx| new_window_bounds(cx, None));
    assert!(
        matches!(first, WindowBounds::Windowed(_)),
        "no window is open yet: {first:?}"
    );
    let first = cx.update(|cx| open_new_window(cx, None)).unwrap();
    cx.run_until_parked();
    // With one open, the setting applies.
    let second = cx.update(|cx| new_window_bounds(cx, None));
    assert!(matches!(second, WindowBounds::Maximized(_)), "{second:?}");
    let _ = first;
}

#[gpui::test]
fn the_new_window_is_trusted_per_the_empty_window_setting_and_has_its_own_backup_id(
    cx: &mut TestAppContext,
) {
    for (setting, trusted) in [("true", true), ("false", false)] {
        let h = support::setup_with(cx, |_| {});
        let _dir = user_settings(
            cx,
            &format!(r#"{{ "security.workspace.trust.emptyWindow": {setting} }}"#),
        );
        let new = cx.update(|cx| open_new_window(cx, None)).unwrap();
        cx.run_until_parked();
        let (got, id) = new
            .update(cx, |wb, _, _| (wb.is_workspace_trusted(), wb.backup_id()))
            .unwrap();
        assert_eq!(got, trusted, "emptyWindow: {setting}");
        let first = h.window.update(cx, |wb, _, _| wb.backup_id()).unwrap();
        assert_ne!(id, first);
        assert!(!id.is_empty());
        cx.update(|cx| {
            new.update(cx, |_, window, _| window.remove_window()).ok();
        });
        cx.run_until_parked();
    }
}
