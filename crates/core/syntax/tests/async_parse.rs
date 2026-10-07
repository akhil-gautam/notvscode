//! The background parse of a big text: an edit never waits for it, the stale tree keeps
//! highlighting, a burst of edits costs two jobs, and the result equals a synchronous parse.
use nv_syntax::{
    DisabledReason, Language, LanguageRegistry, MAX_PARSE_BYTES, SyntaxState, parse_jobs_running,
};
use nv_text::{Buffer, Rope, SelRange, Selections, UndoGroup};
use proptest::prelude::*;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// `parse_jobs_running` is global: the tests of this file take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn rust() -> Arc<Language> {
    LanguageRegistry::builtin().by_id("rust").unwrap()
}

/// About 4 KiB of Rust.
fn chunk() -> String {
    "fn f(a: u32) -> u32 { let x = [1, 2, 3]; if a > 2 { return a; } x[0] }\n".repeat(60)
}

/// `chunk` repeated to well over 100 KiB: a parse that checks its deadline.
fn source() -> String {
    chunk().repeat(30)
}

fn edit(b: &mut Buffer, s: &mut SyntaxState, range: std::ops::Range<usize>, text: &str) {
    let sel = Selections::single(SelRange::cursor(range.start));
    b.edit(&[(range, text)], &sel, UndoGroup::Break).unwrap();
    for c in b.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
}

/// Every parse of this state is a job, each after `delay`.
fn state(b: &Buffer, delay: Duration) -> SyntaxState {
    SyntaxState::with_sync_limit(rust(), b.rope(), 0, delay)
}

fn fresh(rope: &Rope) -> SyntaxState {
    SyntaxState::new(rust(), rope)
}

fn whole(rope: &Rope) -> std::ops::Range<usize> {
    0..rope.len_bytes()
}

#[test]
fn an_edit_in_a_big_file_never_waits_for_the_parse() {
    let _turn = turn();
    let mut b = Buffer::new(&source());
    let mut s = state(&b, Duration::ZERO);
    assert!(s.wait_idle(Duration::from_secs(10)));
    s.set_job_delay(Duration::from_secs(2));
    edit(&mut b, &mut s, 2..2, " ");
    let t = Instant::now();
    let spans = s.highlights(whole(b.rope()));
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert!(!spans.is_empty());
    assert!(s.is_parsing());
    assert!(s.is_stale());
    // Dropping the state does not block, and the job stops.
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_secs(1));
    let end = Instant::now() + Duration::from_secs(1);
    while parse_jobs_running() > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(parse_jobs_running(), 0);
}

#[test]
fn a_text_under_the_limit_parses_synchronously_as_before() {
    let _turn = turn();
    let rope = Rope::from_str(&chunk()[..2048]);
    let mut s = SyntaxState::new(rust(), &rope);
    assert!(s.tree().is_some());
    assert_eq!(s.parses_started(), 0);
    assert!(!s.is_parsing());
    assert!(!s.is_stale());
}

#[test]
fn the_first_parse_of_a_big_text_runs_in_the_background() {
    let _turn = turn();
    let b = Buffer::new(&source());
    let mut s = state(&b, Duration::from_millis(200));
    assert!(s.tree().is_none());
    assert!(s.highlights(0..100).is_empty());
    assert!(s.is_parsing());
    assert!(s.wait_idle(Duration::from_secs(10)));
    assert!(s.tree().is_some());
    assert_eq!(s.parses_started(), 1);
    assert_eq!(
        s.highlights(whole(b.rope())),
        fresh(b.rope()).highlights(whole(b.rope()))
    );
}

#[test]
fn highlights_use_the_stale_tree_while_the_new_one_parses() {
    let _turn = turn();
    let mut b = Buffer::new(&source());
    let mut s = state(&b, Duration::ZERO);
    assert!(s.wait_idle(Duration::from_secs(10)));
    let before = s.highlights(whole(b.rope()));
    s.set_job_delay(Duration::from_secs(2));
    edit(&mut b, &mut s, 2..2, " ");
    let len = b.rope().len_bytes();
    let after = s.highlights(0..len);
    assert!(s.is_parsing());
    assert!(!after.is_empty());
    assert!(after.iter().all(|(r, _)| r.end <= len));
    // Past the first line the spans are the old ones, one byte further on.
    let moved: Vec<_> = before
        .iter()
        .filter(|(r, _)| r.start >= 100)
        .map(|(r, id)| (r.start + 1..r.end + 1, *id))
        .take(40)
        .collect();
    assert_eq!(moved.len(), 40);
    for span in &moved {
        assert!(
            after.contains(span),
            "{span:?} is not in the stale highlights"
        );
    }
}

#[test]
fn a_burst_of_edits_costs_two_jobs() {
    let _turn = turn();
    let mut b = Buffer::new(&source());
    let mut s = state(&b, Duration::ZERO);
    assert!(s.wait_idle(Duration::from_secs(10)));
    assert_eq!(s.parses_started(), 1);
    s.set_job_delay(Duration::from_millis(150));
    for i in 0..10 {
        edit(&mut b, &mut s, 2 + i..2 + i, " ");
        // Painting between the edits asks for the tree every time.
        s.highlights(0..200);
    }
    assert!(s.wait_idle(Duration::from_secs(10)));
    // Initial, the one the first edit started, one catch-up for the other nine.
    assert_eq!(s.parses_started(), 3);
    assert!(!s.is_stale());
    assert_eq!(
        s.highlights(whole(b.rope())),
        fresh(b.rope()).highlights(whole(b.rope()))
    );
}

#[test]
fn a_result_is_replayed_over_the_edits_that_arrived_during_the_job() {
    let _turn = turn();
    let mut b = Buffer::new(&source());
    let mut s = state(&b, Duration::ZERO);
    assert!(s.wait_idle(Duration::from_secs(10)));
    s.set_job_delay(Duration::from_millis(100));
    for i in 0..4 {
        edit(&mut b, &mut s, 0..0, "// c\n");
        edit(&mut b, &mut s, 10 + i..10 + i, "_");
        s.tree();
    }
    assert!(s.wait_idle(Duration::from_secs(10)));
    let len = b.rope().len_bytes();
    let mut reference = fresh(b.rope());
    let tree = s.tree().unwrap();
    assert_eq!(tree.root_node().end_byte(), len);
    assert_eq!(
        tree.root_node().has_error(),
        reference.tree().unwrap().root_node().has_error()
    );
}

#[test]
fn a_discontinuous_edit_drops_the_running_jobs_result() {
    let _turn = turn();
    let b = Buffer::new(&source());
    let mut s = state(&b, Duration::ZERO);
    // The first job is done, its tree waiting to be polled.
    std::thread::sleep(Duration::from_millis(1500));
    s.set_job_delay(Duration::from_millis(400));
    // A change for other text: the tracked length does not match.
    let mut other = Buffer::new("fn z() {}\n");
    let sel = Selections::single(SelRange::cursor(0));
    other.edit(&[(0..0, "x")], &sel, UndoGroup::Break).unwrap();
    for c in other.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    assert!(s.tree().is_none(), "the old job's tree is not installed");
    assert!(s.wait_idle(Duration::from_secs(10)));
    assert!(s.tree().is_some());
}

#[test]
fn a_background_timeout_disables_syntax_like_a_sync_one() {
    let _turn = turn();
    let mut b = Buffer::new(&source());
    let mut s = state(&b, Duration::ZERO);
    assert!(s.wait_idle(Duration::from_secs(10)));
    // A discontinuity forces a parse from scratch, and no time to do it in.
    let mut other = Buffer::new(&source());
    s.set_async_parse_timeout(Duration::ZERO);
    let sel = Selections::single(SelRange::cursor(0));
    other.edit(&[(0..0, "x")], &sel, UndoGroup::Break).unwrap();
    for c in other.take_changes() {
        s.edit(&c.changes, &c.text_after);
    }
    assert!(s.wait_idle(Duration::from_secs(10)));
    assert_eq!(s.disabled(), Some(&DisabledReason::Timeout));
    assert!(s.tree().is_none());
    assert!(s.highlights(0..100).is_empty());
    // No retry without an edit; the next one retries (after one timeout the back-off is 1).
    s.set_async_parse_timeout(Duration::from_secs(10));
    assert!(s.tree().is_none());
    assert_eq!(s.parses_started(), 2);
    edit(&mut b, &mut s, 0..0, " ");
    // `b` is the other text: this edit is a discontinuity too, so the parse starts afresh.
    assert!(s.wait_idle(Duration::from_secs(10)));
    assert_eq!(s.disabled(), None);
    assert!(s.tree().is_some());
}

#[test]
fn a_text_over_the_cap_is_still_too_large() {
    let _turn = turn();
    let b = Buffer::new(&"a".repeat(MAX_PARSE_BYTES + 1));
    let mut s = state(&b, Duration::ZERO);
    assert_eq!(s.disabled(), Some(&DisabledReason::TooLarge));
    assert!(s.tree().is_none());
    assert_eq!(s.parses_started(), 0);
    assert!(!s.is_parsing());
}

const SEED: &str = "fn main() {\n    let s = \"é😀\";\n    if s.len() > 2 { return; }\n}\n";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn async_and_sync_highlights_agree_after_random_edits(
        steps in proptest::collection::vec((0usize..60, 0usize..5, "[a-z{}\"\\n é;]{0,4}"), 1..8)
    ) {
        let _turn = turn();
        let mut b = Buffer::new(SEED);
        let mut s = state(&b, Duration::ZERO);
        for (at, del, text) in steps {
            let len = b.rope().len_bytes();
            let start = b.rope().clip(at.min(len), nv_text::Bias::Right);
            let end = b.rope().clip((start + del).min(len), nv_text::Bias::Right);
            edit(&mut b, &mut s, start..end, &text);
            // Some edits are painted before the job is done, some are not.
            if at % 2 == 0 {
                s.highlights(0..len);
            }
        }
        prop_assert!(s.wait_idle(Duration::from_secs(10)));
        let want = fresh(b.rope()).highlights(whole(b.rope()));
        prop_assert_eq!(s.highlights(whole(b.rope())), want);
    }
}
