//! The first window's bounds.
use gpui::{Bounds, point, px, size};
use nv_shell::window::{initial_bounds, min_size};

fn rect(b: Bounds<gpui::Pixels>) -> [f32; 4] {
    [
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
    ]
}

fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

#[test]
fn a_new_window_opens_at_vs_codes_default_size_centred_on_the_display() {
    // VS Code `defaultWindowState` without a workspace is 1200x800, centred on the display's
    // bounds with Math.round (`doGetNewWindowState`). A 1512x982 pt display (14" MacBook Pro)
    // with a 33 pt menu bar:
    let display = b(0., 0., 1512., 982.);
    let work_area = b(0., 33., 1512., 949.);
    assert_eq!(
        rect(initial_bounds(Some(display), Some(work_area), None).unwrap()),
        [156., 91., 1200., 800.]
    );
    // Half points round like JavaScript's Math.round.
    let odd = b(0., 0., 1511., 983.);
    assert_eq!(
        rect(initial_bounds(Some(odd), None, None).unwrap()),
        [156., 92., 1200., 800.]
    );
    assert_eq!(
        rect(initial_bounds(None, None, None).unwrap()),
        [0., 0., 1200., 800.]
    );
}

#[test]
fn on_a_single_display_the_window_is_fitted_into_the_work_area() {
    // VS Code `validateWindowState` with one display: the top-left moves inside the work area,
    // the size shrinks to fit, and a window too far right or down is pulled back.
    let display = b(0., 0., 1280., 800.);
    let work_area = b(0., 25., 1280., 775.);
    assert_eq!(
        rect(initial_bounds(Some(display), Some(work_area), None).unwrap()),
        [40., 25., 1200., 775.]
    );
    let tiny = b(0., 0., 1024., 640.);
    assert_eq!(
        rect(initial_bounds(Some(tiny), Some(b(0., 25., 1024., 615.)), None).unwrap()),
        [0., 25., 1024., 615.]
    );
}

#[test]
fn explicit_bounds_win_and_bad_ones_are_errors() {
    assert_eq!(
        rect(initial_bounds(None, None, Some("10, 20,1440,900")).unwrap()),
        [10., 20., 1440., 900.]
    );
    for bad in ["", "1,2,3", "a,b,c,d", "0,0,0,900", "1,2,3,4,5"] {
        assert!(initial_bounds(None, None, Some(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn the_window_cannot_shrink_below_vs_codes_minimum() {
    let min = min_size();
    assert_eq!(
        (f32::from(min.width), f32::from(min.height)),
        (400.0, 270.0)
    );
}
