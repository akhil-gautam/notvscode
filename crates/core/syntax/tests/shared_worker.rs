//! One shared parse worker (never two parses at once, visible and newest documents first, a
//! queued job replaced by an edit), big trees freed off the UI thread, and the tree budget.
use nv_syntax::{
    Language, LanguageRegistry, SyntaxState, TREE_BYTES_PER_TEXT_BYTE, advance_visibility_epoch,
    allocate_frame_clock, last_tree_drop_thread, parse_jobs_running, parse_peak_concurrency,
    parses_executed, release_frame_clock, reset_parse_peak, set_tree_budget,
    trees_dropped_off_thread,
};
use nv_text::{Buffer, Rope, SelRange, Selections, UndoGroup};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// The worker, the counters and the budget are global: the tests of this file take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn rust() -> Arc<Language> {
    LanguageRegistry::builtin().by_id("rust").unwrap()
}

/// About `kib` KiB of Rust.
fn text(kib: usize) -> String {
    "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n"
        .repeat(kib * 1024 / 71)
}

/// Every parse of this state is a job.
fn job_state(rope: &Rope) -> SyntaxState {
    SyntaxState::with_sync_limit(rust(), rope, 0, Duration::ZERO)
}

/// Resets the budget when a test ends, however it ends.
struct Budget(usize);
impl Drop for Budget {
    fn drop(&mut self) {
        set_tree_budget(self.0);
    }
}

#[test]
fn restoring_many_big_documents_never_parses_two_at_once() {
    let _turn = turn();
    reset_parse_peak();
    let rope = Rope::from_str(&text(300));
    let mut states: Vec<SyntaxState> = (0..8).map(|_| job_state(&rope)).collect();
    for s in &mut states {
        assert!(s.wait_idle(Duration::from_secs(60)));
        assert!(s.tree().is_some());
    }
    assert_eq!(parse_peak_concurrency(), 1, "one shared worker");
}

#[test]
fn the_visible_document_parses_first_then_the_newest() {
    let _turn = turn();
    let rope = Rope::from_str(&text(400));
    // The worker is busy while the three jobs queue up.
    let _busy = SyntaxState::with_sync_limit(rust(), &rope, 0, Duration::from_millis(400));
    // The visible one is the oldest: only being visible puts it first.
    let mut visible = job_state(&rope);
    visible.mark_painted(0);
    let mut oldest_hidden = job_state(&rope);
    let mut newest_hidden = job_state(&rope);
    let mut order: Vec<&str> = Vec::new();
    let end = Instant::now() + Duration::from_secs(60);
    while order.len() < 3 {
        assert!(Instant::now() < end, "the parses did not finish");
        for (name, s) in [
            ("oldest", &mut oldest_hidden),
            ("newest", &mut newest_hidden),
            ("visible", &mut visible),
        ] {
            s.poll();
            if !s.is_parsing() && !order.contains(&name) {
                order.push(name);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(order, ["visible", "newest", "oldest"]);
}

#[test]
fn an_edit_replaces_a_job_that_has_not_started() {
    let _turn = turn();
    let mut buffer = Buffer::new(&text(300));
    let executed = parses_executed();
    let _busy = SyntaxState::with_sync_limit(rust(), buffer.rope(), 0, Duration::from_millis(400));
    // Hold the worker on the busy state's job (its delay) before the second job is queued, so
    // the worker cannot pick the second one first.
    let end = Instant::now() + Duration::from_secs(10);
    while parses_executed() == executed {
        assert!(
            Instant::now() < end,
            "the worker did not take the first job"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut s = job_state(buffer.rope());
    for _ in 0..3 {
        let sel = Selections::single(SelRange::cursor(0));
        buffer.edit(&[(0..0, "x")], &sel, UndoGroup::Break).unwrap();
        for c in buffer.take_changes() {
            s.edit(&c.changes, &c.text_after);
        }
        s.poll();
    }
    assert!(s.wait_idle(Duration::from_secs(60)));
    assert_eq!(s.rope().to_string(), buffer.rope().to_string());
    assert!(s.tree().is_some());
    // The busy state's parse, and one parse of the newest text: the queued jobs that the
    // edits outdated never ran.
    assert_eq!(parses_executed() - executed, 2);
}

fn wait_for_drop(before: usize) {
    let end = Instant::now() + Duration::from_secs(10);
    while trees_dropped_off_thread() <= before {
        assert!(Instant::now() < end, "the tree was not freed");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_big_tree_is_freed_off_the_ui_thread() {
    let _turn = turn();
    let rope = Rope::from_str(&text(300));
    let mut s = SyntaxState::new(rust(), &rope);
    assert!(s.wait_idle(Duration::from_secs(60)));
    assert!(s.tree().is_some());
    let before = trees_dropped_off_thread();
    // Closing the document.
    drop(s);
    wait_for_drop(before);
    let freed_on = last_tree_drop_thread().expect("a drop thread freed it");
    assert_ne!(freed_on, std::thread::current().id());
}

#[test]
fn a_tree_a_discontinuity_leaves_behind_is_freed_off_the_ui_thread() {
    let _turn = turn();
    let rope = Rope::from_str(&text(300));
    let mut s = SyntaxState::new(rust(), &rope);
    assert!(s.wait_idle(Duration::from_secs(60)));
    assert!(s.tree().is_some());
    // Changes made to some other text: the state cannot follow them.
    let mut other = Buffer::new("tiny");
    let sel = Selections::single(SelRange::cursor(0));
    other.edit(&[(0..0, "x")], &sel, UndoGroup::Break).unwrap();
    let before = trees_dropped_off_thread();
    for c in other.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    wait_for_drop(before);
    assert_ne!(last_tree_drop_thread(), Some(std::thread::current().id()));
}

/// 100 KiB parses in place and holds an estimated 3.2 MB.
fn tree_state() -> SyntaxState {
    SyntaxState::new(rust(), &Rope::from_str(&text(100)))
}

fn per_tree() -> usize {
    text(100).len() * TREE_BYTES_PER_TEXT_BYTE
}

#[test]
fn over_budget_the_least_recently_shown_documents_lose_their_trees() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(per_tree() * 5 / 2));
    let mut states: Vec<SyntaxState> = (0..4).map(|_| tree_state()).collect();
    for s in &mut states {
        s.poll();
    }
    let evicted: Vec<bool> = states.iter().map(|s| s.is_evicted()).collect();
    assert_eq!(
        evicted,
        [true, true, false, false],
        "oldest first, down to the budget"
    );
    assert_eq!(states[0].tree_bytes(), 0);
    assert!(states[3].tree_bytes() > 0);
    // Showing the oldest again keeps it, and the next oldest hidden one pays.
    assert!(states[0].mark_painted(0));
    assert!(states[0].tree().is_some());
    assert!(!states[0].is_evicted());
    for s in &mut states {
        s.poll();
    }
    assert!(!states[0].is_evicted());
    assert!(states[2].is_evicted(), "the oldest hidden one with a tree");
    assert!(!states[3].is_evicted());
}

#[test]
fn a_visible_document_is_never_evicted() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(0));
    let mut visible = tree_state();
    visible.mark_painted(0);
    let mut hidden: Vec<SyntaxState> = (0..3).map(|_| tree_state()).collect();
    for s in hidden.iter_mut() {
        s.poll();
    }
    visible.poll();
    // The last one made installed its tree last and keeps it; the others went.
    assert!(
        hidden[..2]
            .iter()
            .all(|s| s.is_evicted() && s.tree_bytes() == 0)
    );
    assert!(!hidden[2].is_evicted());
    assert!(!visible.is_evicted());
    assert!(visible.tree().is_some());
    assert!(visible.tree_bytes() > 0);
    assert!(!visible.highlights(0..200).is_empty());
}

#[test]
fn a_state_installing_a_tree_is_never_evicted_and_does_not_loop() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(0));
    // Over budget with every state hidden: a tree asked for stays, and one parse serves it.
    let rope = Rope::from_str(&text(300));
    let mut s = job_state(&rope);
    assert!(s.wait_idle(Duration::from_secs(60)));
    assert!(
        !s.is_evicted(),
        "the state that installed the tree keeps it"
    );
    assert!(s.tree_bytes() > 0);
    assert!(s.evict_now());
    let started = s.parses_started();
    for _ in 0..20 {
        s.tree();
        s.wait_idle(Duration::from_secs(60));
    }
    assert!(!s.is_evicted());
    assert!(s.tree().is_some());
    assert_eq!(s.parses_started() - started, 1, "one re-parse, not a loop");
}

/// A window's frame clock, given back when the test ends.
struct Clock(u8);
impl Clock {
    fn new() -> Self {
        Clock(allocate_frame_clock().expect("a free clock"))
    }
}
impl Drop for Clock {
    fn drop(&mut self) {
        release_frame_clock(self.0);
    }
}

#[test]
fn a_document_painted_this_frame_or_the_last_is_not_evicted() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(per_tree() * 3 / 2));
    let window = Clock::new();
    let mut painted = tree_state();
    painted.mark_painted(window.0);
    // This frame and the next: protected.
    advance_visibility_epoch(window.0);
    let mut other = tree_state();
    other.poll();
    painted.poll();
    assert!(!painted.is_evicted(), "painted in the previous frame");
    assert!(other.tree_bytes() > 0, "the installer");
    // Two frames on, nothing painted it: the next install pays with it.
    advance_visibility_epoch(window.0);
    let mut third = tree_state();
    third.poll();
    painted.poll();
    assert!(painted.is_evicted(), "hidden for two frames");
    assert!(!third.is_evicted());
}

#[test]
fn one_windows_frames_never_age_another_windows_documents() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(per_tree() * 3 / 2));
    let (a, b) = (Clock::new(), Clock::new());
    assert_ne!(a.0, b.0);
    let mut on_a = tree_state();
    on_a.mark_painted(a.0);
    let mut on_b = tree_state();
    on_b.mark_painted(b.0);
    // Window A draws and installs trees over budget, many times; B is idle.
    for _ in 0..10 {
        advance_visibility_epoch(a.0);
        on_a.mark_painted(a.0);
        let mut installed = tree_state();
        installed.poll();
        on_a.poll();
        on_b.poll();
    }
    assert!(!on_b.is_evicted(), "B's document is still on B's screen");
    assert!(on_b.tree_bytes() > 0);
    assert!(!on_a.is_evicted(), "A repainted it every frame");
    // B's own frames age it like any other.
    advance_visibility_epoch(b.0);
    advance_visibility_epoch(b.0);
    let mut installed = tree_state();
    installed.poll();
    on_b.poll();
    assert!(on_b.is_evicted());
}

#[test]
fn hidden_documents_are_evicted_in_paint_order_whatever_window_they_were_painted_in() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(per_tree() * 5 / 2));
    let (a, b) = (Clock::new(), Clock::new());
    // Window A has drawn many frames, window B few: their counts say nothing about which
    // document was painted last.
    for _ in 0..50 {
        advance_visibility_epoch(a.0);
    }
    let mut on_a = tree_state();
    on_a.mark_painted(a.0);
    let mut on_b = tree_state();
    on_b.mark_painted(b.0);
    for _ in 0..3 {
        advance_visibility_epoch(a.0);
        advance_visibility_epoch(b.0);
    }
    // Three trees in a budget of two and a half: the one painted longest ago goes.
    let mut third = tree_state();
    third.poll();
    on_a.poll();
    on_b.poll();
    assert!(on_a.is_evicted(), "painted first, so evicted first");
    assert!(
        !on_b.is_evicted(),
        "painted later, in the window with fewer frames"
    );
}

#[test]
fn a_cancelled_jobs_finished_tree_is_freed_off_the_ui_thread() {
    let _turn = turn();
    let s = job_state(&Rope::from_str(&text(300)));
    // The parse finishes; nobody polls; the owner goes away.
    let end = Instant::now() + Duration::from_secs(60);
    while parse_jobs_running() > 0 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(2));
    }
    let before = trees_dropped_off_thread();
    drop(s);
    wait_for_drop(before);
    assert_ne!(last_tree_drop_thread(), Some(std::thread::current().id()));
}

#[test]
fn the_budget_belongs_to_the_thread_that_owns_the_states() {
    let _turn = turn();
    let _restore = Budget(set_tree_budget(per_tree() * 5 / 2));
    let other = std::thread::spawn(|| {
        // Another thread's budget of zero evicts nothing here.
        set_tree_budget(0);
        let mut s = tree_state();
        s.poll();
        s.tree_bytes()
    });
    let mut states: Vec<SyntaxState> = (0..2).map(|_| tree_state()).collect();
    for s in &mut states {
        s.poll();
    }
    assert!(states.iter().all(|s| !s.is_evicted()));
    assert!(other.join().unwrap() > 0);
}
