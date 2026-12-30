use nv_perf::baseline::{Baselines, Better, Metric, Run};
use nv_perf::collect::{CollectError, from_criterion, from_probe};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_perf-gate");

fn write(path: &Path, content: &str) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
    path.to_path_buf()
}

fn estimates(dir: &Path, group: &str, bench: &str, median_ns: f64) -> PathBuf {
    write(
        &dir.join(group)
            .join(bench)
            .join("new")
            .join("estimates.json"),
        &format!(
            r#"{{"mean":{{"point_estimate":{median_ns}}},"median":{{"point_estimate":{median_ns}}}}}"#
        ),
    )
}

#[test]
fn reads_the_median_and_converts_units() {
    let tmp = tempfile::tempdir().unwrap();
    estimates(tmp.path(), "buffer", "insert_1m", 2.5e8);
    estimates(tmp.path(), "plan", "plan_100_rows", 1.2e6);
    let run = from_criterion(tmp.path()).unwrap();
    assert_eq!(run.metrics["insert_1m_ms"], (250.0, "ms".to_string()));
    assert_eq!(run.metrics["plan_100_rows_us"], (1200.0, "us".to_string()));
}

#[test]
fn maps_every_canonical_bench() {
    let tmp = tempfile::tempdir().unwrap();
    let expected = [
        ("buffer", "insert_1m", "insert_1m_ms", 1e6, "ms"),
        (
            "syntax",
            "highlight_viewport_after_edit",
            "highlight_viewport_after_edit_us",
            1e3,
            "us",
        ),
        (
            "syntax",
            "highlight_wide_root_array",
            "highlight_wide_root_array_us",
            1e3,
            "us",
        ),
        ("plan", "plan_100_rows", "plan_100_rows_us", 1e3, "us"),
        (
            "load",
            "stream_first_window_1gb",
            "open_1gb_first_window_ms",
            1e6,
            "ms",
        ),
        ("load", "load_1gb", "open_1gb_full_ms", 1e6, "ms"),
        ("find", "find_1m_lines", "find_1m_lines_ms", 1e6, "ms"),
    ];
    for (group, bench, _, _, _) in expected {
        estimates(tmp.path(), group, bench, 1e9);
    }
    let run = from_criterion(tmp.path()).unwrap();
    for (_, _, metric, divisor, unit) in expected {
        assert_eq!(
            run.metrics[metric],
            (1e9 / divisor, unit.to_string()),
            "metric {metric}"
        );
    }
}

#[test]
fn unmapped_benches_are_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("other/unmapped_bench")).unwrap();
    estimates(tmp.path(), "syntax", "some_extra_variant", 1e3);
    let run = from_criterion(tmp.path()).unwrap();
    assert!(run.metrics.is_empty());
}

#[test]
fn a_missing_estimates_file_is_an_error_naming_the_bench() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("buffer/insert_1m/new")).unwrap();
    let err = from_criterion(tmp.path()).unwrap_err();
    assert!(
        err.to_string().contains("insert_1m"),
        "error must name the bench: {err}"
    );

    let tmp2 = tempfile::tempdir().unwrap();
    estimates(tmp2.path(), "plan", "plan_100_rows", 1.0);
    estimates(tmp2.path(), "syntax", "highlight_wide_root_array", 1.0);
    fs::create_dir_all(tmp2.path().join("syntax/highlight_viewport_after_edit/new")).unwrap();
    let err = from_criterion(tmp2.path()).unwrap_err();
    assert!(err.to_string().contains("highlight_viewport_after_edit"));
}

#[test]
fn invalid_json_is_an_error_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        &tmp.path().join("buffer/insert_1m/new/estimates.json"),
        "{not json",
    );
    assert!(from_criterion(tmp.path()).is_err());
}

#[test]
fn bad_estimates_and_missing_directory_are_errors() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(from_criterion(&tmp.path().join("does-not-exist")).is_err());
    estimates(tmp.path(), "buffer", "insert_1m", -5.0);
    assert!(from_criterion(tmp.path()).is_err());
    write(
        &tmp.path().join("buffer/insert_1m/new/estimates.json"),
        r#"{"median":{"point_estimate":"oops"}}"#,
    );
    assert!(from_criterion(tmp.path()).is_err());
}

#[test]
fn probe_reports_are_read() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        &tmp.path().join("typing.json"),
        r#"{"scenario":"typing","metrics":{"keystroke_p99_ms":{"value":6.2,"unit":"ms"}}}"#,
    );
    write(
        &tmp.path().join("notes.txt"),
        "not a probe report, must be ignored",
    );
    let run = from_probe(tmp.path()).unwrap();
    assert_eq!(run.metrics["keystroke_p99_ms"], (6.2, "ms".to_string()));
}

#[test]
fn a_probe_report_with_an_error_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        &tmp.path().join("scroll.json"),
        r#"{"scenario":"scroll","error":"no display"}"#,
    );
    match from_probe(tmp.path()) {
        Err(CollectError::Probe(scenario, message)) => {
            assert_eq!(scenario, "scroll");
            assert_eq!(message, "no display");
        }
        other => panic!("expected CollectError::Probe, got {other:?}"),
    }
}

#[test]
fn broken_probe_reports_are_errors() {
    let tmp = tempfile::tempdir().unwrap();
    write(&tmp.path().join("a.json"), "{broken");
    assert!(from_probe(tmp.path()).is_err());

    write(
        &tmp.path().join("a.json"),
        r#"{"scenario":"typing","metrics":{"keystroke_p99_ms":{"value":"bad","unit":"ms"}}}"#,
    );
    assert!(from_probe(tmp.path()).is_err());

    write(
        &tmp.path().join("a.json"),
        r#"{"scenario":"typing","metrics":{}}"#,
    );
    assert!(from_probe(tmp.path()).is_err());

    assert!(from_probe(&tmp.path().join("missing-dir")).is_err());
}

fn cli(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("run perf-gate")
}

#[test]
fn collect_cli_merges_both_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let crit = tmp.path().join("crit");
    let probes = tmp.path().join("probes");
    let out = tmp.path().join("run.json");
    estimates(&crit, "buffer", "insert_1m", 2.5e8);
    write(
        &probes.join("typing.json"),
        r#"{"scenario":"typing","metrics":{"keystroke_p99_ms":{"value":6.2,"unit":"ms"}}}"#,
    );

    let out_status = cli(&[
        "collect",
        "--criterion",
        crit.to_str().unwrap(),
        "--probe",
        probes.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(
        out_status.status.code(),
        Some(0),
        "collect failed: {}",
        String::from_utf8_lossy(&out_status.stderr)
    );
    let run = Run::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(run.metrics["insert_1m_ms"], (250.0, "ms".to_string()));
    assert_eq!(run.metrics["keystroke_p99_ms"], (6.2, "ms".to_string()));

    let mut metrics = BTreeMap::new();
    metrics.insert(
        "insert_1m_ms".to_string(),
        Metric {
            unit: "ms".into(),
            better: Better::Lower,
            value: Some(250.0),
            target: None,
            noise_floor: 5.0,
            gated: true,
        },
    );
    metrics.insert(
        "keystroke_p99_ms".to_string(),
        Metric {
            unit: "ms".into(),
            better: Better::Lower,
            value: Some(6.2),
            target: None,
            noise_floor: 0.3,
            gated: true,
        },
    );
    let base = write(
        &tmp.path().join("baselines.json"),
        &Baselines {
            version: 1,
            machine: String::new(),
            metrics,
        }
        .to_json(),
    );
    let check = cli(&[
        "check",
        "--baselines",
        base.to_str().unwrap(),
        "--run",
        out.to_str().unwrap(),
    ]);
    assert_eq!(
        check.status.code(),
        Some(0),
        "check failed: {}",
        String::from_utf8_lossy(&check.stdout)
    );

    let broken = tmp.path().join("broken-crit");
    fs::create_dir_all(broken.join("find/find_1m_lines/new")).unwrap();
    let failed = cli(&[
        "collect",
        "--criterion",
        broken.to_str().unwrap(),
        "--out",
        tmp.path().join("should-not-exist.json").to_str().unwrap(),
    ]);
    assert_eq!(failed.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&failed.stderr).contains("find_1m_lines"));
    assert!(!tmp.path().join("should-not-exist.json").exists());
}
