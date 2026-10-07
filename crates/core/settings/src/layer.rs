//! One settings file as VS Code's configuration model holds it: a tree built from dotted
//! keys, plus `[language]` override blocks.
use serde_json::{Map, Value, json};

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

    /// VS Code's defaults for every setting notvscode reads (macOS values).
    pub fn defaults() -> Self {
        let mut defaults = json!({
            "editor.fontFamily": "Menlo, Monaco, 'Courier New', monospace",
            "editor.fontSize": 12,
            "editor.lineHeight": 0,
            "editor.tabSize": 4,
            "editor.insertSpaces": true,
            "editor.detectIndentation": true,
            "editor.wordWrap": "off",
            "editor.wordWrapColumn": 80,
            "editor.minimap.enabled": true,
            "editor.minimap.renderCharacters": true,
            "editor.minimap.maxColumn": 120,
            "editor.minimap.scale": 1,
            "editor.minimap.showSlider": "mouseover",
            "editor.bracketPairColorization.enabled": true,
            "editor.bracketPairColorization.independentColorPoolPerBracketType": false,
            "editor.guides.indentation": true,
            "editor.guides.highlightActiveIndentation": true,
            "editor.renderWhitespace": "selection",
            "editor.cursorBlinking": "blink",
            "editor.formatOnSave": false,
            "editor.quickSuggestions": {"other": "on", "comments": "off", "strings": "off"},
            "editor.quickSuggestionsDelay": 10,
            "editor.suggestOnTriggerCharacters": true,
            "editor.acceptSuggestionOnCommitCharacter": true,
            "editor.acceptSuggestionOnEnter": "on",
            "editor.suggest.insertMode": "insert",
            "editor.suggest.filterGraceful": true,
            "editor.suggest.matchOnWordStartOnly": true,
            "editor.hover.enabled": "on",
            "editor.hover.delay": 300,
            "editor.hover.sticky": true,
            "editor.hover.hidingDelay": 300,
            "editor.hover.above": true,
            "editor.parameterHints.enabled": true,
            "editor.parameterHints.cycle": true,
            "editor.lightbulb.enabled": "onCode",
            "editor.codeActionWidget.showHeaders": true,
            "editor.occurrencesHighlight": "singleFile",
            "editor.occurrencesHighlightDelay": 0,
            "editor.semanticHighlighting.enabled": "configuredByTheme",
            "workbench.colorTheme": "Dark 2026",
            "workbench.iconTheme": "vs-seti",
            "workbench.sash.hoverDelay": 300,
            "workbench.editor.preventPinnedEditorClose": "keyboardAndMouse",
            "workbench.editor.enablePreview": true,
            "workbench.editor.restoreEditors": true,
            "workbench.editor.restoreViewState": true,
            "workbench.editor.closeOnFileDelete": false,
            "workbench.editor.decorations.colors": true,
            "workbench.editor.decorations.badges": true,
            "window.restoreWindows": "all",
            "window.restoreFullscreen": false,
            "files.autoSave": "off",
            "files.autoSaveDelay": 1000,
            "files.refactoring.autoSave": true,
            "files.eol": "auto",
            "files.exclude": {
                "**/.git": true,
                "**/.svn": true,
                "**/.hg": true,
                "**/.jj": true,
                "**/.DS_Store": true,
                "**/Thumbs.db": true
            },
            "files.watcherExclude": {
                ".git/objects/**": true,
                ".git/subtree-cache/**": true,
                ".hg/store/**": true,
                "*/.git/objects/**": true,
                "*/.git/subtree-cache/**": true,
                "*/.hg/store/**": true
            },
            "search.exclude": {
                "**/node_modules": true,
                "**/bower_components": true,
                "**/*.code-search": true
            },
            "search.useIgnoreFiles": true,
            "search.searchOnTypeDebouncePeriod": 300,
            "explorer.excludeGitIgnore": false,
            "explorer.autoReveal": true,
            "diffEditor.renderSideBySide": true,
            "diffEditor.ignoreTrimWhitespace": true,
            "git.enableSmartCommit": false,
            "git.suggestSmartCommit": true,
            "git.promptToSaveFilesBeforeCommit": "always",
            "git.showReferenceDetails": true,
            "security.workspace.trust.enabled": true,
            "security.workspace.trust.startupPrompt": "never",
            "security.workspace.trust.banner": "untilDismissed",
            "security.workspace.trust.untrustedFiles": "prompt",
            "security.workspace.trust.emptyWindow": true,
            "terminal.integrated.allowInUntrustedWorkspace": false
        });
        // Language defaults: the workbench's `registerDefaultConfigurations` and the
        // built-in extensions' `configurationDefaults` (1.139.1), merged per language.
        let languages = json!({
            "[plaintext]": {
                "editor.unicodeHighlight.ambiguousCharacters": false,
                "editor.unicodeHighlight.invisibleCharacters": false
            },
            "[markdown]": {
                "editor.wordWrap": "on",
                "editor.quickSuggestions": {"comments": "off", "strings": "off", "other": "off"},
                "editor.unicodeHighlight.ambiguousCharacters": false,
                "editor.unicodeHighlight.invisibleCharacters": false,
                "diffEditor.ignoreTrimWhitespace": false
            },
            "[go]": {"editor.insertSpaces": false},
            "[makefile]": {"editor.insertSpaces": false},
            "[shellscript]": {"files.eol": "\n", "editor.defaultColorDecorators": "never"},
            "[yaml]": {
                "editor.insertSpaces": true,
                "editor.tabSize": 2,
                "editor.autoIndent": "advanced",
                "diffEditor.ignoreTrimWhitespace": false,
                "editor.defaultColorDecorators": "never",
                "editor.quickSuggestions": {"strings": "on"}
            },
            "[dockercompose]": {
                "editor.insertSpaces": true,
                "editor.tabSize": 2,
                "editor.autoIndent": "advanced"
            },
            "[prompt][instructions][chatagent][skill]": {
                "editor.insertSpaces": true,
                "editor.tabSize": 2,
                "editor.autoIndent": "advanced",
                "editor.unicodeHighlight.ambiguousCharacters": false,
                "editor.unicodeHighlight.invisibleCharacters": false,
                "diffEditor.ignoreTrimWhitespace": false,
                "editor.wordWrap": "on",
                "editor.quickSuggestions": {"comments": "off", "strings": "on", "other": "on"},
                "editor.wordBasedSuggestions": "off"
            },
            "[git-commit]": {
                "editor.rulers": [50, 72],
                "editor.wordWrap": "off",
                "workbench.editor.restoreViewState": false
            },
            "[git-rebase]": {"workbench.editor.restoreViewState": false},
            "[clojure][fsharp][jade]": {"diffEditor.ignoreTrimWhitespace": false},
            "[coffeescript][python]": {
                "diffEditor.ignoreTrimWhitespace": false,
                "editor.defaultColorDecorators": "never"
            },
            "[julia][ruby]": {"editor.defaultColorDecorators": "never"},
            "[csharp][javascript]": {"editor.maxTokenizationLineLength": 2500},
            "[css][scss][less][html][handlebars]": {"editor.suggest.insertMode": "replace"},
            "[json][jsonc][snippets]": {
                "editor.quickSuggestions": {"strings": true},
                "editor.suggest.insertMode": "replace"
            },
            "[dockerfile]": {"editor.quickSuggestions": {"strings": true}},
            "[search-result]": {"editor.lineNumbers": "off"}
        });
        if let (Value::Object(d), Value::Object(l)) = (&mut defaults, languages) {
            d.extend(l);
        }
        if let (Value::Object(all), Value::Object(terminal)) =
            (&mut defaults, crate::terminal::defaults())
        {
            all.extend(terminal);
        }
        if let Value::Object(all) = &mut defaults {
            all.extend(crate::display_settings::defaults());
        }
        Self::from_value(defaults).expect("defaults are an object")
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
