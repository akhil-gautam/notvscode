use gpui::{AnyWindowHandle, Context, Render, TestAppContext, Window, div, prelude::*};
use nv_widgets::busy::{self, Unavailable};
use std::{cell::RefCell, rc::Rc, time::Duration};

struct Counter(usize);

impl Render for Counter {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Runs a task that bumps the counter with `try_update` and reports how it went.
fn bump(
    window: gpui::WindowHandle<Counter>,
    cx: &mut TestAppContext,
) -> Rc<RefCell<Option<Result<usize, Unavailable>>>> {
    let out = Rc::new(RefCell::new(None));
    let entity = window.root(cx).unwrap().downgrade();
    let any: AnyWindowHandle = window.into();
    let sink = out.clone();
    cx.spawn(async move |mut cx| {
        let result = busy::try_update(any, &entity, &mut cx, |counter, _| {
            counter.0 += 1;
            counter.0
        });
        *sink.borrow_mut() = Some(result);
    })
    .detach();
    out
}

#[gpui::test]
fn an_update_from_a_task_runs_when_the_app_is_free(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Counter(0));
    let out = bump(window, cx);
    cx.run_until_parked();
    assert_eq!(*out.borrow(), Some(Ok(1)));
}

#[gpui::test]
fn an_update_from_a_task_reports_a_busy_app_instead_of_panicking(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Counter(0));
    let out = bump(window, cx);
    // The task runs while the app is borrowed, as in an AppKit nested run loop.
    cx.update(|cx| cx.background_executor().run_until_parked());
    assert_eq!(*out.borrow(), Some(Err(Unavailable::Busy)));
    assert_eq!(window.update(cx, |c, _, _| c.0).unwrap(), 0);
}

#[gpui::test]
fn an_update_for_a_closed_window_reports_it_gone(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Counter(0));
    let out = bump(window, cx);
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*out.borrow(), Some(Err(Unavailable::Gone)));
}

#[gpui::test]
fn a_waiting_update_runs_once_the_app_is_free(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Counter(0));
    let entity = window.root(cx).unwrap().downgrade();
    let any: AnyWindowHandle = window.into();
    cx.spawn(async move |mut cx| {
        busy::update_when_free(any, &entity, &mut cx, |counter, _| counter.0 += 1).await;
    })
    .detach();
    cx.update(|cx| cx.background_executor().run_until_parked());
    assert_eq!(
        window.update(cx, |c, _, _| c.0).unwrap(),
        0,
        "busy: not yet"
    );
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    assert_eq!(
        window.update(cx, |c, _, _| c.0).unwrap(),
        1,
        "ran exactly once"
    );
}

#[gpui::test]
fn an_app_update_runs_at_once_when_the_app_is_free(cx: &mut TestAppContext) {
    let ran = Rc::new(RefCell::new(0));
    let sink = ran.clone();
    cx.spawn(async move |mut cx| {
        busy::update_app_when_free(&mut cx, |_| *sink.borrow_mut() += 1).await;
    })
    .detach();
    cx.run_until_parked();
    assert_eq!(*ran.borrow(), 1);
}

#[gpui::test]
fn an_app_update_that_finds_the_app_busy_runs_once_it_is_free(cx: &mut TestAppContext) {
    // With a window open, and with none: a nested run loop needs a window, but the update
    // must not rely on one.
    for with_window in [true, false] {
        let window = with_window.then(|| cx.add_window(|_, _| Counter(0)));
        let ran = Rc::new(RefCell::new(0));
        let sink = ran.clone();
        cx.spawn(async move |mut cx| {
            busy::update_app_when_free(&mut cx, |_| *sink.borrow_mut() += 1).await;
        })
        .detach();
        cx.update(|cx| cx.background_executor().run_until_parked());
        assert_eq!(*ran.borrow(), 0, "busy: not yet (window: {with_window})");
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
        assert_eq!(*ran.borrow(), 1, "ran exactly once (window: {with_window})");
        if let Some(window) = window {
            window
                .update(cx, |_, window, _| window.remove_window())
                .unwrap();
            cx.run_until_parked();
        }
    }
}
