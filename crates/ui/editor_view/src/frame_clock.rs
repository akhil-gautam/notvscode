//! One visibility frame clock per window (see `nv_syntax::advance_visibility_epoch`): the
//! workbench advances its window's clock once per frame, and each editor view stamps its
//! document's syntax with the clock of the window it paints in. Windows never age each
//! other's documents, and an idle window's documents stay visible.
use gpui::{App, Window, WindowId};
use std::cell::RefCell;

thread_local! {
    /// The clock slot of each open window of this thread (a handful: a linear scan).
    static SLOTS: RefCell<Vec<(WindowId, u8)>> = const { RefCell::new(Vec::new()) };
}

/// The clock slot of `window`, taking one the first time. Slots of windows that have been
/// closed are given back first. Slot 0 (never advanced) when all clocks are taken.
pub fn frame_slot(window: &Window, cx: &App) -> u8 {
    let id = window.window_handle().window_id();
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        if let Some((_, slot)) = slots.iter().find(|(w, _)| *w == id) {
            return *slot;
        }
        let open: Vec<WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
        slots.retain(|(w, slot)| {
            let alive = open.contains(w);
            if !alive {
                nv_syntax::release_frame_clock(*slot);
            }
            alive
        });
        let slot = nv_syntax::allocate_frame_clock().unwrap_or(0);
        slots.push((id, slot));
        slot
    })
}

/// One frame of `window` passed: call it once per frame from the window's root view.
pub fn advance_frame(window: &Window, cx: &App) {
    nv_syntax::advance_visibility_epoch(frame_slot(window, cx));
}
