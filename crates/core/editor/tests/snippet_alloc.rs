//! A snippet that mirrors a large placeholder many times is refused before the copies are
//! made, not after: the peak memory of parsing it stays small. Own test binary, so the
//! counting allocator sees nothing else.
use nv_editor::snippet::Snippet;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn mirrors_of_a_big_placeholder_are_refused_before_they_are_copied() {
    // 100 KB of default text, mirrored 5000 times: 500 MB if it were all expanded.
    let value = format!("${{1:{}}}{}", "a".repeat(100_000), "$1".repeat(5000));
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let s = Snippet::parse(&value, true);
    let peak = PEAK.load(Ordering::Relaxed) - before;
    // The snippet is plain text (the cap was hit), and never grew far past it.
    assert!(
        s.text().len() <= nv_editor::snippet::MAX_TEXT_BYTES,
        "{}",
        s.text().len()
    );
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
}
