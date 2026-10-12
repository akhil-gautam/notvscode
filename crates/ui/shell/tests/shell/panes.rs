//! The pane container: ordering, collapsing, and how the height is shared.
use nv_shell::panes::{
    EXPLORER, FOLDERS, MIN_BODY, OUTLINE, PaneSpec, Panes, TIMELINE, register_explorer_panes,
};

fn explorer() -> Panes {
    let mut p = Panes::default();
    register_explorer_panes(&mut p);
    p
}

fn bodies(p: &Panes, total: f32) -> Vec<(&'static str, f32)> {
    p.layout(EXPLORER, total)
        .into_iter()
        .map(|b| (b.id, b.body))
        .collect()
}

#[test]
fn panes_keep_their_order_and_start_as_registered() {
    let p = explorer();
    let ids: Vec<_> = p.layout(EXPLORER, 500.).iter().map(|b| b.id).collect();
    assert_eq!(ids, [FOLDERS, OUTLINE, TIMELINE]);
    assert!(!p.is_collapsed(FOLDERS));
    assert!(p.is_collapsed(OUTLINE), "Outline starts collapsed");
    assert!(p.is_collapsed(TIMELINE), "Timeline starts collapsed");
}

#[test]
fn a_collapsed_pane_shows_only_its_header() {
    let p = explorer();
    let boxes = p.layout(EXPLORER, 500.);
    assert_eq!((boxes[1].header, boxes[1].body), (22., 0.));
    assert_eq!((boxes[2].header, boxes[2].body), (22., 0.));
    assert_eq!(boxes[0].body, 500. - 66.);
}

#[test]
fn the_height_is_shared_by_weight_with_a_floor() {
    let mut p = explorer();
    p.set_collapsed(OUTLINE, false);
    let total = 22. * 3. + 1300.;
    // Folders has no weight of its own (`weight||20`): 20 : 30 of 1300 (Timeline is folded).
    let b = bodies(&p, total);
    assert!(
        (b[0].1 - 520.).abs() < 0.01 && (b[1].1 - 780.).abs() < 0.01,
        "{b:?}"
    );
    // With both open: 20 : 30 : 30 of 1600.
    p.set_collapsed(TIMELINE, false);
    let b = bodies(&p, 22. * 3. + 1600.);
    assert!(
        (b[0].1 - 400.).abs() < 0.01
            && (b[1].1 - 600.).abs() < 0.01
            && (b[2].1 - 600.).abs() < 0.01,
        "{b:?}"
    );
    // A short container: every pane's share is under the minimum, so each takes it and the
    // last pane gives up what does not fit.
    let b = bodies(&p, 66. + 300.);
    assert_eq!((b[0].1, b[1].1), (MIN_BODY, MIN_BODY));
    assert_eq!(b[2].1, 300. - 2. * MIN_BODY);
}

#[test]
fn when_there_is_no_room_the_last_panes_shrink_to_nothing() {
    let mut p = explorer();
    p.set_collapsed(OUTLINE, false);
    let b = bodies(&p, 66. + 130.);
    assert!(b.iter().all(|(_, h)| *h >= 0.));
    assert!(
        (b.iter().map(|(_, h)| h).sum::<f32>() - 130.).abs() < 0.01,
        "{b:?}"
    );
    let b = bodies(&p, 10.);
    assert_eq!(b.iter().map(|(_, h)| *h).sum::<f32>(), 0.);
}

#[test]
fn a_size_the_user_set_wins_over_the_weights() {
    let mut p = explorer();
    p.set_collapsed(OUTLINE, false);
    p.set_size(OUTLINE, Some(200.));
    let b = bodies(&p, 66. + 800.);
    assert_eq!(b[1].1, 200.);
    assert_eq!(b[0].1, 600.);
    p.set_size(OUTLINE, Some(10.));
    assert_eq!(
        bodies(&p, 66. + 800.)[1].1,
        MIN_BODY,
        "never below the minimum"
    );
}

#[test]
fn a_hidden_pane_takes_no_room_and_toggling_flips_it() {
    let mut p = explorer();
    p.set_visible(OUTLINE, false);
    let ids: Vec<_> = p.layout(EXPLORER, 300.).iter().map(|b| b.id).collect();
    assert_eq!(ids, [FOLDERS, TIMELINE]);
    assert!(!p.is_visible(OUTLINE));
    p.set_visible(OUTLINE, true);
    p.toggle(OUTLINE);
    assert!(!p.is_collapsed(OUTLINE));
    p.toggle(OUTLINE);
    assert!(p.is_collapsed(OUTLINE));
}

#[test]
fn registering_twice_changes_nothing_and_order_decides() {
    let mut p = explorer();
    let spec = PaneSpec {
        id: "extra",
        title: "Extra",
        order: 0,
        weight: 10,
        collapsed_by_default: true,
        focus_command: "extra.focus",
    };
    p.register(EXPLORER, spec);
    p.register(EXPLORER, spec);
    let ids: Vec<_> = p.layout(EXPLORER, 500.).iter().map(|b| b.id).collect();
    assert_eq!(ids, ["extra", FOLDERS, OUTLINE, TIMELINE]);
}
