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
            Ok(result) => return Some(result),
            Err(Unavailable::Gone) => return None,
            Err(Unavailable::Busy) => cx.background_executor().timer(BUSY_RETRY).await,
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
