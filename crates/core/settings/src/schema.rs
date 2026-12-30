//! The settings schema: every setting VS Code 1.140.0 registers (macOS desktop), generated
//! from the bundle by `scripts/gen_settings_schema.py` into `data/schema.json`, and the list of
//! the ones notvscode reads (`data/implemented.txt`). Parsed once, on first use.
use serde_json::Value;
use std::{collections::HashMap, collections::HashSet, sync::OnceLock};

const SCHEMA: &str = include_str!("../data/schema.json");
const IMPLEMENTED: &str = include_str!("../data/implemented.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingType {
    Boolean,
    String,
    Number,
    Integer,
    Array,
    Object,
    Mixed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingSpec {
    pub key: String,
    pub ty: SettingType,
    pub default: Value,
    pub enum_values: Vec<String>,
    pub enum_descriptions: Vec<String>,
    pub description: String,
    /// `description` is markdown (VS Code's `markdownDescription`).
    pub markdown: bool,
    /// `ConfigurationScope`: 1 application, 2 machine, 3 application-machine, 4 window,
    /// 5 resource, 6 language-overridable, 7 machine-overridable.
    pub scope: u8,
    pub tags: Vec<String>,
    pub restricted: bool,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub order: Option<i64>,
    pub category: String,
    /// `patternProperties` (e.g. `!` exception keys on `files.exclude`).
    pub pattern_properties: std::collections::BTreeMap<String, Value>,
    /// notvscode reads this setting (it is in `implemented.txt`).
    pub implemented: bool,
}

struct Schema {
    specs: Vec<SettingSpec>,
    index: HashMap<String, usize>,
}

static TABLE: OnceLock<Schema> = OnceLock::new();

fn schema() -> &'static Schema {
    TABLE.get_or_init(parse)
}

/// Whether the table has been parsed. It is big (`schema.json`, about 1 MB resident once
/// parsed) and only the Settings editor needs it: nothing else may load it. For tests.
#[doc(hidden)]
pub fn is_loaded() -> bool {
    TABLE.get().is_some()
}

/// The keys of `implemented.txt` (`//` lines are comments).
fn implemented_keys() -> HashSet<&'static str> {
    IMPLEMENTED
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .collect()
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn texts(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(text).collect())
        .unwrap_or_default()
}

fn parse() -> Schema {
    let root: Value = serde_json::from_str(SCHEMA).unwrap_or_else(|e| {
        tracing::error!(%e, "schema.json does not parse");
        Value::Null
    });
    let categories: Vec<String> = root["categories"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| c.get(0).and_then(Value::as_str).unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    let implemented = implemented_keys();
    let mut specs = Vec::new();
    for row in root["settings"].as_array().into_iter().flatten() {
        let Some(row) = row.as_array() else { continue };
        let Some(key) = row.first().and_then(Value::as_str) else {
            continue;
        };
        let ty = match row.get(1).and_then(Value::as_str).unwrap_or("") {
            "boolean" => SettingType::Boolean,
            "string" => SettingType::String,
            "number" => SettingType::Number,
            "integer" => SettingType::Integer,
            "array" => SettingType::Array,
            "object" => SettingType::Object,
            _ => SettingType::Mixed,
        };
        let get = |i: usize| row.get(i).unwrap_or(&Value::Null);
        specs.push(SettingSpec {
            key: key.to_string(),
            ty,
            default: get(2).clone(),
            enum_values: texts(row.get(3)),
            enum_descriptions: texts(row.get(4)),
            description: get(5).as_str().unwrap_or("").to_string(),
            markdown: get(6).as_i64() == Some(1),
            scope: get(7).as_u64().unwrap_or(4) as u8,
            tags: texts(row.get(8)),
            restricted: get(9).as_i64() == Some(1),
            minimum: get(10).as_f64(),
            maximum: get(11).as_f64(),
            order: get(12).as_i64(),
            category: get(13)
                .as_u64()
                .and_then(|i| categories.get(i as usize))
                .cloned()
                .unwrap_or_default(),
            pattern_properties: row
                .get(14)
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default(),
            implemented: implemented.contains(key),
        });
    }
    let index = specs
        .iter()
        .enumerate()
        .map(|(i, s)| (s.key.clone(), i))
        .collect();
    Schema { specs, index }
}

/// Every setting, sorted by (category order, key), parsed once from `schema.json`.
pub fn all() -> &'static [SettingSpec] {
    &schema().specs
}

pub fn get(key: &str) -> Option<&'static SettingSpec> {
    let schema = schema();
    schema.index.get(key).map(|&i| &schema.specs[i])
}

/// The settings notvscode reads (and the Settings editor lists).
pub fn implemented() -> impl Iterator<Item = &'static SettingSpec> {
    all().iter().filter(|s| s.implemented)
}
