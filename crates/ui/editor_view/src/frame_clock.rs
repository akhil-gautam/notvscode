//! One visibility frame clock per window (see `nv_syntax::advance_visibility_epoch`): the
//! workbench advances its window's clock once per frame, and each editor view stamps its
//! document's syntax with the clock of the window it paints in. Windows never age each
//! other's documents, and an idle window's documents stay visible.
use gpui::{App, Window, WindowId};
use std::cell::RefCell;

/// The clock slot of each open window of this thread (a handful: a linear scan). A thread that
/// ends gives its slots back (a test thread holds a window for one test).
#[derive(Default)]
struct Slots {
    windows: Vec<(WindowId, u8)>,
    /// `App::on_window_closed` is hooked.
    watching: bool,
}

impl Drop for Slots {
    fn drop(&mut self) {
        for (_, slot) in &self.windows {
            nv_syntax::release_frame_clock(*slot);
        }
    }
}

thread_local! {
    static SLOTS: RefCell<Slots> = RefCell::new(Slots::default());
}

/// A closed window gives its clock back at once.
fn release_slot_of(id: WindowId) {
    SLOTS.with(|slots| {
        slots.borrow_mut().windows.retain(|(w, slot)| {
            let keep = *w != id;
            if !keep {
                nv_syntax::release_frame_clock(*slot);
            }
            keep
        })
    });
}

/// The clock slot of `window`, taking one the first time. A closed window gives its slot back
/// (and any the close was missed for are given back first). Slot 0 (the shared fallback clock)
/// when all clocks are taken.
pub fn frame_slot(window: &Window, cx: &App) -> u8 {
    let id = window.window_handle().window_id();
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        if let Some((_, slot)) = slots.windows.iter().find(|(w, _)| *w == id) {
            return *slot;
        }
        if !slots.watching {
            slots.watching = true;
            cx.on_window_closed(|_, id| release_slot_of(id)).detach();
        }
        let open: Vec<WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
        slots.windows.retain(|(w, slot)| {
            let alive = open.contains(w);
            if !alive {
                nv_syntax::release_frame_clock(*slot);
            }
            alive
        });
        let slot = nv_syntax::allocate_frame_clock().unwrap_or(0);
        slots.windows.push((id, slot));
        slot
    })
}

/// One frame of `window` passed: call it once per frame from the window's root view.
pub fn advance_frame(window: &Window, cx: &App) {
    nv_syntax::advance_visibility_epoch(frame_slot(window, cx));
}
