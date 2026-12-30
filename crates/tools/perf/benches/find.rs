#[allow(dead_code)]
mod support;

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use nv_editor::MATCHES_LIMIT;
use nv_perf::fixture::{cache_dir, ensure_million_lines};
use std::time::Duration;

fn bench(c: &mut Criterion) {
    let Some(dir) = cache_dir() else {
        eprintln!("skipped: set NV_PERF_CACHE");
        return;
    };
    let path = ensure_million_lines(&dir).expect("ensure million-line fixture");
    let text = std::fs::read_to_string(&path).expect("read million-line fixture");
    let mut ed = support::setup_find_bench(text, "fn ");

    let mut group = c.benchmark_group("find");
    group
        .sample_size(20)
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));
    group.bench_function("find_1m_lines", |b| {
        b.iter(|| {
            let count = support::find_once(&mut ed, "fn ");
            assert_eq!(count, MATCHES_LIMIT);
            black_box(count)
        })
    });
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
