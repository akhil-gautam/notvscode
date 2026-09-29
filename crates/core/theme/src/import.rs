use crate::{Rgba, Theme, ThemeError, ThemeKind, TokenRule, TokenStyle};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RawTheme {
    #[serde(rename = "type")]
    kind: Option<String>,
    include: Option<String>,
    #[serde(default)]
    colors: HashMap<String, String>,
    #[serde(default)]
    token_colors: Vec<RawTokenRule>,
}

#[derive(Deserialize)]
struct RawTokenRule {
    scope: Option<Scope>,
    #[serde(default)]
    settings: RawSettings,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Scope {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RawSettings {
    foreground: Option<String>,
    font_style: Option<String>,
}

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
    let raw: RawTheme =
        serde_json::from_str(&cleaned).map_err(|e| ThemeError::Json(e.to_string()))?;

    let mut theme = match &raw.include {
        Some(inc) => {
            let text =
                resolve_include(inc).ok_or_else(|| ThemeError::MissingInclude(inc.clone()))?;
            load(inc, &text, resolve_include, visiting)?
        }
        None => Theme {
            name: name.to_string(),
            kind: ThemeKind::Dark,
            colors: HashMap::new(),
            defaults: HashMap::new(),
            token_rules: Vec::new(),
            kind_declared: false,
        },
    };
    theme.name = name.to_string();
    if let Some(kind) = raw.kind.as_deref() {
        theme.kind = if kind.eq_ignore_ascii_case("light") || kind.eq_ignore_ascii_case("hc-light")
        {
            ThemeKind::Light
        } else {
            ThemeKind::Dark
        };
        theme.kind_declared = true;
    }
    for (k, v) in raw.colors {
        if v == "default" {
            // VS Code: "default" drops an inherited value so the registry default applies.
            theme.colors.remove(&k);
        } else if let Some(c) = Rgba::parse(&v) {
            theme.colors.insert(k, c);
        }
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
    for rule in raw.token_colors {
        let scopes: Vec<String> = match rule.scope {
            None => continue,
            Some(Scope::One(s)) => s
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
            Some(Scope::Many(v)) => v
                .into_iter()
                .flat_map(|s| {
                    s.split(',')
                        .map(|x| x.trim().to_string())
                        .collect::<Vec<_>>()
                })
                .filter(|x| !x.is_empty())
                .collect(),
        };
        let fs = rule.settings.font_style.unwrap_or_default();
        let style = TokenStyle {
            foreground: rule.settings.foreground.as_deref().and_then(Rgba::parse),
            bold: fs.contains("bold"),
            italic: fs.contains("italic"),
            underline: fs.contains("underline"),
        };
        theme.token_rules.push(TokenRule { scopes, style });
    }
    visiting.remove(name);
    Ok(theme)
}
