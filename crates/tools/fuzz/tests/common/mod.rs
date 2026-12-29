#![allow(dead_code)]

use nv_text::{Bias, Rope};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

pub const REGRESSIONS_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/regressions");
pub const MAX_SHRINK_TIME_MS: u32 = 5_000;
pub const MAX_SHRINK_ITERS: u32 = 2_000;

pub fn cases(default: u32) -> u32 {
    std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(default)
}

pub fn failure_file(name: &str) -> String {
    format!("{REGRESSIONS_DIR}/{name}.txt")
}

pub fn config(name: &str, default_cases: u32) -> ProptestConfig {
    config_capped(name, default_cases, u32::MAX)
}

/// Run a proptest with a hard `max_cases` cap that survives `PROPTEST_CASES`. The
/// `proptest!` macro passes configs through proptest's `contextualize_config`, which
/// re-applies `PROPTEST_CASES` over `config.cases`; `TestRunner::new` does not.
pub fn run_prop<S: Strategy>(
    name: &str,
    default_cases: u32,
    max_cases: u32,
    strategy: S,
    f: impl Fn(S::Value) -> Result<(), TestCaseError>,
) {
    let mut config = config_capped(name, default_cases, max_cases);
    config.source_file = Some(file!());
    let mut runner = proptest::test_runner::TestRunner::new(config);
    if let Err(e) = runner.run(&strategy, f) {
        panic!("{}\n{}", e, runner);
    }
}

pub fn config_capped(name: &str, default_cases: u32, max_cases: u32) -> ProptestConfig {
    std::fs::create_dir_all(REGRESSIONS_DIR).expect("create regressions directory");
    let path: &'static str = Box::leak(failure_file(name).into_boxed_str());
    ProptestConfig {
        cases: cases(default_cases).min(max_cases),
        max_shrink_time: MAX_SHRINK_TIME_MS,
        max_shrink_iters: MAX_SHRINK_ITERS,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(path))),
        ..ProptestConfig::default()
    }
}

pub fn piece() -> BoxedStrategy<String> {
    prop_oneof![
        Just("a"),
        Just("b"),
        Just("0"),
        Just(" "),
        Just("é"),
        Just("日"),
        Just("😀"),
        Just("\r"),
        Just("\n"),
        Just("\r\n"),
        Just("fn"),
    ]
    .prop_map(str::to_string)
    .boxed()
}

pub fn text(max_pieces: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(piece(), 0..max_pieces).prop_map(|parts| parts.concat())
}

pub fn is_model_boundary(s: &str, off: usize) -> bool {
    off <= s.len()
        && s.is_char_boundary(off)
        && !(off > 0
            && off < s.len()
            && s.as_bytes()[off - 1] == b'\r'
            && s.as_bytes()[off] == b'\n')
}

pub fn model_clip(s: &str, byte: usize, bias: Bias) -> usize {
    let mut b = byte.min(s.len());
    while !is_model_boundary(s, b) {
        match bias {
            Bias::Left => b -= 1,
            Bias::Right => b += 1,
        }
    }
    b
}

fn large_segment() -> BoxedStrategy<String> {
    prop_oneof![
        2 => (200usize..1500).prop_map(|n| "\r\n".repeat(n)),
        2 => (100usize..600).prop_map(|n| "aé\r\n".repeat(n)),
        1 => (100usize..500).prop_map(|n| "é日😀".repeat(n)),
        1 => (200usize..900).prop_map(|n| "日".repeat(n)),
        1 => (200usize..700).prop_map(|n| "😀".repeat(n)),
        1 => (30usize..120).prop_map(|n| "ab cd\r\n".repeat(n)),
        1 => (60usize..300).prop_map(|n| "x".repeat(n)),
    ]
    .boxed()
}

fn rich_text(target: usize, segs: &[String]) -> String {
    let mut s = String::with_capacity(target + 4096);
    s.push_str(&"aé\r\n".repeat(200));
    s.push_str(&"é日😀".repeat(150));
    for seg in segs {
        if s.len() < target {
            s.push_str(seg);
        }
    }
    let mut i = 0;
    while s.len() < target {
        s.push_str(&segs[i % segs.len()]);
        i += 1;
    }
    s
}

/// Initial text of ~3 KB to ~43 KB mixing long CRLF runs and multi-byte runs so leaf
/// splits land inside CRLF pairs and UTF-8 sequences.
pub fn large_text() -> impl Strategy<Value = String> {
    (
        3_000usize..=40_000,
        proptest::collection::vec(large_segment(), 2..6),
    )
        .prop_map(|(target, segs)| rich_text(target, &segs))
}

/// Insert payload larger than one leaf (> 1.5 KB), with CRLF and multi-byte runs.
pub fn large_insert() -> impl Strategy<Value = String> {
    (
        1_600usize..=8_000,
        proptest::collection::vec(large_segment(), 1..4),
    )
        .prop_map(|(target, segs)| rich_text(target, &segs))
}

pub fn insert_text() -> impl Strategy<Value = String> {
    prop_oneof![3 => large_insert(), 1 => text(6)]
}

#[derive(Debug, Clone, Copy)]
pub enum OffSpec {
    Boundary(usize, i8),
    Permille(u32),
    Special(usize),
}

pub fn off_spec() -> impl Strategy<Value = OffSpec> {
    prop_oneof![
        6 => (0usize..512, -3i8..=3).prop_map(|(i, d)| OffSpec::Boundary(i, d)),
        3 => (0u32..=1000).prop_map(OffSpec::Permille),
        1 => prop_oneof![Just(usize::MAX), Just(usize::MAX - 1), 0usize..64]
            .prop_map(OffSpec::Special),
    ]
}

/// Byte offsets of chunk boundaries from the rope's own chunk iterator, starting with 0
/// and ending with `len_bytes()`. `cb.len() - 1` is the chunk count.
pub fn chunk_bounds(rope: &Rope) -> Vec<usize> {
    let mut out = vec![0];
    let mut pos = 0;
    for chunk in rope.byte_chunks(0..rope.len_bytes()) {
        pos += chunk.len();
        out.push(pos);
    }
    out
}

pub fn resolve_off(spec: OffSpec, len: usize, cb: &[usize]) -> usize {
    match spec {
        OffSpec::Boundary(i, delta) => {
            if cb.len() <= 2 {
                return 0;
            }
            let internal = &cb[1..cb.len() - 1];
            let b = internal[i % internal.len()];
            (b as isize + delta as isize).clamp(0, len as isize) as usize
        }
        OffSpec::Permille(p) => ((len as u128 * p.min(1000) as u128) / 1000) as usize,
        OffSpec::Special(s) => s,
    }
}

/// Cheap multi-leaf probes: `clip`, `slice` and `chunks_in` just around chunk boundaries,
/// `chunks_in` across several leaves, and raw `byte_chunks` against model bytes.
pub fn check_chunk_edges(r: &Rope, s: &str) -> Result<(), TestCaseError> {
    let cb = chunk_bounds(r);
    let len = s.len();
    prop_assert_eq!(
        cb.last().copied(),
        Some(len),
        "chunk bounds cover model len"
    );
    if cb.len() > 2 {
        let n = cb.len() - 2;
        let samples = n.min(4);
        for k in 0..samples {
            let idx = 1 + (k * n) / samples;
            let b = cb[idx];
            for delta in [-3isize, -1, 0, 1, 3] {
                let off = (b as isize + delta).clamp(0, len as isize) as usize;
                prop_assert_eq!(
                    r.clip(off, Bias::Left),
                    model_clip(s, off, Bias::Left),
                    "clip Left at {} near chunk boundary {}",
                    off,
                    b
                );
                prop_assert_eq!(
                    r.clip(off, Bias::Right),
                    model_clip(s, off, Bias::Right),
                    "clip Right at {} near chunk boundary {}",
                    off,
                    b
                );
                let a = off.saturating_sub(5);
                let e = off.saturating_add(5).min(len);
                let sa = model_clip(s, a.min(len), Bias::Left);
                let se = model_clip(s, e.min(len).max(sa), Bias::Right);
                prop_assert!(
                    r.slice(a..e).as_ref() == &s[sa..se],
                    "slice {}..{} mismatch",
                    a,
                    e
                );
                let via_chunks: String = r.chunks_in(a..e).collect();
                prop_assert!(via_chunks == s[sa..se], "chunks_in {}..{} mismatch", a, e);
            }
            let span_start = cb[idx - 1];
            let span_end = cb[(idx + 2).min(cb.len() - 1)];
            let via_chunks: String = r.chunks_in(span_start..span_end).collect();
            prop_assert!(
                via_chunks == s[span_start..span_end],
                "multi-leaf chunks_in {}..{} mismatch",
                span_start,
                span_end
            );
            let raw_a = b.saturating_sub(3);
            let raw_e = (b + 37).min(len);
            let raw_bytes: Vec<u8> = r.byte_chunks(raw_a..raw_e).flatten().copied().collect();
            prop_assert!(
                raw_bytes.as_slice() == &s.as_bytes()[raw_a..raw_e],
                "byte_chunks {}..{} mismatch",
                raw_a,
                raw_e
            );
        }
    }
    Ok(())
}
