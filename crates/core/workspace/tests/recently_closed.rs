//! The list behind Reopen Closed Editor: batches, the bound, forgetting.
use nv_workspace::recently_closed::{MAX_RECENTLY_CLOSED_EDITORS, RecentlyClosed};
use std::path::PathBuf;

fn p(name: &str) -> PathBuf {
    PathBuf::from(format!("/w/{name}"))
}

fn names(batch: &[nv_workspace::recently_closed::Closed]) -> Vec<String> {
    batch
        .iter()
        .map(|c| c.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn records_in_order_and_takes_the_last_batch_oldest_first() {
    let mut r = RecentlyClosed::default();
    r.record(p("a"), 0, false);
    r.record(p("b"), 1, false);
    r.end_batch();
    r.record(p("c"), 2, false);
    assert_eq!(names(&r.take_last_batch()), ["c"]);
    assert_eq!(names(&r.take_last_batch()), ["a", "b"]);
    assert!(r.take_last_batch().is_empty());
}

#[test]
fn the_same_path_closed_again_moves_to_the_newest_entry() {
    let mut r = RecentlyClosed::default();
    r.record(p("a"), 0, false);
    r.end_batch();
    r.record(p("b"), 0, false);
    r.end_batch();
    r.record(p("a"), 3, true);
    assert_eq!(r.len(), 2);
    let last = r.take_last_batch();
    assert_eq!(names(&last), ["a"]);
    assert_eq!((last[0].index, last[0].sticky), (3, true));
    assert_eq!(names(&r.take_last_batch()), ["b"]);
}

#[test]
fn at_most_twenty_entries_are_kept_and_the_oldest_goes() {
    let mut r = RecentlyClosed::default();
    for n in 1..=25 {
        r.record(p(&n.to_string()), 0, false);
        r.end_batch();
    }
    assert_eq!(r.len(), MAX_RECENTLY_CLOSED_EDITORS);
    assert_eq!(names(&r.take_last_batch()), ["25"]);
    let mut count = 1;
    while !r.take_last_batch().is_empty() {
        count += 1;
    }
    assert_eq!(count, 20, "the oldest five are gone");
}

#[test]
fn forgetting_a_path_removes_it_from_every_batch() {
    let mut r = RecentlyClosed::default();
    r.record(p("a"), 0, false);
    r.record(p("b"), 1, false);
    r.end_batch();
    r.record(p("c"), 0, false);
    r.forget_path(&p("b"));
    r.forget_path(&p("c"));
    assert_eq!(names(&r.take_last_batch()), ["a"]);
    r.record(p("d/x"), 0, false);
    r.forget_path(&p("d"));
    assert!(!r.can_reopen(), "a folder takes the files under it");
}

#[test]
fn an_empty_list_takes_nothing_and_cannot_reopen() {
    let mut r = RecentlyClosed::default();
    assert!(!r.can_reopen());
    assert!(r.take_last_batch().is_empty());
    r.record(p("a"), 0, false);
    assert!(r.can_reopen());
}

#[test]
fn a_batch_stays_open_until_it_ends() {
    let mut r = RecentlyClosed::default();
    assert!(!r.batch_open());
    r.record(p("a"), 0, false);
    assert!(r.batch_open());
    r.end_batch();
    assert!(!r.batch_open());
}
