//! `FindTier::of` against the bundle's `_tryUpdateWidgetWidth`, at the exact boundaries:
//! with `i` the editor's width and `n` its minimap's, reduced is `447 + n >= i`, narrow
//! `378 + n >= i` and collapsed `328 + n >= i`.
use nv_editor_view::find_widget::FindTier;

fn tier(i: f32, n: f32) -> (bool, bool, bool) {
    let t = FindTier::of(i, n);
    (t.reduced, t.narrow, t.collapsed)
}

#[test]
fn each_tier_starts_at_its_exact_width_without_a_minimap() {
    // Wide enough for everything, then one pixel under each limit.
    assert_eq!(tier(448., 0.), (false, false, false));
    assert_eq!(tier(447., 0.), (true, false, false));
    assert_eq!(tier(379., 0.), (true, false, false));
    assert_eq!(tier(378., 0.), (true, true, false));
    assert_eq!(tier(329., 0.), (true, true, false));
    assert_eq!(tier(328., 0.), (true, true, true));
    assert_eq!(tier(100., 0.), (true, true, true));
}

#[test]
fn the_minimap_moves_every_boundary_by_its_width() {
    let n = 50.;
    assert_eq!(tier(448. + n, n), (false, false, false));
    assert_eq!(tier(447. + n, n), (true, false, false));
    assert_eq!(tier(379. + n, n), (true, false, false));
    assert_eq!(tier(378. + n, n), (true, true, false));
    assert_eq!(tier(329. + n, n), (true, true, false));
    assert_eq!(tier(328. + n, n), (true, true, true));
}

#[test]
fn the_width_follows_the_tier() {
    let width = |i: f32, n: f32| FindTier::of(i, n).width(i, n);
    // Collapsed and narrow cap the width; wider is `i - 43 - n` up to 419.
    assert_eq!(width(328., 0.), 170.);
    assert_eq!(width(378., 0.), 257.);
    assert_eq!(width(447., 0.), 447. - 43.);
    assert_eq!(width(448., 0.), 448. - 43.);
    assert_eq!(width(461., 0.), 418.);
    assert_eq!(width(462., 0.), 419.);
    assert_eq!(width(900., 0.), 419.);
    assert_eq!(width(447. + 50., 50.), 447. - 43.);
}
