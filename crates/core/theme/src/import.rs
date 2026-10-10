//! VS Code theme JSON → [`Theme`]. Lenient like VS Code: a malformed color or token rule is
//! skipped with a warning (and counted in [`Theme::skipped_entries`]); only unreadable JSON,
//! a missing or cyclic include, or a too-deep include chain fail the whole theme.
use crate::{Rgba, Theme, ThemeError, ThemeKind, TokenRule, TokenStyle};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// Maximum number of nested `include`s followed before giving up.
const MAX_INCLUDE_DEPTH: usize = 16;

pub(crate) fn load(
    name: &str,
    json: &str,
    resolve_include: &dyn Fn(&str) -> Option<String>,
    visiting: &mut HashSet<String>,
) -> Result<Theme, ThemeError> {
    if !visiting.insert(name.to_string()) {
        return Err(ThemeError::CyclicInclude(name.to_string()));
    }
    // `visiting` holds exactly the chain of includes currently being loaded, so its size is
    // the nesting depth.
    if visiting.len() > MAX_INCLUDE_DEPTH {
        return Err(ThemeError::IncludeTooDeep(name.to_string()));
    }
    let cleaned = nv_jsonc::strip_comments(json);
    let root: Value =
        serde_json::from_str(&cleaned).map_err(|e| ThemeError::Json(e.to_string()))?;
    let Value::Object(raw) = root else {
        return Err(ThemeError::Json("theme is not a JSON object".into()));
    };

    let mut theme = match raw.get("include") {
        Some(Value::String(inc)) => {
            let text =
                resolve_include(inc).ok_or_else(|| ThemeError::MissingInclude(inc.clone()))?;
            load(inc, &text, resolve_include, visiting)?
        }
        other => {
            let mut t = Theme {
                name: name.to_string(),
                kind: ThemeKind::Dark,
                colors: HashMap::new(),
                defaults: HashMap::new(),
                token_rules: Vec::new(),
                capture_styles: [TokenStyle::default(); crate::CAPTURE_COUNT],
                default_style: TokenStyle::default(),
                kind_declared: false,
                skipped: 0,
                semantic_highlighting: None,
                semantic_rules: Vec::new(),
            };
            if other.is_some_and(|v| !v.is_null()) {
                skip(&mut t, name, "`include` is not a string");
            }
            t
        }
    };
    theme.name = name.to_string();
    if let Some(kind) = raw.get("type").and_then(Value::as_str) {
        theme.kind = ThemeKind::from_type(kind).unwrap_or(ThemeKind::Dark);
        theme.kind_declared = true;
    }
    match raw.get("colors") {
        None | Some(Value::Null) => {}
        Some(Value::Object(colors)) => load_colors(&mut theme, name, colors),
        Some(_) => skip(&mut theme, name, "`colors` is not an object"),
    }
    // Upstream VS Code theme files no longer carry a `type` field (it lives in the extension
    // manifest), so when nothing in the chain declares one, infer it from the editor background.
    if !theme.kind_declared
        && let Some(bg) = theme.colors.get("editor.background")
    {
        let luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
        theme.kind = if luma > 0.5 {
            ThemeKind::Light
        } else {
            ThemeKind::Dark
        };
    }
    match raw.get("tokenColors") {
        None | Some(Value::Null) => {}
        Some(Value::Array(rules)) => {
            for rule in rules {
                load_rule(&mut theme, name, rule);
            }
        }
        // VS Code also accepts a path to a .tmTheme / .json file here.
        Some(Value::String(path)) => skip(
            &mut theme,
            name,
            &format!("`tokenColors` file `{path}` is not supported"),
        ),
        Some(_) => skip(&mut theme, name, "`tokenColors` is not an array"),
    }
    match raw.get("semanticHighlighting") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(b)) => theme.semantic_highlighting = Some(*b),
        Some(_) => skip(&mut theme, name, "`semanticHighlighting` is not a boolean"),
    }
    match raw.get("semanticTokenColors") {
        None | Some(Value::Null) => {}
        Some(Value::Object(rules)) => {
            let skipped = crate::semantic::read_rules(rules, &mut theme.semantic_rules);
            for _ in 0..skipped {
                skip(&mut theme, name, "malformed `semanticTokenColors` entry");
            }
        }
        Some(_) => skip(&mut theme, name, "`semanticTokenColors` is not an object"),
    }
    visiting.remove(name);
    Ok(theme)
}

fn skip(theme: &mut Theme, file: &str, what: &str) {
    tracing::warn!(theme = file, "skipping theme entry: {what}");
    theme.skipped += 1;
}

fn load_colors(theme: &mut Theme, file: &str, colors: &Map<String, Value>) {
    for (key, value) in colors {
        match value {
            // VS Code: "default" drops an inherited value so the registry default applies.
            Value::String(s) if s == "default" => {
                theme.colors.remove(key);
            }
            Value::String(s) => match Rgba::parse(s) {
                Some(c) => {
                    theme.colors.insert(key.clone(), c);
                }
                None => skip(theme, file, &format!("color `{key}`: `{s}` is not a color")),
            },
            other => skip(
                theme,
                file,
                &format!("color `{key}`: {other} is not a string"),
            ),
        }
    }
}

/// Selectors of one rule. A scope that is neither a string nor an array (missing, null, a
/// number…), or a selector that is empty after trimming, is the theme's default for every
/// token (`""`), as in vscode-textmate's `parseTheme`
/// (`i = Array.isArray(o.scope) ? o.scope : [""]`). A non-string item of a scope array is
/// skipped (vscode-textmate would throw on it).
fn selectors(theme: &mut Theme, file: &str, scope: Option<&Value>) -> Vec<String> {
    let split = |s: &str| -> Vec<String> {
        s.trim_matches(',')
            .split(',')
            .map(|x| x.trim().to_string())
            .collect()
    };
    match scope {
        Some(Value::String(s)) => split(s),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    Value::String(s) => out.extend(split(s)),
                    other => skip(
                        theme,
                        file,
                        &format!("token rule scope item {other} is not a string"),
                    ),
                }
            }
            out
        }
        _ => vec![String::new()],
    }
}

fn load_rule(theme: &mut Theme, file: &str, rule: &Value) {
    let Value::Object(rule) = rule else {
        return skip(theme, file, "token rule is not an object");
    };
    let settings = match rule.get("settings") {
        Some(Value::Object(s)) => s,
        _ => return skip(theme, file, "token rule has no `settings` object"),
    };
    let foreground = match settings.get("foreground") {
        None | Some(Value::Null) => None,
        // An empty foreground is no foreground (vscode-textmate only takes a valid hex color).
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::String(s)) => {
            let c = Rgba::parse(s);
            if c.is_none() {
                skip(
                    theme,
                    file,
                    &format!("token foreground `{s}` is not a color"),
                );
            }
            c
        }
        Some(other) => {
            skip(
                theme,
                file,
                &format!("token foreground {other} is not a string"),
            );
            None
        }
    };
    // An absent fontStyle leaves bold/italic/underline to less specific rules; any string,
    // even "", sets all three.
    let font_style = match settings.get("fontStyle") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(other) => {
            skip(
                theme,
                file,
                &format!("token fontStyle {other} is not a string"),
            );
            None
        }
    };
    let fs = font_style.unwrap_or_default();
    let style = TokenStyle {
        foreground,
        bold: fs.contains("bold"),
        italic: fs.contains("italic"),
        underline: fs.contains("underline"),
    };
    let scopes = selectors(theme, file, rule.get("scope"));
    theme.token_rules.push(TokenRule {
        scopes,
        style,
        sets_font_style: font_style.is_some(),
    });
}
