use gpui::{
    Context, Hsla, Modifiers, Render, TestAppContext, VisualTestContext, Window, div, point,
    prelude::*, px, rgb,
};
use nv_widgets::sash::{SASH_HOVER_DELAY_MS, SashAxis, SashStyle, sash};
use std::{cell::Cell, rc::Rc, time::Duration};

#[derive(Clone)]
struct OtherDrag;

struct Host {
    resets: Rc<Cell<u32>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resets = self.resets.clone();
        let strip = sash(
            "edge",
            SashAxis::Vertical,
            SashStyle {
                hover: Hsla::from(rgb(0xff0000)),
                hover_size: 4.0,
                hover_delay: Duration::from_millis(SASH_HOVER_DELAY_MS),
            },
            move |_, _| resets.set(resets.get() + 1),
            window,
            cx,
        );
        div()
            .size_full()
            .relative()
            // Something else to drag, for the test that a finished sash drag leaves no trace.
            .child(
                div()
                    .id("other")
                    .absolute()
                    .left(px(300.))
                    .top(px(300.))
                    .w(px(50.))
                    .h(px(50.))
                    .on_drag(OtherDrag, |_, _, _, cx| cx.new(|_| gpui::Empty)),
            )
            .child(
                strip
                    .debug_selector(|| "edge".into())
                    .absolute()
                    .left(px(100.))
                    .top_0()
                    .bottom_0()
                    .w(px(4.)),
            )
    }
}

fn setup(cx: &mut TestAppContext) -> (VisualTestContext, Rc<Cell<u32>>) {
    let resets = Rc::new(Cell::new(0));
    let r = resets.clone();
    let window = cx.add_window(move |_, _| Host { resets: r });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    (vcx, resets)
}

fn hover_painted(vcx: &mut VisualTestContext) -> bool {
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.debug_bounds("sash-hover-edge").is_some()
}

#[gpui::test]
fn the_hover_border_appears_after_300ms_and_not_before(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx);
    vcx.simulate_mouse_move(point(px(102.), px(40.)), None, Modifiers::none());
    vcx.run_until_parked();
    assert!(!hover_painted(&mut vcx), "not at once");
    vcx.executor().advance_clock(Duration::from_millis(299));
    vcx.run_until_parked();
    assert!(!hover_painted(&mut vcx), "not at 299ms");
    vcx.executor().advance_clock(Duration::from_millis(1));
    vcx.run_until_parked();
    assert!(hover_painted(&mut vcx), "at 300ms");
    // Leaving takes it away.
    vcx.simulate_mouse_move(point(px(300.), px(40.)), None, Modifiers::none());
    vcx.run_until_parked();
    assert!(!hover_painted(&mut vcx));
}

#[gpui::test]
fn leaving_before_the_delay_shows_nothing(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx);
    vcx.simulate_mouse_move(point(px(102.), px(40.)), None, Modifiers::none());
    vcx.executor().advance_clock(Duration::from_millis(200));
    vcx.simulate_mouse_move(point(px(300.), px(40.)), None, Modifiers::none());
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert!(!hover_painted(&mut vcx));
}

fn click(vcx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, count: usize) {
    vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: gpui::MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
    vcx.simulate_event(gpui::MouseUpEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: gpui::MouseButton::Left,
        click_count: count,
    });
}

#[gpui::test]
fn a_double_click_runs_on_reset(cx: &mut TestAppContext) {
    let (mut vcx, resets) = setup(cx);
    let at = point(px(102.), px(40.));
    click(&mut vcx, at, 1);
    assert_eq!(resets.get(), 0, "one click is not a reset");
    click(&mut vcx, at, 2);
    vcx.run_until_parked();
    assert_eq!(resets.get(), 1, "two clicks are");
}

#[gpui::test]
fn a_finished_drag_does_not_light_the_sash_in_a_later_drag(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx);
    // Drag the sash and let go away from it.
    vcx.simulate_mouse_down(
        point(px(102.), px(40.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        point(px(200.), px(40.)),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        point(px(220.), px(40.)),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    assert!(hover_painted(&mut vcx), "lit while it is dragged");
    vcx.simulate_mouse_up(
        point(px(220.), px(40.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(!hover_painted(&mut vcx), "dark when the drag ends");
    // Another thing is dragged: the sash stays dark.
    vcx.simulate_mouse_down(
        point(px(310.), px(310.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        point(px(330.), px(330.)),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        point(px(340.), px(340.)),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    assert!(
        !hover_painted(&mut vcx),
        "an unrelated drag does not light it"
    );
}

#[gpui::test]
fn a_hover_delay_that_finds_the_app_busy_shows_the_border_right_after(cx: &mut TestAppContext) {
    let (mut vcx, _) = setup(cx);
    vcx.simulate_mouse_move(point(px(102.), px(40.)), None, Modifiers::none());
    vcx.run_until_parked();
    // The delay ends inside an update of the app, as in an AppKit nested run loop.
    vcx.update(|_, cx| {
        cx.background_executor()
            .advance_clock(Duration::from_millis(SASH_HOVER_DELAY_MS));
        cx.background_executor().run_until_parked();
    });
    vcx.executor().advance_clock(Duration::from_millis(50));
    vcx.run_until_parked();
    assert!(hover_painted(&mut vcx), "shown once the app was free");
}
