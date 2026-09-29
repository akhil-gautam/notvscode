use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Str(String),
    Num(f64),
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}
impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Num(n)
    }
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Str(s) => !s.is_empty(),
            Value::Num(n) => *n != 0.0,
        }
    }
}

/// Flat store of VS Code-style context keys (`editorTextFocus`, `inQuickOpen`, …). One
/// store per layer of VS Code's context hierarchy (application → window → focused view);
/// [`ContextKeys::layered`] flattens a stack of them for evaluation.
#[derive(Clone, Debug, Default)]
pub struct ContextKeys {
    map: HashMap<String, Value>,
}

impl ContextKeys {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        self.map.insert(key.into(), value.into());
    }

    pub fn set_bool(&mut self, key: impl Into<String>, value: bool) {
        self.set(key, Value::Bool(value));
    }

    pub fn remove(&mut self, key: &str) {
        self.map.remove(key);
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }

    pub fn is_true(&self, key: &str) -> bool {
        self.map.get(key).is_some_and(Value::truthy)
    }

    /// Keys set in this layer, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Copies every key of `top` over this layer: `top` wins where both set a key.
    pub fn extend_from(&mut self, top: &ContextKeys) {
        for (k, v) in &top.map {
            self.map.insert(k.clone(), v.clone());
        }
    }

    /// Flattens `layers`, lowest first (e.g. `[app, window, focused_view]`): a key set in a
    /// later layer shadows the same key in earlier ones, like VS Code's context inheritance.
    pub fn layered(layers: &[&ContextKeys]) -> ContextKeys {
        let mut out = ContextKeys::new();
        for layer in layers {
            out.extend_from(layer);
        }
        out
    }
}
