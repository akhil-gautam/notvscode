//! A snippet that mirrors a large placeholder many times is refused before the copies are
//! made, not after: the peak memory of parsing it stays small. Own test binary, so the
//! counting allocator sees nothing else.
use nv_editor::snippet::Snippet;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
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

/// The counters are global: one measuring test at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn mirrors_of_a_big_placeholder_are_refused_before_they_are_copied() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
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

/// The options of a choice are copied into every mirror too, and count as bytes.
#[test]
fn mirrors_of_a_big_choice_are_refused_before_they_are_copied() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // One 400 KB option, mirrored 2000 times: 800 MB if it were all copied.
    let value = format!("${{1|{}|}}{}", "a".repeat(400_000), "$1".repeat(2000));
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let s = Snippet::parse(&value, true);
    let peak = PEAK.load(Ordering::Relaxed) - before;
    assert!(
        s.text().len() <= nv_editor::snippet::MAX_TEXT_BYTES,
        "{}",
        s.text().len()
    );
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
}

/// Many short options cost their `String` headers, not only their text.
#[test]
fn mirrors_of_a_choice_of_many_tiny_options_are_refused_before_they_are_copied() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // 40,000 one-byte options (about 1 MB of headers), mirrored 3000 times.
    let options = vec!["a"; 40_000].join(",");
    let value = format!("${{1|{options}|}}{}", "$1".repeat(3000));
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let _ = Snippet::parse(&value, true);
    let peak = PEAK.load(Ordering::Relaxed) - before;
    assert!(peak < 64 * 1024 * 1024, "peak {peak} bytes");
}

/// A choice nested in a placeholder's default is copied with it, and counts too.
#[test]
fn mirrors_of_a_default_holding_a_big_choice_are_refused_before_they_are_copied() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // `${1:${1|...|}}`: the default of 1 is a placeholder with a 400 KB choice.
    let value = format!(
        "${{1:${{1|{}|}}}}{}",
        "a".repeat(400_000),
        "$1".repeat(2000)
    );
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let s = Snippet::parse(&value, true);
    let peak = PEAK.load(Ordering::Relaxed) - before;
    assert!(
        s.text().len() <= nv_editor::snippet::MAX_TEXT_BYTES,
        "{}",
        s.text().len()
    );
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
}
