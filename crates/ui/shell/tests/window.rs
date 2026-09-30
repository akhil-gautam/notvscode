//! The first window's bounds.
use gpui::{Bounds, point, px, size};
use nv_shell::window::initial_bounds;

fn rect(b: Bounds<gpui::Pixels>) -> [f32; 4] {
    [
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(b.size.width),
        f32::from(b.size.height),
    ]
}

#[test]
fn the_window_opens_at_the_reference_size_centred_like_vs_code() {
    // A 1512x982 pt display (14" MacBook Pro): VS Code's reference window sits at (36, 41).
    let display = Bounds::new(point(px(0.), px(0.)), size(px(1512.), px(982.)));
    assert_eq!(
        rect(initial_bounds(Some(display), None).unwrap()),
        [36., 41., 1440., 900.]
    );
    // Half points round like JavaScript's Math.round.
    let odd = Bounds::new(point(px(0.), px(0.)), size(px(1511.), px(983.)));
    assert_eq!(
        rect(initial_bounds(Some(odd), None).unwrap()),
        [36., 42., 1440., 900.]
    );
    assert_eq!(
        rect(initial_bounds(None, None).unwrap()),
        [0., 0., 1440., 900.]
    );
}

#[test]
fn explicit_bounds_win_and_bad_ones_are_errors() {
    assert_eq!(
        rect(initial_bounds(None, Some("10, 20,1440,900")).unwrap()),
        [10., 20., 1440., 900.]
    );
    for bad in ["", "1,2,3", "a,b,c,d", "0,0,0,900", "1,2,3,4,5"] {
        assert!(initial_bounds(None, Some(bad)).is_err(), "{bad:?}");
    }
}
