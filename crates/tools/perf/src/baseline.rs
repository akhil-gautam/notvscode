use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DRIFT: f64 = 0.10;
const SUPPORTED_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Better {
    Lower,
    Higher,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    pub unit: String,
    pub better: Better,
    pub value: Option<f64>,
    pub target: Option<f64>,
    pub noise_floor: f64,
    pub gated: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Baselines {
    pub version: u32,
    pub machine: String,
    pub metrics: BTreeMap<String, Metric>,
}

fn pretty_json<T: Serialize>(value: &T) -> String {
    let mut s = serde_json::to_string_pretty(value).expect("baseline types serialize as JSON");
    s.push('\n');
    s
}

impl Baselines {
    pub fn parse(json: &str) -> Result<Baselines, BaselineError> {
        let base: Baselines =
            serde_json::from_str(json).map_err(|e| BaselineError::Json(e.to_string()))?;
        if base.version != SUPPORTED_VERSION {
            return Err(BaselineError::Version(base.version));
        }
        for (name, m) in &base.metrics {
            if m.gated && !m.value.is_some_and(|v| v.is_finite() && v >= 0.0) {
                return Err(BaselineError::BadValue(name.clone()));
            }
        }
        Ok(base)
    }
    pub fn to_json(&self) -> String {
        pretty_json(self)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BaselineError {
    #[error("{0}")]
    Json(String),
    #[error("metric {0}: gated needs a finite value >= 0")]
    BadValue(String),
    #[error("unsupported baseline version {0}")]
    Version(u32),
    #[error("unit mismatch for metric {name}: baseline unit {baseline}, run unit {current}")]
    UnitMismatch {
        name: String,
        baseline: String,
        current: String,
    },
}

mod run_map {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    #[derive(Serialize)]
    struct Entry<'a> {
        value: f64,
        unit: &'a str,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum EntryRepr {
        Object { value: f64, unit: String },
        Pair((f64, String)),
    }

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<String, (f64, String)>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let wrapped: BTreeMap<&String, Entry<'_>> = map
            .iter()
            .map(|(k, (v, u))| {
                (
                    k,
                    Entry {
                        value: *v,
                        unit: u.as_str(),
                    },
                )
            })
            .collect();
        wrapped.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<String, (f64, String)>, D::Error> {
        let raw = BTreeMap::<String, EntryRepr>::deserialize(deserializer)?;
        Ok(raw
            .into_iter()
            .map(|(k, repr)| {
                let pair = match repr {
                    EntryRepr::Object { value, unit } => (value, unit),
                    EntryRepr::Pair(pair) => pair,
                };
                (k, pair)
            })
            .collect())
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Run {
    #[serde(with = "run_map")]
    pub metrics: BTreeMap<String, (f64, String)>,
}

impl Run {
    pub fn parse(json: &str) -> Result<Run, BaselineError> {
        serde_json::from_str(json).map_err(|e| BaselineError::Json(e.to_string()))
    }
    pub fn to_json(&self) -> String {
        pretty_json(self)
    }
    pub fn merge(&mut self, other: Run) {
        self.metrics.extend(other.metrics);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Finding {
    Drift {
        name: String,
        baseline: f64,
        current: f64,
        pct: f64,
    },
    OverTarget {
        name: String,
        current: f64,
        target: f64,
    },
    Missing {
        name: String,
    },
    UnitMismatch {
        name: String,
        baseline: String,
        current: String,
    },
    Improved {
        name: String,
        baseline: f64,
        current: f64,
        pct: f64,
    },
    New {
        name: String,
    },
    Pending {
        name: String,
        current: Option<f64>,
    },
}

impl Finding {
    pub fn fails(&self) -> bool {
        matches!(
            self,
            Finding::Drift { .. }
                | Finding::OverTarget { .. }
                | Finding::Missing { .. }
                | Finding::UnitMismatch { .. }
        )
    }
}

#[derive(Debug)]
pub struct Report {
    pub findings: Vec<Finding>,
    units: BTreeMap<String, String>,
    better: BTreeMap<String, Better>,
}

impl Report {
    pub fn failed(&self) -> bool {
        self.findings.iter().any(Finding::fails)
    }
    pub fn render(&self) -> String {
        let mut out = String::new();
        for f in &self.findings {
            match f {
                Finding::Drift {
                    name,
                    baseline,
                    current,
                    pct,
                } => {
                    let unit = self.units.get(name).map(String::as_str).unwrap_or("");
                    out.push_str(&format!(
                        "FAIL drift {name} {baseline:.1} -> {current:.1} {unit} ({:+.1}%)\n",
                        pct * 100.0
                    ));
                }
                Finding::OverTarget {
                    name,
                    current,
                    target,
                } => {
                    let unit = self.units.get(name).map(String::as_str).unwrap_or("");
                    let op = match self.better.get(name) {
                        Some(Better::Higher) => "<",
                        _ => ">",
                    };
                    out.push_str(&format!(
                        "FAIL target {name} {current} {op} {target} {unit}\n"
                    ));
                }
                Finding::Missing { name } => {
                    out.push_str(&format!("FAIL missing {name}\n"));
                }
                Finding::UnitMismatch {
                    name,
                    baseline,
                    current,
                } => {
                    out.push_str(&format!(
                        "FAIL unit {name} baseline {baseline}, run {current}\n"
                    ));
                }
                Finding::Improved {
                    name,
                    baseline,
                    current,
                    pct,
                } => {
                    let unit = self.units.get(name).map(String::as_str).unwrap_or("");
                    out.push_str(&format!(
                        "ok improved {name} {baseline:.1} -> {current:.1} {unit} ({:+.1}%) (run perf-gate update)\n",
                        pct * 100.0
                    ));
                }
                Finding::New { name } => {
                    out.push_str(&format!("new {name}\n"));
                }
                Finding::Pending { name, current } => match current {
                    Some(v) => {
                        let unit = self.units.get(name).map(String::as_str).unwrap_or("");
                        out.push_str(&format!("skip pending {name} {v} {unit}\n"));
                    }
                    None => out.push_str(&format!("skip pending {name}\n")),
                },
            }
        }
        out
    }
}

fn valid_value(v: f64) -> bool {
    v.is_finite() && v >= 0.0
}

pub fn compare(base: &Baselines, run: &Run, check_targets: bool) -> Report {
    let mut findings = Vec::new();
    let mut units = BTreeMap::new();
    let mut better = BTreeMap::new();
    for (name, m) in &base.metrics {
        units.insert(name.clone(), m.unit.clone());
        better.insert(name.clone(), m.better);
    }
    for (name, (_, unit)) in &run.metrics {
        units.entry(name.clone()).or_insert_with(|| unit.clone());
    }

    for (name, m) in &base.metrics {
        let cur = run
            .metrics
            .get(name)
            .and_then(|(v, u)| valid_value(*v).then_some((*v, u.as_str())));

        if m.gated {
            match cur {
                None => findings.push(Finding::Missing { name: name.clone() }),
                Some((_c, u)) if u != m.unit => findings.push(Finding::UnitMismatch {
                    name: name.clone(),
                    baseline: m.unit.clone(),
                    current: u.to_string(),
                }),
                Some((c, _)) => {
                    if let Some(b) = m.value {
                        if b == 0.0 {
                            if c - b > m.noise_floor {
                                findings.push(Finding::Drift {
                                    name: name.clone(),
                                    baseline: b,
                                    current: c,
                                    pct: f64::INFINITY,
                                });
                            }
                        } else {
                            let pct = match m.better {
                                Better::Lower => (c - b) / b,
                                Better::Higher => (b - c) / b,
                            };
                            if pct > DRIFT && (c - b).abs() > m.noise_floor {
                                findings.push(Finding::Drift {
                                    name: name.clone(),
                                    baseline: b,
                                    current: c,
                                    pct,
                                });
                            } else if pct < -DRIFT {
                                findings.push(Finding::Improved {
                                    name: name.clone(),
                                    baseline: b,
                                    current: c,
                                    pct,
                                });
                            }
                        }
                    }
                }
            }
        } else {
            findings.push(Finding::Pending {
                name: name.clone(),
                current: cur.map(|(c, _)| c),
            });
        }

        if check_targets
            && let Some(t) = m.target
            && let Some((c, _)) = cur
        {
            let over = match m.better {
                Better::Lower => c > t,
                Better::Higher => c < t,
            };
            if over {
                findings.push(Finding::OverTarget {
                    name: name.clone(),
                    current: c,
                    target: t,
                });
            }
        }
    }

    for name in run.metrics.keys() {
        if !base.metrics.contains_key(name) {
            findings.push(Finding::New { name: name.clone() });
        }
    }

    Report {
        findings,
        units,
        better,
    }
}

pub fn update(
    base: &mut Baselines,
    run: &Run,
    only: Option<&[String]>,
) -> Result<Vec<String>, BaselineError> {
    for (name, (_value, unit)) in &run.metrics {
        if let Some(only) = only
            && !only.iter().any(|n| n == name)
        {
            continue;
        }
        if let Some(m) = base.metrics.get(name)
            && m.unit != *unit
        {
            return Err(BaselineError::UnitMismatch {
                name: name.clone(),
                baseline: m.unit.clone(),
                current: unit.clone(),
            });
        }
    }
    let mut changed = Vec::new();
    for (name, (value, _unit)) in &run.metrics {
        if !valid_value(*value) {
            continue;
        }
        if let Some(only) = only
            && !only.iter().any(|n| n == name)
        {
            continue;
        }
        if let Some(m) = base.metrics.get_mut(name) {
            let was_pending = m.value.is_none();
            let value_changed = m.value != Some(*value);
            if value_changed || (was_pending && m.value.is_some()) {
                m.value = Some(*value);
            }
            if was_pending {
                m.gated = true;
            }
            if value_changed || was_pending {
                changed.push(name.clone());
            }
        }
    }
    Ok(changed)
}
