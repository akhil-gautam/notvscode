//! A snippet that mirrors a large placeholder many times is refused before the copies are
//! made, not after: the peak memory of parsing it stays small. Own test binary, so the
//! counting allocator sees nothing else.
// `insert_snippet` takes one range per cursor: `&[0..0]` is one cursor.
#![allow(clippy::single_range_in_vec_init)]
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

/// Parses `value` and returns the peak extra memory in bytes.
fn peak_of(value: &str) -> (usize, Snippet, std::time::Duration) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let start = std::time::Instant::now();
    let s = Snippet::parse(value, true);
    let took = start.elapsed();
    (PEAK.load(Ordering::Relaxed) - before, s, took)
}

/// A variable's name is copied with the default that holds it.
#[test]
fn mirrors_of_a_default_holding_a_long_variable_name_are_refused_before_they_are_copied() {
    let value = format!("${{1:${}}}{}", "A".repeat(500_000), "$1".repeat(4000));
    let (peak, _, _) = peak_of(&value);
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
}

/// A transform's format is copied with the placeholder or variable that holds it.
#[test]
fn mirrors_of_a_default_holding_a_big_transform_are_refused_before_they_are_copied() {
    let big = "b".repeat(500_000);
    for value in [
        format!("${{1:${{2/(a)/{big}/}}}}{}", "$1".repeat(4000)),
        format!("${{1:${{TM_X/(a)/{big}/}}}}{}", "$1".repeat(4000)),
    ] {
        let (peak, _, _) = peak_of(&value);
        assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
    }
}

/// The defaults collected for mirroring are copies too: nested to the depth limit, they
/// would be as many copies of the input as there are levels.
#[test]
fn collecting_defaults_of_a_deeply_nested_snippet_is_bounded() {
    let depth = 90;
    let mut value = "a".repeat(900_000);
    for i in (1..=depth).rev() {
        value = format!("${{{i}:{value}}}");
    }
    assert!(value.len() < nv_editor::snippet::MAX_TEXT_BYTES);
    let (peak, s, _) = peak_of(&value);
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
    assert!(s.text().len() <= nv_editor::snippet::MAX_TEXT_BYTES);
}

/// A pattern is refused for its length before the regex crate parses it: one `\w` is a
/// class of kilobytes in its syntax tree.
#[test]
fn a_huge_pattern_is_refused_before_it_is_parsed() {
    let value = format!("${{1/{}/x/}}", r"\w".repeat(500_000));
    let (peak, s, took) = peak_of(&value);
    assert!(s.text() == value, "plain text");
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}

/// Running a transform appends its format once per match: matches x format length. Leaving
/// the placeholder is refused, and the text stays, when the result would not fit.
#[test]
fn a_transform_that_would_grow_past_the_cap_is_refused_when_the_placeholder_is_left() {
    use nv_editor::testing::{editor, exec};
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let a = "a".repeat(4096);
    // 4,096 matches x 900 KB of format: 3.7 GB if it ran.
    let template = format!("${{1:{a}}}${{1/(?s)./{}/g}}$0", "b".repeat(900_000));
    let mut ed = editor("|");
    ed.insert_snippet(&template, &[0..0], &|_| None).unwrap();
    let before = ed.rope().to_string();
    let live = LIVE.load(Ordering::Relaxed);
    PEAK.store(live, Ordering::Relaxed);
    exec(&mut ed, "jumpToNextSnippetPlaceholder");
    let peak = PEAK.load(Ordering::Relaxed) - live;
    assert!(ed.rope().to_string() == before, "the text stays as it was");
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
}

/// Every variable node keeps its own copy of the resolved value; the copies are counted.
#[test]
fn resolved_variable_values_are_charged_like_any_other_text() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Snippet::parse(&"$TM_SELECTED_TEXT".repeat(5000), true);
    let selected = "s".repeat(100_000);
    let live = LIVE.load(Ordering::Relaxed);
    PEAK.store(live, Ordering::Relaxed);
    s.resolve_variables(&|name| (name == "TM_SELECTED_TEXT").then(|| selected.clone()));
    let peak = PEAK.load(Ordering::Relaxed) - live;
    assert!(
        s.text().len() <= nv_editor::snippet::MAX_TEXT_BYTES,
        "{}",
        s.text().len()
    );
    assert!(peak < 32 * 1024 * 1024, "peak {peak} bytes");
}
