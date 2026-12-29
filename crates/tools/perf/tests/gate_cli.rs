use nv_perf::baseline::{Baselines, Better, Metric, Run};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_perf-gate");

fn cli(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("run perf-gate")
}

fn write(path: impl AsRef<Path>, content: &str) -> PathBuf {
    fs::write(&path, content).unwrap();
    path.as_ref().to_path_buf()
}

fn baseline_json() -> String {
    let mut metrics = std::collections::BTreeMap::new();
    metrics.insert(
        "cold_start_ms".to_string(),
        Metric {
            unit: "ms".into(),
            better: Better::Lower,
            value: Some(100.0),
            target: Some(300.0),
            noise_floor: 0.0,
            gated: true,
        },
    );
    metrics.insert(
        "pending_ms".to_string(),
        Metric {
            unit: "ms".into(),
            better: Better::Lower,
            value: None,
            target: None,
            noise_floor: 1.0,
            gated: false,
        },
    );
    Baselines {
        version: 1,
        machine: "test".into(),
        metrics,
    }
    .to_json()
}

fn run_json(value: f64) -> String {
    format!(r#"{{"metrics":{{"cold_start_ms":{{"value":{value},"unit":"ms"}}}}}}"#)
}

#[test]
fn check_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path().join("base.json"), &baseline_json());
    let pass = write(dir.path().join("pass.json"), &run_json(105.0));
    let drift = write(dir.path().join("drift.json"), &run_json(120.0));
    let bad = write(dir.path().join("bad.json"), "{not json");
    let b = base.to_str().unwrap();

    assert_eq!(
        cli(&["check", "--baselines", b, "--run", pass.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        cli(&["check", "--baselines", b, "--run", drift.to_str().unwrap()])
            .status
            .code(),
        Some(1)
    );
    let missing = cli(&[
        "check",
        "--baselines",
        b,
        "--run",
        dir.path().join("nope.json").to_str().unwrap(),
    ]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(!missing.stderr.is_empty());
    assert_eq!(
        cli(&["check", "--baselines", b, "--run", bad.to_str().unwrap()])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(cli(&["check", "--baselines", b]).status.code(), Some(2));
    assert_eq!(cli(&["unknown-subcommand"]).status.code(), Some(2));
    assert_eq!(cli(&[]).status.code(), Some(2));
}

#[test]
fn check_prints_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path().join("base.json"), &baseline_json());
    let drift = write(dir.path().join("drift.json"), &run_json(120.0));
    let out = cli(&[
        "check",
        "--baselines",
        base.to_str().unwrap(),
        "--run",
        drift.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.contains("FAIL drift cold_start_ms 100.0 -> 120.0 ms (+20.0%)"),
        "{stdout}"
    );
    assert!(stdout.contains("skip pending pending_ms"), "{stdout}");
}

#[test]
fn update_rewrites_in_place_and_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let base_path = write(dir.path().join("base.json"), &baseline_json());
    let run_path = write(dir.path().join("run.json"), &run_json(111.0));
    let b = base_path.to_str().unwrap();
    let r = run_path.to_str().unwrap();

    let out1 = cli(&["update", "--baselines", b, "--run", r]);
    assert_eq!(
        out1.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out1.stderr)
    );
    assert!(String::from_utf8_lossy(&out1.stdout).contains("cold_start_ms"));
    let once = fs::read_to_string(&base_path).unwrap();
    assert!(once.ends_with('\n'));
    let parsed = Baselines::parse(&once).unwrap();
    assert_eq!(parsed.metrics["cold_start_ms"].value, Some(111.0));
    assert_eq!(
        parsed.metrics["pending_ms"].value, None,
        "pending absent from run stays pending"
    );

    let out2 = cli(&["update", "--baselines", b, "--run", r]);
    assert_eq!(out2.status.code(), Some(0));
    assert_eq!(
        fs::read_to_string(&base_path).unwrap(),
        once,
        "second update is byte-identical"
    );

    let run2_path = write(
        dir.path().join("run2.json"),
        r#"{"metrics":{"cold_start_ms":{"value":112,"unit":"ms"},"pending_ms":{"value":2.5,"unit":"ms"}}}"#,
    );
    let out3 = cli(&[
        "update",
        "--baselines",
        b,
        "--run",
        run2_path.to_str().unwrap(),
        "--only",
        "pending_ms",
    ]);
    assert_eq!(out3.status.code(), Some(0));
    let updated = Baselines::parse(&fs::read_to_string(&base_path).unwrap()).unwrap();
    assert_eq!(
        updated.metrics["cold_start_ms"].value,
        Some(111.0),
        "--only leaves others untouched"
    );
    assert_eq!(updated.metrics["pending_ms"].value, Some(2.5));
    assert!(updated.metrics["pending_ms"].gated);
}

#[test]
fn update_unit_mismatch_exits_2_and_leaves_file_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let base_path = write(dir.path().join("base.json"), &baseline_json());
    let original_bytes = fs::read(&base_path).unwrap();

    let bad_units = [
        r#"{"metrics":{"cold_start_ms":{"value":5000.0,"unit":"us"},"pending_ms":{"value":2.5,"unit":"ms"}}}"#,
        r#"{"metrics":{"cold_start_ms":{"value":101.0,"unit":"ms"},"pending_ms":{"value":2500.0,"unit":"us"}}}"#,
        r#"{"metrics":{"cold_start_ms":{"value":5000.0,"unit":"s"}}}"#,
    ];
    for (i, json) in bad_units.iter().enumerate() {
        let run_path = write(dir.path().join(format!("run-{i}.json")), json);
        for extra in [Vec::new(), vec!["--only", "cold_start_ms,pending_ms"]] {
            let mut args = vec![
                "update",
                "--baselines",
                base_path.to_str().unwrap(),
                "--run",
                run_path.to_str().unwrap(),
            ];
            args.extend(extra);
            let out = cli(&args);
            assert_eq!(
                out.status.code(),
                Some(2),
                "unit mismatch must exit 2; stderr: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stderr = String::from_utf8(out.stderr).unwrap();
            let (bad_name, wrong_unit) = match i {
                0 => ("cold_start_ms", "us"),
                1 => ("pending_ms", "us"),
                _ => ("cold_start_ms", "s"),
            };
            assert!(
                stderr.contains(bad_name),
                "metric {bad_name} missing: {stderr}"
            );
            assert!(stderr.contains("ms"), "baseline unit ms missing: {stderr}");
            assert!(
                stderr.contains(wrong_unit),
                "run unit {wrong_unit} missing: {stderr}"
            );
            assert_eq!(
                fs::read(&base_path).unwrap(),
                original_bytes,
                "baseline file must stay byte-identical after refused update"
            );
        }
    }
}

#[test]
fn merge_combines_runs() {
    let dir = tempfile::tempdir().unwrap();
    let r1 = write(
        dir.path().join("r1.json"),
        r#"{"metrics":{"a":{"value":1.0,"unit":"ms"},"b":{"value":2.0,"unit":"us"}}}"#,
    );
    let r2 = write(
        dir.path().join("r2.json"),
        r#"{"metrics":{"b":{"value":3.0,"unit":"us"},"c":{"value":4.0,"unit":"ms"}}}"#,
    );
    let out_path = dir.path().join("merged.json");
    let out = cli(&[
        "merge",
        "--out",
        out_path.to_str().unwrap(),
        r1.to_str().unwrap(),
        r2.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run = Run::parse(&fs::read_to_string(&out_path).unwrap()).unwrap();
    assert_eq!(run.metrics.len(), 3);
    assert_eq!(run.metrics["b"], (3.0, "us".to_string()));
    assert_eq!(run.metrics["c"], (4.0, "ms".to_string()));
}

#[test]
fn fixtures_subcommand_prints_three_paths() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    let out = cli(&["fixtures", "--dir", d, "--small"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    let paths: Vec<&str> = stdout.lines().collect();
    assert_eq!(paths.len(), 3, "{stdout}");
    for p in &paths {
        let text = fs::read_to_string(p).unwrap();
        assert_eq!(text.bytes().filter(|b| *b == b'\n').count(), 1000, "{p}");
    }
    assert!(
        paths[2].ends_with("-v1.rs"),
        "100,000-line stand-in name: {}",
        paths[2]
    );

    let stale = dir.path().join("million-lines-v0.rs");
    fs::write(&stale, b"old").unwrap();
    let out2 = cli(&["fixtures", "--dir", d, "--small", "--prune"]);
    assert_eq!(out2.status.code(), Some(0));
    assert!(!stale.exists(), "--prune removes old FIXTURE_VERSION files");
    for p in stdout.lines() {
        assert!(Path::new(p).exists());
    }
}
