//! Updates from tasks and timers that survive a busy app. AppKit runs the main queue inside
//! nested run loops (an activation, a window animation) while gpui is updating the app, so
//! a task or timer can run while the app is borrowed. `WeakEntity::update` and
//! `AsyncApp::update` panic then ("RefCell already borrowed"); these report
//! [`Unavailable::Busy`] instead, and the `_when_free` forms try again a moment later.
use gpui::{AnyWindowHandle, App, AppContext, AsyncApp, Context, WeakEntity, Window};
use std::{cell::BorrowMutError, time::Duration};

/// How long work that found the app busy waits before trying again: about a frame. A timer,
/// not a frame callback, so it also runs for a window macOS is not presenting.
pub const BUSY_RETRY: Duration = Duration::from_millis(16);

thread_local! {
    static UPDATES_RUN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static BUSY_RETRIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many updates the `_when_free` helpers ran on this thread: every task or timer wakeup
/// that reached the app through them. For tests that bound idle and per-keystroke work.
#[doc(hidden)]
pub fn updates_run() -> u64 {
    UPDATES_RUN.with(|n| n.get())
}

/// How many times the `_when_free` helpers found the app busy and waited (a test counter).
#[doc(hidden)]
pub fn busy_retries() -> u64 {
    BUSY_RETRIES.with(|n| n.get())
}

fn count(cell: &'static std::thread::LocalKey<std::cell::Cell<u64>>) {
    cell.with(|n| n.set(n.get() + 1));
}

/// Why an update from a task did not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The app is being updated: try again later.
    Busy,
    /// The window is closed or the entity released: it never will.
    Gone,
}

/// Runs `update` in `window` now, if the app is free and the window open.
pub fn try_update_window<R>(
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
    update: impl FnOnce(&mut Window, &mut App) -> R,
) -> Result<R, Unavailable> {
    cx.update_window(window, |_, window, cx| update(window, cx))
        .map_err(|err| match err.is::<BorrowMutError>() {
            true => Unavailable::Busy,
            false => Unavailable::Gone,
        })
}

/// Updates `entity`, which lives in `window`, now, if the app is free and both still exist.
pub fn try_update<T: 'static, R>(
    window: AnyWindowHandle,
    entity: &WeakEntity<T>,
    cx: &mut AsyncApp,
    update: impl FnOnce(&mut T, &mut Context<T>) -> R,
) -> Result<R, Unavailable> {
    try_update_window(window, cx, |_, cx| entity.update(cx, update))?.map_err(|_| Unavailable::Gone)
}

/// [`try_update_window`] that waits out a busy app: tries every [`BUSY_RETRY`] until the
/// update runs (`Some`) or the window is gone (`None`).
pub async fn update_window_when_free<R>(
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
    update: impl FnOnce(&mut Window, &mut App) -> R,
) -> Option<R> {
    let mut update = Some(update);
    loop {
        let result = try_update_window(window, cx, |window, cx| {
            let update = update.take().expect("an update runs once");
            update(window, cx)
        });
        match result {
            Ok(result) => {
                count(&UPDATES_RUN);
                return Some(result);
            }
            Err(Unavailable::Gone) => return None,
            Err(Unavailable::Busy) => {
                count(&BUSY_RETRIES);
                cx.background_executor().timer(BUSY_RETRY).await
            }
        }
    }
}

/// Runs `update` on the app now, if the app is free (`Err(Busy)` otherwise). For a task with
/// no window of its own: `AsyncApp` has no fallible update, so this probes with
/// `update_window` on a window id no window ever has. That fails with `BorrowMutError` while
/// the app is borrowed and with "window not found" when it is free; then the update runs at
/// once, on this thread, before anything else can borrow the app.
///
/// Every other probe failure counts as free too, so the update runs as `AsyncApp::update`
/// would: a quitting app ("app is quitting") still runs it, as `AsyncApp::update` never
/// looks at `quitting`; a released app cannot get here (its executor no longer polls tasks).
pub fn try_update_app<R>(
    cx: &mut AsyncApp,
    update: impl FnOnce(&mut App) -> R,
) -> Result<R, Unavailable> {
    let nowhere: AnyWindowHandle = gpui::WindowHandle::<Nowhere>::new(u64::MAX.into()).into();
    match cx.update_window(nowhere, |_, _, _| ()) {
        Err(err) if err.is::<BorrowMutError>() => Err(Unavailable::Busy),
        // "window not found" (free), or "app is quitting" (run it, as `AsyncApp::update` does).
        _ => Ok(cx.update(update)),
    }
}

/// The root type of the window [`try_update_app`] probes with, which never exists.
struct Nowhere;

impl gpui::Render for Nowhere {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        gpui::Empty
    }
}

/// [`try_update_app`] that waits out a busy app: tries every [`BUSY_RETRY`] until the update
/// runs. For the tasks that have no window of their own (a later launch's open request, an
/// open-URL event, the login shell's report).
pub async fn update_app_when_free<R>(cx: &mut AsyncApp, update: impl FnOnce(&mut App) -> R) -> R {
    let mut update = Some(update);
    loop {
        let result = try_update_app(cx, |cx| {
            let update = update.take().expect("an update runs once");
            update(cx)
        });
        match result {
            Ok(result) => {
                count(&UPDATES_RUN);
                return result;
            }
            Err(_) => {
                count(&BUSY_RETRIES);
                cx.background_executor().timer(BUSY_RETRY).await
            }
        }
    }
}

/// [`try_update`] that waits out a busy app: tries every [`BUSY_RETRY`] until the update
/// runs (`Some`) or the window or entity is gone (`None`).
pub async fn update_when_free<T: 'static, R>(
    window: AnyWindowHandle,
    entity: &WeakEntity<T>,
    cx: &mut AsyncApp,
    update: impl FnOnce(&mut T, &mut Context<T>) -> R,
) -> Option<R> {
    update_window_when_free(window, cx, |_, cx| entity.update(cx, update).ok())
        .await
        .flatten()
}
