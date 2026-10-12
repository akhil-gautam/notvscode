//! New Window (`workbench.action.newWindow`, Shift+Cmd+N): an empty window with its own
//! backup id, placed by `window.newWindowDimensions` (nls 24796) when another window is open.
use crate::support;

use gpui::{Bounds, Pixels, TestAppContext, WindowBounds, WindowHandle, point, px, size};
use nv_settings::NewWindowDimensions as Mode;
use nv_shell::{
    Workbench,
    window::{
        NEW_WINDOW_OFFSET, ensure_no_overlap, new_window_bounds, open_new_window, reopen,
        window_bounds_for,
    },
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
            (
                wb.documents.iter().filter(|d| d.pane.is_none()).count(),
                wb.folder.clone(),
                wb.backup_id(),
            )
        })
        .unwrap();
    assert_eq!(docs, 0, "no editors are restored");
    assert_eq!(folder, None, "an empty window");
    assert_ne!(backup, first_backup, "its own backup id");
}

fn display() -> Bounds<Pixels> {
    b(0., 0., 1512., 982.)
}

fn bounds_for(mode: Mode, active: Option<WindowBounds>, others: &[Bounds<Pixels>]) -> WindowBounds {
    window_bounds_for(
        mode,
        active,
        display(),
        Some(area()),
        default_size(),
        others,
    )
}

#[test]
fn default_centres_the_new_window_on_the_display_not_the_work_area() {
    // `Math.round(display.x + display.width / 2 - width / 2)`: 156, 91 (the work area's
    // centre would be 108).
    let got = bounds_for(Mode::Default, None, &[]);
    assert_eq!(windowed(got), [156., 91., 1200., 800.]);
    // A window larger than the work area shrinks to it.
    let got = window_bounds_for(
        Mode::Default,
        None,
        b(0., 0., 1000., 725.),
        Some(b(0., 25., 1000., 700.)),
        default_size(),
        &[],
    );
    assert_eq!(windowed(got), [0., 25., 1000., 700.]);
}

#[test]
fn ensure_no_overlap_moves_30px_until_no_window_shares_an_x_or_a_y() {
    assert_eq!(NEW_WINDOW_OFFSET, 30.);
    assert_eq!(ensure_no_overlap(156., 91., &[]), (156., 91.));
    // The same x.
    assert_eq!(
        ensure_no_overlap(156., 91., &[b(156., 0., 10., 10.)]),
        (186., 121.)
    );
    // The same y only.
    assert_eq!(
        ensure_no_overlap(156., 91., &[b(0., 91., 10., 10.)]),
        (186., 121.)
    );
    // Three stacked windows stagger: the fourth lands on the third step.
    let open = [
        b(156., 91., 1., 1.),
        b(186., 121., 1., 1.),
        b(216., 151., 1., 1.),
    ];
    assert_eq!(ensure_no_overlap(156., 91., &open), (246., 181.));
}

#[test]
fn default_cascades_over_the_open_windows() {
    let first = windowed(bounds_for(Mode::Default, None, &[]));
    let open = [b(first[0], first[1], first[2], first[3])];
    assert_eq!(
        windowed(bounds_for(Mode::Default, None, &open)),
        [186., 121., 1200., 800.]
    );
}

#[test]
fn offset_copies_the_active_window_and_cascades_inherit_does_not() {
    let active = b(100., 100., 800., 600.);
    let open = [active];
    // The copy collides with the window it copies, so it moves 30 right and down.
    let got = bounds_for(Mode::Offset, Some(WindowBounds::Windowed(active)), &open);
    assert_eq!(windowed(got), [130., 130., 800., 600.]);
    // `inherit` is the window's bounds as they are (the overlap step is skipped).
    let got = bounds_for(Mode::Inherit, Some(WindowBounds::Windowed(active)), &open);
    assert_eq!(windowed(got), [100., 100., 800., 600.]);
    // Nothing to copy: the default.
    let got = bounds_for(Mode::Inherit, None, &[]);
    assert_eq!(windowed(got), [156., 91., 1200., 800.]);
}

#[test]
fn inherit_and_offset_keep_a_maximized_mode_and_take_only_the_mode_of_a_fullscreen_one() {
    let active = b(40., 60., 900., 700.);
    match bounds_for(
        Mode::Inherit,
        Some(WindowBounds::Maximized(active)),
        &[active],
    ) {
        WindowBounds::Maximized(r) => assert_eq!(rect(r), [40., 60., 900., 700.]),
        other => panic!("{other:?}"),
    }
    // A fullscreen window gives its mode, over the centred default bounds, with no cascade.
    for mode in [Mode::Inherit, Mode::Offset] {
        match bounds_for(
            mode,
            Some(WindowBounds::Fullscreen(active)),
            &[b(156., 91., 1., 1.)],
        ) {
            WindowBounds::Fullscreen(r) => {
                assert_eq!(rect(r), [156., 91., 1200., 800.], "{mode:?}")
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn maximized_and_fullscreen_settings_take_the_mode_over_the_centred_default_without_cascading() {
    let open = [b(156., 91., 1., 1.)];
    match bounds_for(Mode::Maximized, None, &open) {
        WindowBounds::Maximized(r) => assert_eq!(rect(r), [156., 91., 1200., 800.]),
        other => panic!("{other:?}"),
    }
    match bounds_for(
        Mode::Fullscreen,
        Some(WindowBounds::Windowed(b(1., 2., 3., 4.))),
        &open,
    ) {
        WindowBounds::Fullscreen(r) => assert_eq!(rect(r), [156., 91., 1200., 800.]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_window_with_a_folder_is_1440_by_900_and_an_empty_one_1200_by_800() {
    assert_eq!(nv_shell::layout::FOLDER_WINDOW, (1440., 900.));
    assert_eq!(nv_shell::layout::DEFAULT_WINDOW, (1200., 800.));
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
    let first = cx.update(|cx| new_window_bounds(cx, None, false));
    assert!(
        matches!(first, WindowBounds::Windowed(_)),
        "no window is open yet: {first:?}"
    );
    let first = cx.update(|cx| open_new_window(cx, None)).unwrap();
    cx.run_until_parked();
    // With one open, the setting applies.
    let second = cx.update(|cx| new_window_bounds(cx, None, false));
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

#[gpui::test]
fn the_new_window_shows_welcome_by_the_startup_editor_and_nothing_when_it_is_none(
    cx: &mut TestAppContext,
) {
    for (setting, want) in [("welcomePage", 1usize), ("none", 0)] {
        let _h = support::setup(cx);
        let _dir = user_settings(
            cx,
            &format!(r#"{{ "workbench.startupEditor": "{setting}" }}"#),
        );
        let new = cx.update(|cx| open_new_window(cx, None)).unwrap();
        cx.run_until_parked();
        let panes = new
            .update(cx, |wb, _, _| {
                wb.documents.iter().filter(|d| d.pane.is_some()).count()
            })
            .unwrap();
        assert_eq!(panes, want, "workbench.startupEditor: {setting}");
        cx.update(|cx| {
            new.update(cx, |_, window, _| window.remove_window()).ok();
        });
        cx.run_until_parked();
    }
}

/// I5: a Dock click with no window open opens an empty one (`app.on("activate")`, MAIN
/// 1141444), placed where the last window closed (`lastClosedState`, MAIN 899400, C6 m-5);
/// with a window open it opens none.
#[gpui::test]
fn the_dock_icon_opens_an_empty_window_only_when_none_is_open(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.update(reopen);
    cx.run_until_parked();
    assert_eq!(workbenches(cx).len(), 1, "a window is open: nothing opens");
    let closed = h
        .window
        .update(cx, |_, window, _| window.window_bounds())
        .unwrap();
    h.window
        .update(cx, |wb, window, cx| wb.close_window(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(workbenches(cx).is_empty());
    cx.update(reopen);
    cx.run_until_parked();
    let all = workbenches(cx);
    assert_eq!(all.len(), 1, "one empty window opened");
    let (folder, bounds) = all[0]
        .update(cx, |wb, window, _| {
            (wb.folder.clone(), window.window_bounds())
        })
        .unwrap();
    assert_eq!(folder, None);
    assert_eq!(bounds, closed, "where the last window was");
}
