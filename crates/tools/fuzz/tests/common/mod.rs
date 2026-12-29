#![allow(dead_code)]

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
