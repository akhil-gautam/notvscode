#[allow(dead_code)]
mod support;

use criterion::{BatchSize, Criterion, Throughput, black_box, criterion_group, criterion_main};
use nv_text::{Buffer, Rope};
use std::time::Duration;

fn bench(c: &mut Criterion) {
    let mut group = c.benchmark_group("buffer");
    group
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));

    group
        .sample_size(10)
        .throughput(Throughput::Bytes(1_000_000));
    group.bench_function("insert_1m", |b| {
        b.iter_batched(
            Rope::new,
            |mut rope| {
                let n = support::insert_chars(&mut rope, 1_000_000);
                assert_eq!(rope.len_bytes(), n);
                black_box(n);
            },
            BatchSize::PerIteration,
        )
    });

    group.sample_size(20).throughput(Throughput::Bytes(100_000));
    group.bench_function("edit_100k_break", |b| {
        b.iter_batched(
            || Buffer::new(""),
            |mut buffer| {
                let n = support::insert_buffer_edits(&mut buffer, 100_000);
                assert_eq!(buffer.rope().len_bytes(), n);
                black_box(n);
            },
            BatchSize::PerIteration,
        )
    });

    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
