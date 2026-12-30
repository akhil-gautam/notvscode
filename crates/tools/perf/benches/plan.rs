#[allow(dead_code)]
mod support;

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use std::time::Duration;

fn bench(c: &mut Criterion) {
    let mut group = c.benchmark_group("plan");
    group
        .sample_size(20)
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));

    let mut plan_bench = support::setup_plan_bench(100_000);
    assert_eq!(plan_bench.planned_rows(), 100);
    group.bench_function("plan_100_rows", |b| b.iter(|| black_box(plan_bench.step())));

    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
