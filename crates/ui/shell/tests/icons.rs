//! Codicons in the workbench: the activity bar's view containers and the tabs' close buttons.
mod support;

use gpui::TestAppContext;
use support::setup;

#[gpui::test]
fn the_activity_bar_shows_the_view_containers_top_to_bottom(cx: &mut TestAppContext) {
    let h = setup(cx);
    let top = [
        "activity-files",
        "activity-search",
        "activity-source-control",
        "activity-debug-alt",
        "activity-extensions",
        "activity-agent",
    ];
    let ys: Vec<f32> = top
        .iter()
        .map(|s| f32::from(h.bounds(cx, s).unwrap_or_else(|| panic!("{s}")).origin.y))
        .collect();
    // VS Code's order (Extensions fifth), Agents after it; rows 44pt apart.
    assert!(ys.windows(2).all(|w| w[1] - w[0] == 44.), "{ys:?}");
    let account = h.bounds(cx, "activity-account").unwrap();
    let gear = h.bounds(cx, "activity-settings-gear").unwrap();
    assert!(f32::from(account.origin.y) > ys[5] + 44.);
    assert_eq!((gear.origin.y - account.origin.y).as_f32(), 44.);
    // The bottom rows end at the card's bottom edge.
    let bar = h.bounds(cx, "activity-bar").unwrap();
    assert_eq!(gear.bottom(), bar.bottom());
}

#[gpui::test]
fn a_tab_close_button_closes_that_tab(cx: &mut TestAppContext) {
    let h = setup(cx);
    for name in ["a.txt", "b.txt", "c.txt"] {
        let p = h.file(name, name);
        h.open(cx, &p);
    }
    // An inactive tab: it closes and the active tab stays.
    h.click(cx, "tab-close-0");
    assert_eq!(h.tabs(cx), 2);
    assert_eq!(h.title(cx), "c.txt");
    assert_eq!(h.text(cx), "c.txt");
    // The active tab: its left neighbour becomes active.
    h.click(cx, "tab-close-1");
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "b.txt");
}

#[gpui::test]
fn a_dirty_tab_close_button_asks_first(cx: &mut TestAppContext) {
    let h = setup(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(cx, &a);
    cx.simulate_input(h.any, "x");
    h.open(cx, &b);
    h.click(cx, "tab-close-0");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 2);
    h.click(cx, "tab-close-0");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert_eq!(h.tabs(cx), 1);
    assert_eq!(h.title(cx), "b.txt");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a");
}
