//! VS Code theme model: workbench colors + TextMate token rules, imported from theme JSON.
mod color;
mod import;
mod registry;
mod scopes;

pub use color::Rgba;
pub use registry::{ColorRegistry, RegistryType};
pub use scopes::{CAPTURE_COUNT, known_captures, scopes_for_capture};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TokenStyle {
    pub foreground: Option<Rgba>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug)]
pub struct TokenRule {
    /// Selectors; `""` is the theme's default for every token (a rule without `scope`).
    pub scopes: Vec<String>,
    pub style: TokenStyle,
    /// False when the rule has no `fontStyle`: its bold/italic/underline are not meant to
    /// override a less specific rule's.
    pub sets_font_style: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ThemeError {
    #[error("theme JSON error: {0}")]
    Json(String),
    #[error("missing include `{0}`")]
    MissingInclude(String),
    #[error("cyclic include at `{0}`")]
    CyclicInclude(String),
    #[error("include chain too deep at `{0}`")]
    IncludeTooDeep(String),
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: String,
    pub kind: ThemeKind,
    /// True when a `type` field was seen somewhere in the include chain.
    kind_declared: bool,
    /// Colors the theme (or its include chain) sets itself.
    colors: HashMap<String, Rgba>,
    /// Registry defaults for every other id, resolved against `colors` once at load.
    defaults: HashMap<String, Rgba>,
    token_rules: Vec<TokenRule>,
    /// `style_for_scopes` of every capture's scopes, in [`known_captures`] order, resolved once
    /// at load so the per-span lookup allocates nothing.
    capture_styles: [TokenStyle; CAPTURE_COUNT],
    /// Style of a token with no known scope (the scope-less rules only).
    default_style: TokenStyle,
    /// Malformed entries skipped during import, including the include chain.
    skipped: usize,
}

const EMBEDDED: &[(&str, &str)] = &[
    (
        "./2026-dark.json",
        include_str!("../../../../assets/themes/2026-dark.json"),
    ),
    (
        "./2026-light.json",
        include_str!("../../../../assets/themes/2026-light.json"),
    ),
    (
        "./dark_modern.json",
        include_str!("../../../../assets/themes/dark_modern.json"),
    ),
    (
        "./dark_plus.json",
        include_str!("../../../../assets/themes/dark_plus.json"),
    ),
    (
        "./dark_vs.json",
        include_str!("../../../../assets/themes/dark_vs.json"),
    ),
    (
        "./light_modern.json",
        include_str!("../../../../assets/themes/light_modern.json"),
    ),
    (
        "./light_plus.json",
        include_str!("../../../../assets/themes/light_plus.json"),
    ),
    (
        "./light_vs.json",
        include_str!("../../../../assets/themes/light_vs.json"),
    ),
];

fn embedded(name: &str) -> Option<String> {
    EMBEDDED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| s.to_string())
}

impl Theme {
    pub fn from_json(
        name: &str,
        json: &str,
        resolve_include: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Theme, ThemeError> {
        let mut theme = import::load(name, json, resolve_include, &mut HashSet::new())?;
        theme.defaults = ColorRegistry::builtin().resolve_all(&theme.colors, theme.registry_type());
        for (ix, capture) in known_captures().enumerate() {
            theme.capture_styles[ix] = theme.style_for_scopes(scopes_for_capture(capture));
        }
        theme.default_style = theme.style_for_scopes(&[]);
        Ok(theme)
    }

    /// Registry column for this theme's defaults. High-contrast themes import as Dark or
    /// Light in v1, so they get those columns.
    pub fn registry_type(&self) -> RegistryType {
        match self.kind {
            ThemeKind::Dark => RegistryType::Dark,
            ThemeKind::Light => RegistryType::Light,
        }
    }

    /// True when the theme (or its include chain) sets `key` itself.
    pub fn defines(&self, key: &str) -> bool {
        self.colors.contains_key(key)
    }

    /// VS Code's default dark theme since 1.139 ("Dark 2026"; includes Dark Modern).
    pub fn dark_2026() -> Theme {
        Self::from_json(
            "Dark 2026",
            embedded("./2026-dark.json").unwrap().as_str(),
            &embedded,
        )
        .expect("embedded Dark 2026 theme is valid")
    }

    /// VS Code's default light theme since 1.139 ("Light 2026"; includes Light Modern).
    pub fn light_2026() -> Theme {
        Self::from_json(
            "Light 2026",
            embedded("./2026-light.json").unwrap().as_str(),
            &embedded,
        )
        .expect("embedded Light 2026 theme is valid")
    }

    pub fn dark_modern() -> Theme {
        Self::from_json(
            "Dark Modern",
            embedded("./dark_modern.json").unwrap().as_str(),
            &embedded,
        )
        .expect("embedded Dark Modern theme is valid")
    }

    pub fn light_modern() -> Theme {
        Self::from_json(
            "Light Modern",
            embedded("./light_modern.json").unwrap().as_str(),
            &embedded,
        )
        .expect("embedded Light Modern theme is valid")
    }

    /// The theme's own color for `key`, else the color registry's default for this theme
    /// type. `None` for unregistered ids and ids whose default is unset (VS Code: undefined).
    pub fn color(&self, key: &str) -> Option<Rgba> {
        self.colors
            .get(key)
            .or_else(|| self.defaults.get(key))
            .copied()
    }

    pub fn color_or(&self, key: &str, fallback: Rgba) -> Rgba {
        self.color(key).unwrap_or(fallback)
    }

    /// Style for a syntax capture name (see [`scopes_for_capture`]), precomputed at load.
    pub fn style_for_capture(&self, capture: &str) -> TokenStyle {
        known_captures()
            .position(|c| c == capture)
            .map_or(self.default_style, |ix| self.capture_styles[ix])
    }

    /// Malformed colors and token rules that were skipped (with a warning) while importing
    /// this theme and its includes.
    pub fn skipped_entries(&self) -> usize {
        self.skipped
    }

    /// Style for a token, resolved per property like vscode-textmate's theme trie and scope
    /// stack. `scopes` go most specific first (the leaf scope, then its parents). For each
    /// property, the first scope that some rule setting that property matches decides, and
    /// among the rules matching it the most specific selector wins (ties: the later rule). So
    /// a fontStyle-only rule keeps a less specific rule's color, and a rule on the leaf beats
    /// a deeper rule on a parent. Scope-less rules come last, for every token. A selector
    /// matches when its dot-segments are a prefix of the scope's segments. Multi-part
    /// selectors ("source.rust entity.name") match on their last part only (v1).
    pub fn style_for_scopes(&self, scopes: &[&str]) -> TokenStyle {
        let best = |scope: Option<&str>, wants: &dyn Fn(&TokenRule) -> bool| {
            let mut best: Option<((usize, usize), &TokenRule)> = None;
            for (ix, rule) in self.token_rules.iter().enumerate() {
                if !wants(rule) {
                    continue;
                }
                let depth = rule
                    .scopes
                    .iter()
                    .filter_map(|sel| selector_depth(sel, scope))
                    .max();
                if let Some(depth) = depth
                    && best.is_none_or(|(r, _)| (depth, ix) >= r)
                {
                    best = Some(((depth, ix), rule));
                }
            }
            best.map(|(_, rule)| rule)
        };
        let resolve = |wants: &dyn Fn(&TokenRule) -> bool| {
            scopes
                .iter()
                .find_map(|scope| best(Some(scope), wants))
                .or_else(|| best(None, wants))
        };
        let fg = resolve(&|r| r.style.foreground.is_some()).and_then(|r| r.style.foreground);
        let font = resolve(&|r| r.sets_font_style)
            .map(|r| r.style)
            .unwrap_or_default();
        TokenStyle {
            foreground: fg,
            bold: font.bold,
            italic: font.italic,
            underline: font.underline,
        }
    }
}

/// Specificity of `selector` for `scope`: its segment count when it is a dot-prefix of the
/// scope, `None` when it does not match. The scope-less default (`""`) matches only when
/// `scope` is `None` (the last-resort lookup), with depth 0.
fn selector_depth(selector: &str, scope: Option<&str>) -> Option<usize> {
    let sel = selector.rsplit(' ').next().unwrap_or(selector);
    match scope {
        None => sel.is_empty().then_some(0),
        Some(_) if sel.is_empty() => None,
        Some(scope) => {
            let prefix = scope
                .strip_prefix(sel)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
            prefix.then(|| sel.split('.').count())
        }
    }
}
