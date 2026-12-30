#[allow(dead_code)]
mod support;

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use nv_fs::{ReadOptions, stream};
use nv_perf::fixture::{ONE_GIB, cache_dir, ensure_one_gb};
use nv_text::LineEnding;
use std::time::{Duration, Instant};

fn bench(c: &mut Criterion) {
    if std::env::var("NV_PERF_1GB").ok().as_deref() != Some("1") {
        eprintln!("skipped: set NV_PERF_1GB=1");
        return;
    }
    let Some(dir) = cache_dir() else {
        eprintln!("skipped: set NV_PERF_CACHE");
        return;
    };
    let path = ensure_one_gb(&dir).expect("ensure 1 GiB fixture");
    let file_bytes = std::fs::metadata(&path).expect("stat 1 GiB fixture").len();
    assert!(file_bytes >= ONE_GIB, "fixture is only {file_bytes} bytes");

    let mut group = c.benchmark_group("load");
    group
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));

    group.sample_size(20);
    group.bench_function("stream_first_window_1gb", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                let streamed = stream::load_streaming(
                    black_box(&path),
                    &ReadOptions::default(),
                    stream::FIRST_WINDOW,
                )
                .expect("load_streaming 1 GiB");
                total += start.elapsed();
                assert!(streamed.head.rope.len_bytes() > 0, "first window is empty");
                assert!(streamed.tail.is_some(), "1 GiB file must have a tail");
                drop(streamed);
            }
            total
        })
    });

    let loaded = nv_fs::load(&path).expect("warm load of 1 GiB fixture");
    assert_eq!(
        loaded.meta.line_ending,
        LineEnding::Lf,
        "fixture must have a single line ending"
    );
    assert!(
        !loaded.meta.eol_normalized,
        "fixture must not need line-ending normalisation (avoids a second rope)"
    );
    drop(loaded);

    group
        .sample_size(10)
        .measurement_time(Duration::from_secs(60));
    group.bench_function("load_1gb", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                let loaded = nv_fs::load(black_box(&path)).expect("whole-file load of 1 GiB");
                total += start.elapsed();
                assert!(loaded.meta.len_bytes >= ONE_GIB);
                drop(loaded);
            }
            total
        })
    });

    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
