use crate::baseline::Run;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum CollectError {
    #[error("cannot read {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("invalid JSON in {path}: {message}")]
    Json { path: PathBuf, message: String },
    #[error("bad estimate in {path}: {message}")]
    Estimate { path: PathBuf, message: String },
    #[error("malformed report {path}: {message}")]
    Format { path: PathBuf, message: String },
    #[error("probe {0} failed: {1}")]
    Probe(String, String),
    #[error("probe metric {metric} in {path}: {message}")]
    ProbeMetric {
        path: PathBuf,
        metric: String,
        message: String,
    },
}

fn mapping(group: &str, bench: &str) -> Option<(&'static str, &'static str, f64)> {
    Some(match (group, bench) {
        ("buffer", "insert_1m") => ("insert_1m_ms", "ms", 1e6),
        ("buffer", "edit_100k_break") => ("edit_100k_ms", "ms", 1e6),
        ("syntax", "highlight_viewport_after_edit") => {
            ("highlight_viewport_after_edit_us", "us", 1e3)
        }
        ("syntax", "highlight_viewport_after_edit_bg") => {
            ("highlight_viewport_after_edit_bg_us", "us", 1e3)
        }
        ("syntax", "highlight_wide_root_array") => ("highlight_wide_root_array_us", "us", 1e3),
        ("plan", "plan_100_rows") => ("plan_100_rows_us", "us", 1e3),
        ("load", "stream_first_window_1gb") => ("open_1gb_first_window_ms", "ms", 1e6),
        ("load", "load_1gb") => ("open_1gb_full_ms", "ms", 1e6),
        ("find", "find_1m_lines") => ("find_1m_lines_ms", "ms", 1e6),
        _ => return None,
    })
}

fn read_dir_sorted(path: &Path) -> Result<Vec<PathBuf>, CollectError> {
    let entries = fs::read_dir(path).map_err(|e| CollectError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| CollectError::Io {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        out.push(entry.path());
    }
    out.sort();
    Ok(out)
}

pub fn from_criterion(dir: &Path) -> Result<Run, CollectError> {
    let mut run = Run::default();
    for group_path in read_dir_sorted(dir)? {
        if !group_path.is_dir() {
            continue;
        }
        let group = group_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for bench_path in read_dir_sorted(&group_path)? {
            if !bench_path.is_dir() {
                continue;
            }
            let bench = bench_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some((metric, unit, divisor)) = mapping(&group, &bench) else {
                continue;
            };
            let estimates_path = bench_path.join("new").join("estimates.json");
            let text = fs::read_to_string(&estimates_path).map_err(|e| CollectError::Io {
                path: estimates_path.clone(),
                message: format!("bench {group}/{bench}: {e}"),
            })?;
            let value: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| CollectError::Json {
                    path: estimates_path.clone(),
                    message: e.to_string(),
                })?;
            let median = value
                .get("median")
                .and_then(|m| m.get("point_estimate"))
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| CollectError::Estimate {
                    path: estimates_path.clone(),
                    message: format!("bench {group}/{bench}: missing finite median.point_estimate"),
                })?;
            run.metrics
                .insert(metric.to_string(), (median / divisor, unit.to_string()));
        }
    }
    Ok(run)
}

#[derive(Deserialize)]
struct ProbeEntry {
    value: f64,
    unit: String,
}

#[derive(Deserialize)]
struct ProbeFile {
    scenario: String,
    #[serde(default)]
    metrics: BTreeMap<String, ProbeEntry>,
    #[serde(default)]
    error: Option<String>,
}

pub fn from_probe(dir: &Path) -> Result<Run, CollectError> {
    let mut run = Run::default();
    for path in read_dir_sorted(dir)? {
        if path.extension().and_then(|s| s.to_str()) != Some("json") || !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path).map_err(|e| CollectError::Io {
            path: path.clone(),
            message: e.to_string(),
        })?;
        let report: ProbeFile = serde_json::from_str(&text).map_err(|e| CollectError::Json {
            path: path.clone(),
            message: e.to_string(),
        })?;
        if let Some(message) = report.error {
            return Err(CollectError::Probe(report.scenario, message));
        }
        if report.metrics.is_empty() {
            return Err(CollectError::Format {
                path: path.clone(),
                message: format!("scenario {} has no metrics and no error", report.scenario),
            });
        }
        for (metric, entry) in report.metrics {
            if !entry.value.is_finite() || entry.value < 0.0 || entry.unit.is_empty() {
                return Err(CollectError::ProbeMetric {
                    path: path.clone(),
                    metric,
                    message: "value must be finite and >= 0 and unit non-empty".into(),
                });
            }
            run.metrics.insert(metric, (entry.value, entry.unit));
        }
    }
    Ok(run)
}
