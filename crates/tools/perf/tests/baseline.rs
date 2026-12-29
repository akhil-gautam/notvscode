use nv_perf::baseline::{BaselineError, Baselines, Better, Finding, Metric, Run, compare, update};
use std::collections::BTreeMap;

fn metric(
    better: Better,
    value: Option<f64>,
    target: Option<f64>,
    floor: f64,
    gated: bool,
) -> Metric {
    Metric {
        unit: "ms".to_string(),
        better,
        value,
        target,
        noise_floor: floor,
        gated,
    }
}

fn base_with(name: &str, m: Metric) -> Baselines {
    Baselines {
        version: 1,
        machine: "test".to_string(),
        metrics: BTreeMap::from([(name.to_string(), m)]),
    }
}

fn run_with(entries: &[(&str, f64, &str)]) -> Run {
    Run {
        metrics: entries
            .iter()
            .map(|(n, v, u)| ((*n).to_string(), (*v, (*u).to_string())))
            .collect(),
    }
}

#[test]
fn parse_roundtrip() {
    let base = base_with(
        "cold_start_ms",
        metric(Better::Lower, Some(210.5), Some(300.0), 10.0, true),
    );
    let json = base.to_json();
    assert!(json.ends_with('\n'));
    assert!(json.contains("\n  \"version\": 1"));
    assert_eq!(Baselines::parse(&json).unwrap(), base);
    assert_eq!(Baselines::parse(&json).unwrap().to_json(), json);
    assert!(matches!(
        Baselines::parse("{not json"),
        Err(BaselineError::Json(_))
    ));
}

#[test]
fn gated_needs_a_finite_value() {
    let none_gated = base_with("m", metric(Better::Lower, None, None, 1.0, true));
    assert_eq!(
        Baselines::parse(&serde_json::to_string(&none_gated).unwrap()),
        Err(BaselineError::BadValue("m".to_string()))
    );
    let neg_gated = base_with("m", metric(Better::Lower, Some(-1.0), None, 1.0, true));
    assert_eq!(
        Baselines::parse(&serde_json::to_string(&neg_gated).unwrap()),
        Err(BaselineError::BadValue("m".to_string()))
    );
}

#[test]
fn pending_may_be_null() {
    let pending = base_with("m", metric(Better::Lower, None, Some(5.0), 1.0, false));
    let parsed = Baselines::parse(&pending.to_json()).unwrap();
    assert_eq!(parsed.metrics["m"].value, None);
    assert!(!parsed.metrics["m"].gated);
}

#[test]
fn version_must_be_one() {
    let mut b = base_with("m", metric(Better::Lower, None, None, 1.0, false));
    b.version = 2;
    assert_eq!(
        Baselines::parse(&b.to_json()),
        Err(BaselineError::Version(2))
    );
}

#[test]
fn drift_over_ten_percent_fails() {
    let base = base_with("m", metric(Better::Lower, Some(100.0), None, 0.0, true));
    let pass = compare(&base, &run_with(&[("m", 110.0, "ms")]), false);
    assert!(pass.findings.is_empty(), "{pass:?}");
    let fail = compare(&base, &run_with(&[("m", 110.1, "ms")]), false);
    assert!(fail.failed());
    assert_eq!(fail.findings.len(), 1);
    assert!(matches!(&fail.findings[0], Finding::Drift { pct, .. } if *pct > 0.10));
}

#[test]
fn higher_is_better_mirrors() {
    let mut m = metric(Better::Higher, Some(100.0), None, 0.0, true);
    m.unit = "fps".into();
    let base = base_with("fps", m);
    let fail = compare(&base, &run_with(&[("fps", 89.0, "fps")]), false);
    assert!(fail.failed(), "100 -> 89 on higher-is-better must fail");
    assert!(matches!(&fail.findings[0], Finding::Drift { pct, .. } if *pct > 0.10));
    let imp = compare(&base, &run_with(&[("fps", 120.0, "fps")]), false);
    assert!(matches!(&imp.findings[0], Finding::Improved { .. }));
    assert!(!imp.failed());
}

#[test]
fn improvement_is_informational() {
    let base = base_with("m", metric(Better::Lower, Some(100.0), None, 0.0, true));
    let report = compare(&base, &run_with(&[("m", 80.0, "ms")]), false);
    assert_eq!(report.findings.len(), 1);
    assert!(
        matches!(&report.findings[0], Finding::Improved { pct, .. } if (*pct + 0.2).abs() < 1e-12)
    );
    assert!(!report.findings[0].fails());
    assert!(!report.failed());
    assert!(report.render().starts_with("ok improved m"));
}

#[test]
fn noise_floor_absorbs_small_absolute_changes() {
    let base = base_with("m", metric(Better::Lower, Some(1.0), None, 0.3, true));
    assert!(!compare(&base, &run_with(&[("m", 1.25, "ms")]), false).failed());
    assert!(compare(&base, &run_with(&[("m", 1.35, "ms")]), false).failed());
}

#[test]
fn zero_baseline_fails_on_any_increase_beyond_the_floor() {
    let base = base_with("drops", metric(Better::Lower, Some(0.0), None, 0.0, true));
    let fail = compare(&base, &run_with(&[("drops", 1.0, "ms")]), false);
    assert!(fail.failed());
    assert!(matches!(&fail.findings[0], Finding::Drift { pct, .. } if pct.is_infinite()));
    assert!(!compare(&base, &run_with(&[("drops", 0.0, "ms")]), false).failed());
    let floored = base_with("drops", metric(Better::Lower, Some(0.0), None, 2.0, true));
    assert!(!compare(&floored, &run_with(&[("drops", 1.0, "ms")]), false).failed());
    assert!(compare(&floored, &run_with(&[("drops", 3.0, "ms")]), false).failed());
}

#[test]
fn missing_metric_fails_the_gate() {
    let base = base_with(
        "keystroke_p99_ms",
        metric(Better::Lower, Some(5.0), None, 0.3, true),
    );
    let report = compare(&base, &Run::default(), false);
    assert!(report.failed());
    assert_eq!(
        report.findings,
        vec![Finding::Missing {
            name: "keystroke_p99_ms".into()
        }]
    );
}

#[test]
fn unit_mismatch_fails_the_gate() {
    let base = base_with(
        "open_1gb_full_ms",
        metric(Better::Lower, Some(900.0), None, 100.0, true),
    );
    let report = compare(&base, &run_with(&[("open_1gb_full_ms", 1.2, "s")]), false);
    assert!(report.failed());
    assert_eq!(
        report.findings,
        vec![Finding::UnitMismatch {
            name: "open_1gb_full_ms".into(),
            baseline: "ms".into(),
            current: "s".into(),
        }]
    );
}

#[test]
fn pending_never_fails() {
    let base = base_with("m", metric(Better::Lower, None, Some(10.0), 1.0, false));
    let absent = compare(&base, &Run::default(), false);
    assert_eq!(
        absent.findings,
        vec![Finding::Pending {
            name: "m".into(),
            current: None
        }]
    );
    assert!(!absent.failed());
    let present = compare(&base, &run_with(&[("m", 500.0, "ms")]), false);
    assert_eq!(
        present.findings,
        vec![Finding::Pending {
            name: "m".into(),
            current: Some(500.0)
        }]
    );
    assert!(!present.failed());
}

#[test]
fn nan_current_is_missing() {
    let base = base_with("m", metric(Better::Lower, Some(5.0), None, 0.3, true));
    let report = compare(&base, &run_with(&[("m", f64::NAN, "ms")]), false);
    assert_eq!(report.findings, vec![Finding::Missing { name: "m".into() }]);
    assert!(report.failed());
    let neg = compare(&base, &run_with(&[("m", -2.0, "ms")]), false);
    assert_eq!(neg.findings, vec![Finding::Missing { name: "m".into() }]);
}

#[test]
fn targets_only_with_the_flag() {
    let base = base_with("m", metric(Better::Lower, Some(4.4), Some(4.0), 0.1, true));
    assert!(!compare(&base, &run_with(&[("m", 4.5, "ms")]), false).failed());
    assert!(compare(&base, &run_with(&[("m", 4.5, "ms")]), true).failed());

    let pending = base_with(
        "paint_100_rows_p99_ms",
        Metric {
            unit: "ms".into(),
            better: Better::Lower,
            value: None,
            target: Some(4.0),
            noise_floor: 0.2,
            gated: false,
        },
    );
    let report = compare(
        &pending,
        &run_with(&[("paint_100_rows_p99_ms", 5.1, "ms")]),
        true,
    );
    assert!(
        report.failed(),
        "pending metric over target still fails with --targets"
    );
    assert!(report.findings.contains(&Finding::OverTarget {
        name: "paint_100_rows_p99_ms".into(),
        current: 5.1,
        target: 4.0,
    }));

    let higher = base_with(
        "h",
        Metric {
            unit: "fps".into(),
            better: Better::Higher,
            value: Some(120.0),
            target: Some(100.0),
            noise_floor: 1.0,
            gated: false,
        },
    );
    assert!(compare(&higher, &run_with(&[("h", 80.0, "fps")]), true).failed());
}

#[test]
fn new_metrics_are_informational() {
    let base = base_with("m", metric(Better::Lower, Some(5.0), None, 0.3, true));
    let report = compare(
        &base,
        &run_with(&[("m", 5.0, "ms"), ("extra", 1.0, "ms")]),
        false,
    );
    assert_eq!(
        report.findings,
        vec![Finding::New {
            name: "extra".into()
        }]
    );
    assert!(!report.failed());
}

#[test]
fn update_sets_values_and_gates_pending() {
    let mut base = Baselines {
        version: 1,
        machine: "mini".into(),
        metrics: BTreeMap::from([
            (
                "a".into(),
                metric(Better::Lower, None, Some(4.0), 0.2, false),
            ),
            (
                "b".into(),
                metric(Better::Lower, Some(10.0), None, 1.0, true),
            ),
            (
                "c".into(),
                metric(Better::Lower, Some(7.0), None, 1.0, true),
            ),
        ]),
    };
    let run = run_with(&[
        ("a", 3.2, "ms"),
        ("b", 12.0, "ms"),
        ("c", 7.0, "ms"),
        ("unknown", 1.0, "ms"),
    ]);
    let only = vec!["a".to_string(), "b".to_string()];
    let mut changed = update(&mut base, &run, Some(&only)).unwrap();
    changed.sort();
    assert_eq!(changed, vec!["a", "b"]);
    assert_eq!(base.metrics["a"].value, Some(3.2));
    assert!(
        base.metrics["a"].gated,
        "pending metric with a value becomes gated"
    );
    assert_eq!(base.metrics["b"].value, Some(12.0));
    assert_eq!(base.metrics["c"].value, Some(7.0));

    let all = update(&mut base, &run, None).unwrap();
    assert!(
        all.is_empty(),
        "c is unchanged and unknown names are ignored: {all:?}"
    );
    let unchanged = update(&mut base, &run, None).unwrap();
    assert!(
        unchanged.is_empty(),
        "re-applying same run changes nothing: {unchanged:?}"
    );
}

#[test]
fn update_rejects_unit_mismatch_and_mutates_nothing() {
    let mut base = Baselines {
        version: 1,
        machine: "mini".into(),
        metrics: BTreeMap::from([
            (
                "a_ms".into(),
                metric(Better::Lower, Some(10.0), None, 1.0, true),
            ),
            ("b_ms".into(), metric(Better::Lower, None, None, 1.0, false)),
        ]),
    };
    let before = base.to_json();

    let run = run_with(&[("a_ms", 12.0, "ms"), ("b_ms", 500.0, "us")]);
    assert_eq!(
        update(&mut base, &run, None),
        Err(BaselineError::UnitMismatch {
            name: "b_ms".to_string(),
            baseline: "ms".to_string(),
            current: "us".to_string(),
        })
    );
    assert_eq!(
        base.to_json(),
        before,
        "in-memory base untouched on mismatch"
    );

    let mut base2 = base.clone();
    let run_bad_value_other_unit = run_with(&[("a_ms", -1.0, "us")]);
    assert!(update(&mut base2, &run_bad_value_other_unit, None).is_err());
    assert_eq!(base2.to_json(), before);

    let only_a = vec!["a_ms".to_string()];
    let run_a_fine_b_bad = run_with(&[("a_ms", 11.0, "ms"), ("b_ms", 500.0, "us")]);
    let changed = update(&mut base2, &run_a_fine_b_bad, Some(&only_a)).unwrap();
    assert_eq!(changed, vec!["a_ms"]);
    assert_eq!(base2.metrics["a_ms"].value, Some(11.0));
    assert_eq!(base2.metrics["b_ms"].value, None);
    assert_eq!(base2.metrics["b_ms"].unit, "ms");
}

#[test]
fn run_parses_probe_and_pair_shapes_and_merges() {
    let r1 = Run::parse(r#"{"metrics":{"a":{"value":1.5,"unit":"ms"},"b":[2.0,"us"]}}"#).unwrap();
    assert_eq!(r1.metrics["a"], (1.5, "ms".to_string()));
    assert_eq!(r1.metrics["b"], (2.0, "us".to_string()));
    let r2 = Run::parse(r#"{"metrics":{"a":{"value":9.0,"unit":"ms"}}}"#).unwrap();
    let mut merged = r1.clone();
    merged.merge(r2);
    assert_eq!(merged.metrics.len(), 2);
    assert_eq!(merged.metrics["a"].0, 9.0);
    assert_eq!(Run::parse(&merged.to_json()).unwrap(), merged);
    assert!(Run::parse("nope").is_err());
}

#[test]
fn render_lines() {
    let mut metrics = BTreeMap::new();
    metrics.insert(
        "cold_start_ms".to_string(),
        metric(Better::Lower, Some(212.0), None, 10.0, true),
    );
    metrics.insert(
        "keystroke_p99_ms".to_string(),
        metric(Better::Lower, Some(5.0), None, 0.3, true),
    );
    metrics.insert(
        "open_1gb_full_ms".to_string(),
        metric(Better::Lower, Some(800.0), None, 100.0, true),
    );
    metrics.insert(
        "paint_100_rows_p99_ms".to_string(),
        metric(Better::Lower, None, Some(4.0), 0.2, false),
    );
    let mut rss = metric(Better::Lower, Some(100.0), None, 2.0, true);
    rss.unit = "MB".into();
    metrics.insert("idle_rss_mb".to_string(), rss);
    metrics.insert(
        "insert_1m_ms".to_string(),
        metric(Better::Lower, None, None, 5.0, false),
    );
    let base = Baselines {
        version: 1,
        machine: "m".into(),
        metrics,
    };
    let run = run_with(&[
        ("cold_start_ms", 250.0, "ms"),
        ("open_1gb_full_ms", 0.8, "s"),
        ("paint_100_rows_p99_ms", 5.1, "ms"),
        ("idle_rss_mb", 50.0, "MB"),
        ("extra_new", 1.0, "ms"),
    ]);
    let report = compare(&base, &run, true);
    let text = report.render();
    let lines: Vec<&str> = text.lines().collect();
    for expected in [
        "FAIL drift cold_start_ms 212.0 -> 250.0 ms (+17.9%)",
        "FAIL missing keystroke_p99_ms",
        "FAIL unit open_1gb_full_ms baseline ms, run s",
        "FAIL target paint_100_rows_p99_ms 5.1 > 4 ms",
    ] {
        assert!(
            lines.contains(&expected),
            "missing `{expected}` in:\n{text}"
        );
    }
    assert!(
        text.contains("ok improved idle_rss_mb 100.0 -> 50.0 MB"),
        "{text}"
    );
    assert!(text.contains("skip pending insert_1m_ms"), "{text}");
    assert!(text.contains("new extra_new"), "{text}");
    assert!(report.failed());
    assert!(text.ends_with('\n'));
}

#[test]
fn committed_baselines_file_has_spec_targets_and_is_canonical() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../perf/baselines.json");
    let raw = std::fs::read_to_string(path).unwrap();
    let base = Baselines::parse(&raw).unwrap();
    assert_eq!(base.version, 1);
    assert_eq!(
        base.to_json(),
        raw,
        "committed baselines use canonical formatting"
    );
    assert_eq!(base.metrics.len(), 13);
    for m in base.metrics.values() {
        assert_eq!(m.value, None);
        assert!(!m.gated);
    }
    let target = |name: &str| base.metrics[name].target;
    assert_eq!(target("cold_start_ms"), Some(300.0));
    assert_eq!(target("idle_rss_mb"), Some(150.0));
    assert_eq!(target("keystroke_p99_ms"), Some(8.0));
    assert_eq!(target("open_1gb_first_window_ms"), Some(1000.0));
    assert_eq!(target("scroll_1m_dropped_frames"), Some(0.0));
    assert_eq!(target("paint_100_rows_p99_ms"), Some(4.0));
    assert_eq!(target("open_1gb_full_ms"), None);
}
