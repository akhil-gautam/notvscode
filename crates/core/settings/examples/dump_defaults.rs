//! Prints `Layer::defaults()` as pretty JSON with sorted keys (the golden of
//! `tests/fixtures/defaults-before-plan7c.json`).
use serde_json::{Map, Value};

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                out.insert(key.clone(), sorted(&map[key]));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

fn main() {
    let value = nv_settings::Layer::defaults().to_value();
    println!(
        "{}",
        serde_json::to_string_pretty(&sorted(&value)).expect("serialises")
    );
}
