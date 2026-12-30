#[allow(dead_code)]
#[path = "../benches/support/mod.rs"]
mod support;

use nv_editor::MATCHES_LIMIT;
use nv_syntax::{MAX_PARSE_BYTES, SYNC_PARSE_MAX_BYTES};
use nv_text::{Buffer, Rope};

#[test]
fn insert_helpers_insert_requested_count() {
    let mut rope = Rope::new();
    let n = support::insert_chars(&mut rope, 1_000);
    assert_eq!(n, 1_000);
    assert_eq!(rope.len_bytes(), 1_000);
    let n_more = support::insert_chars(&mut rope, 500);
    assert_eq!(n_more, 500);
    assert_eq!(rope.len_bytes(), 1_500);

    let mut buf = Buffer::new("");
    let edited = support::insert_buffer_edits(&mut buf, 1_000);
    assert_eq!(edited, 1_000);
    assert_eq!(buf.rope().len_bytes(), 1_000);
}

#[test]
fn sync_syntax_fixture_under_sync_cap_and_highlights_real_work() {
    let target = 200_000;
    let text = support::rust_capped_text(target, 11);
    assert!(text.len() >= target);
    assert!(text.len() < SYNC_PARSE_MAX_BYTES, "{}", text.len());
    assert!(text.len() < MAX_PARSE_BYTES);
    let mut bench = support::setup_syntax_bench("rust", text, Some(false));
    assert!(bench.step() > 0);
}

#[test]
fn background_syntax_fixture_above_sync_cap_and_below_max_cap() {
    let target = 1_300_000;
    let text = support::rust_capped_text(target, 12);
    assert!(text.len() >= target);
    assert!(text.len() >= SYNC_PARSE_MAX_BYTES);
    assert!(text.len() < MAX_PARSE_BYTES);
    let mut bench = support::setup_syntax_bench("rust", text, Some(true));
    assert!(bench.step() > 0);
}

#[test]
fn wide_root_array_fixture_under_max_cap_and_highlights() {
    let mut items = 30_000usize;
    let text = loop {
        let text = nv_perf::fixture::wide_root_array(items as u64);
        if text.len() < MAX_PARSE_BYTES - 65536 || items == 1_000 {
            break text;
        }
        items = items * 9 / 10;
    };
    assert!(text.len() < MAX_PARSE_BYTES);
    let mut bench = support::setup_syntax_bench("json", text, None);
    assert!(bench.step() > 0);
}

#[test]
fn plan_setup_plans_exactly_100_rows() {
    let mut bench = support::setup_plan_bench(1_000);
    assert_eq!(bench.planned_rows(), 100);
    assert_eq!(bench.step(), 100);
}

#[test]
fn find_setup_reaches_limit_and_finds_after_clear() {
    let text = support::rust_lines_text(10_000, 3);
    let lines = text.lines().count();
    assert_eq!(lines, 10_000);
    let query = " ";
    let mut ed = support::setup_find_bench(text, query);
    assert_eq!(ed.find_matches().len(), MATCHES_LIMIT);
    for _ in 0..3 {
        assert_eq!(support::find_once(&mut ed, query), MATCHES_LIMIT);
    }
}

#[test]
fn bench_setups_do_not_panic() {
    let _ =
        support::setup_syntax_bench("rust", support::rust_capped_text(100_000, 21), Some(false));
    let mut p = support::setup_plan_bench(1_000);
    let _ = p.step();
    let mut ed = support::setup_find_bench(support::rust_lines_text(10_000, 3), " ");
    let _ = support::find_once(&mut ed, " ");
}
