//! VS Code's scrollbar visibility (`AbstractScrollableElement` + `ScrollbarVisibilityController`)
//! as a headless state machine: when the sliders show, when they fade and how opaque they are.
use nv_editor_view::scrollbars::{FADE_OUT, HIDE_DELAY, REVEAL, ScrollbarVisibility, SliderState};
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A scrollable element whose vertical scrollbar is needed and horizontal one is not.
fn needed(t0: Instant) -> ScrollbarVisibility {
    let mut s = ScrollbarVisibility::default();
    s.set_needed(true, false, t0);
    s
}

#[test]
fn the_timings_are_vs_codes() {
    // `pVn=500` (`_scheduleHide`), `.visible{transition:opacity .1s linear}`,
    // `.invisible.fade{transition:opacity .8s linear}`.
    assert_eq!((HIDE_DELAY, REVEAL, FADE_OUT), (ms(500), ms(100), ms(800)));
}

#[test]
fn a_needed_scrollbar_starts_invisible() {
    let t0 = Instant::now();
    let s = needed(t0);
    assert!(!s.vertical().is_visible());
    assert_eq!(s.vertical().opacity(t0 + ms(1000)), 0.0);
    assert!(!s.animating(t0));
}

#[test]
fn the_pointer_over_the_editor_reveals_until_it_leaves() {
    let t0 = Instant::now();
    let mut s = needed(t0);
    s.mouse_over(t0);
    assert!(s.vertical().is_visible());
    assert_eq!(s.vertical().opacity(t0), 0.0);
    assert_eq!(
        s.vertical().opacity(t0 + ms(50)),
        0.5,
        "fades in over 100ms"
    );
    assert_eq!(s.vertical().opacity(t0 + ms(100)), 1.0);
    // No hide while the pointer stays, however long.
    assert_eq!(s.hide_deadline(), None);
    s.fire_hide_timer(t0 + ms(10_000));
    assert_eq!(s.vertical().opacity(t0 + ms(10_000)), 1.0);
    // Leaving hides at once, fading over 800ms.
    let t1 = t0 + ms(10_000);
    s.mouse_leave(t1);
    assert!(
        !s.vertical().is_visible(),
        "an invisible bar takes no clicks"
    );
    assert_eq!(s.vertical().opacity(t1 + ms(400)), 0.5);
    assert!(s.animating(t1 + ms(400)));
    assert_eq!(s.vertical().opacity(t1 + ms(800)), 0.0);
    assert!(!s.animating(t1 + ms(800)));
}

#[test]
fn a_scroll_reveals_then_hides_after_500ms() {
    let t0 = Instant::now();
    let mut s = needed(t0);
    s.scrolled(t0);
    assert!(s.vertical().is_visible());
    assert_eq!(s.hide_deadline(), Some(t0 + ms(500)));
    // Another scroll restarts the timer (`cancelAndSet`).
    s.scrolled(t0 + ms(300));
    assert_eq!(s.hide_deadline(), Some(t0 + ms(800)));
    s.fire_hide_timer(t0 + ms(800));
    assert_eq!(s.hide_deadline(), None);
    assert!(!s.vertical().is_visible());
    assert_eq!(s.vertical().opacity(t0 + ms(800)), 1.0);
    assert_eq!(s.vertical().opacity(t0 + ms(1200)), 0.5);
    assert_eq!(s.vertical().opacity(t0 + ms(1600)), 0.0);
}

#[test]
fn the_hide_timer_does_nothing_while_the_pointer_is_over_or_dragging() {
    let t0 = Instant::now();
    let mut s = needed(t0);
    s.scrolled(t0);
    s.mouse_over(t0 + ms(100));
    s.fire_hide_timer(t0 + ms(500));
    assert!(s.vertical().is_visible());
    s.drag_start(t0 + ms(600));
    s.mouse_leave(t0 + ms(700));
    assert!(s.vertical().is_visible(), "a slider drag keeps it shown");
    s.drag_end(t0 + ms(900));
    assert!(
        !s.vertical().is_visible(),
        "the drag ends outside: hide now"
    );
    assert_eq!(s.vertical().opacity(t0 + ms(1300)), 0.5);
}

#[test]
fn a_scrollbar_that_is_not_needed_hides_without_a_fade() {
    let t0 = Instant::now();
    let mut s = needed(t0);
    s.mouse_over(t0);
    assert!(!s.horizontal().is_visible(), "not needed: never shown");
    s.set_needed(false, false, t0 + ms(200));
    assert!(!s.vertical().is_visible());
    assert_eq!(
        s.vertical().opacity(t0 + ms(200)),
        0.0,
        "`_hide(!1)`: no fade"
    );
    // Needed again while the pointer is still over: shown again.
    s.set_needed(true, true, t0 + ms(300));
    assert!(s.vertical().is_visible() && s.horizontal().is_visible());
}

#[test]
fn a_reversed_fade_is_shortened_like_css_transitions() {
    // CSS Transitions "reversing shortening factor": revealing halfway through the 800ms
    // fade runs the 100ms transition back up for half its time.
    let t0 = Instant::now();
    let mut s = needed(t0);
    s.mouse_over(t0);
    s.mouse_leave(t0 + ms(100));
    let t1 = t0 + ms(500);
    assert_eq!(s.vertical().opacity(t1), 0.5);
    s.mouse_over(t1);
    assert_eq!(s.vertical().opacity(t1 + ms(25)), 0.75);
    assert_eq!(s.vertical().opacity(t1 + ms(50)), 1.0);
    // A fade that was not a reversal takes its full time from where it is.
    let t2 = t1 + ms(1000);
    s.mouse_leave(t2);
    assert_eq!(s.vertical().opacity(t2 + ms(400)), 0.5);
}

#[test]
fn the_slider_is_active_while_dragged_else_hovered() {
    // `.slider:hover` then `.slider.active` (later in the CSS, so it wins).
    assert_eq!(SliderState::new(false, false), SliderState::Normal);
    assert_eq!(SliderState::new(true, false), SliderState::Hovered);
    assert_eq!(SliderState::new(true, true), SliderState::Active);
    assert_eq!(SliderState::new(false, true), SliderState::Active);
}
