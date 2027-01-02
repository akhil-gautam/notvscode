//! One settings file as VS Code's configuration model holds it: a tree built from dotted
//! keys, plus `[language]` override blocks.
use serde_json::{Map, Value, json};
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error("settings.json: {message} (line {line}, column {column})")]
    Json {
        message: String,
        line: usize,
        column: usize,
    },
    #[error("settings.json: the top level must be an object")]
    NotAnObject,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// Nested tree: `"editor.fontSize": 14` is stored as `{"editor": {"fontSize": 14}}`.
    tree: Map<String, Value>,
    /// `"[rust][toml]": {...}` → one tree per language id.
    overrides: Vec<(String, Map<String, Value>)>,
}

impl Layer {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Parse a JSONC settings file (comments and trailing commas allowed).
    pub fn parse(text: &str) -> Result<Self, SettingsError> {
        Self::from_value(Self::parse_value(text)?)
    }

    /// The JSONC text as a JSON object, unfiltered: what the workspace layer keeps so it can
    /// be rebuilt when Workspace Trust changes.
    pub fn parse_value(text: &str) -> Result<Value, SettingsError> {
        let json = nv_jsonc::strip_comments(text.trim_start_matches('\u{feff}'));
        let value: Value = serde_json::from_str(&json).map_err(|e| SettingsError::Json {
            message: e.to_string(),
            line: e.line(),
            column: e.column(),
        })?;
        match value {
            Value::Object(_) => Ok(value),
            _ => Err(SettingsError::NotAnObject),
        }
    }

    pub fn from_value(value: Value) -> Result<Self, SettingsError> {
        let Value::Object(top) = value else {
            return Err(SettingsError::NotAnObject);
        };
        let mut layer = Layer::empty();
        for (key, value) in top {
            match override_ids(&key) {
                Some(ids) => {
                    let Value::Object(inner) = value else {
                        tracing::warn!(key, "language override is not an object; skipped");
                        continue;
                    };
                    let mut tree = Map::new();
                    for (k, v) in inner {
                        insert_dotted(&mut tree, &k, v);
                    }
                    for id in ids {
                        match layer.overrides.iter_mut().find(|(l, _)| *l == id) {
                            Some((_, t)) => merge_into(t, &tree),
                            None => layer.overrides.push((id, tree.clone())),
                        }
                    }
                }
                None => insert_dotted(&mut layer.tree, &key, value),
            }
        }
        Ok(layer)
    }

    /// VS Code's defaults for every setting notvscode reads (macOS values): `data/defaults.json`,
    /// parsed once.
    pub fn defaults_static() -> &'static Layer {
        static DEFAULTS: OnceLock<Layer> = OnceLock::new();
        DEFAULTS.get_or_init(|| {
            let value: Value = serde_json::from_str(include_str!("../data/defaults.json"))
                .expect("data/defaults.json is JSON");
            Layer::from_value(value).expect("the defaults are an object")
        })
    }

    /// A copy of [`Layer::defaults_static`].
    pub fn defaults() -> Self {
        Self::defaults_static().clone()
    }

    /// Lays `over` over this layer.
    pub(crate) fn take_in(&mut self, over: &Layer) {
        merge_into(&mut self.tree, &over.tree);
        for (language, tree) in &over.overrides {
            match self.overrides.iter_mut().find(|(l, _)| l == language) {
                Some((_, there)) => merge_into(there, tree),
                None => self.overrides.push((language.clone(), tree.clone())),
            }
        }
    }

    /// The layer as a settings file says it: a `[language]` key for each override.
    pub(crate) fn to_settings(&self) -> Map<String, Value> {
        let mut all = self.tree.clone();
        for (language, tree) in &self.overrides {
            all.insert(format!("[{language}]"), Value::Object(tree.clone()));
        }
        all
    }

    /// The layer as one JSON value, `{"tree": {...}, "overrides": {"<language>": {...}}}`, for
    /// tools and golden tests.
    pub fn to_value(&self) -> Value {
        let overrides: Map<String, Value> = self
            .overrides
            .iter()
            .map(|(lang, tree)| (lang.clone(), Value::Object(tree.clone())))
            .collect();
        json!({ "tree": self.tree, "overrides": overrides })
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        lookup(&self.tree, key)
    }

    pub(crate) fn get_override(&self, language: &str, key: &str) -> Option<&Value> {
        self.overrides
            .iter()
            .find(|(l, _)| l == language)
            .and_then(|(_, t)| lookup(t, key))
    }
}

/// `"[rust]"` → `["rust"]`, `"[markdown][plaintext]"` → both; anything else → `None`.
fn override_ids(key: &str) -> Option<Vec<String>> {
    let rest = key.strip_prefix('[')?.strip_suffix(']')?;
    let ids: Vec<String> = rest.split("][").map(str::to_string).collect();
    ids.iter()
        .all(|id| !id.is_empty() && !id.contains(['[', ']']))
        .then_some(ids)
}

fn insert_dotted(tree: &mut Map<String, Value>, key: &str, value: Value) {
    let mut node = tree;
    let mut parts = key.split('.').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            match (node.get_mut(part), value) {
                (Some(Value::Object(existing)), Value::Object(new)) => merge_into(existing, &new),
                (_, value) => {
                    node.insert(part.to_string(), value);
                }
            }
            return;
        }
        let entry = node
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        node = entry.as_object_mut().expect("just made an object");
    }
}

/// VS Code `ConfigurationModel.merge`: objects merge key by key, everything else replaces.
fn merge_into(target: &mut Map<String, Value>, source: &Map<String, Value>) {
    for (k, v) in source {
        match (target.get_mut(k), v) {
            (Some(Value::Object(t)), Value::Object(s)) => merge_into(t, s),
            _ => {
                target.insert(k.clone(), v.clone());
            }
        }
    }
}

fn lookup<'a>(tree: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut parts = key.split('.');
    let mut node = tree.get(parts.next()?)?;
    for part in parts {
        node = node.as_object()?.get(part)?;
    }
    Some(node)
}

/// `key` merged over `layers` (lowest precedence first), then over the `language`
/// overrides of every layer.
pub(crate) fn merged_value_for(
    layers: &[&Layer],
    key: &str,
    language: Option<&str>,
) -> Option<Value> {
    let mut out: Option<Value> = None;
    let mut apply = |v: &Value| match (&mut out, v) {
        (Some(Value::Object(t)), Value::Object(s)) => merge_into(t, s),
        _ => out = Some(v.clone()),
    };
    for l in layers {
        if let Some(v) = l.get(key) {
            apply(v);
        }
    }
    if let Some(lang) = language {
        for l in layers {
            if let Some(v) = l.get_override(lang, key) {
                apply(v);
            }
        }
    }
    out
}

pub(crate) fn merged_value(layers: &[&Layer], key: &str) -> Option<Value> {
    merged_value_for(layers, key, None)
}
