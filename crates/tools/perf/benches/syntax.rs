#[allow(dead_code)]
mod support;

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use nv_syntax::SYNC_PARSE_MAX_BYTES;
use std::time::Duration;

fn bench(c: &mut Criterion) {
    let mut group = c.benchmark_group("syntax");
    group
        .sample_size(20)
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));

    let sync_text = support::rust_capped_text(200_000, 11);
    assert!(sync_text.len() < SYNC_PARSE_MAX_BYTES);
    let mut sync_bench = support::setup_syntax_bench("rust", sync_text, Some(false));
    group.bench_function("highlight_viewport_after_edit", |b| {
        b.iter(|| black_box(sync_bench.step()))
    });

    let bg_text = support::rust_capped_text(1_600_000, 12);
    assert!(bg_text.len() >= SYNC_PARSE_MAX_BYTES);
    let mut bg_bench = support::setup_syntax_bench("rust", bg_text, Some(true));
    group.bench_function("highlight_viewport_after_edit_bg", |b| {
        b.iter(|| black_box(bg_bench.step()))
    });

    let json_text = support::wide_root_text();
    let mut json_bench = support::setup_syntax_bench("json", json_text, None);
    group.bench_function("highlight_wide_root_array", |b| {
        b.iter(|| black_box(json_bench.step()))
    });

    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
