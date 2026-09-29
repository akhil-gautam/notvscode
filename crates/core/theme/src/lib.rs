//! VS Code theme model: workbench colors + TextMate token rules, imported from theme JSON.
mod color;
mod import;
mod registry;
mod scopes;

pub use color::Rgba;
pub use registry::{ColorRegistry, RegistryType};
pub use scopes::{known_captures, scopes_for_capture};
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

    /// Style for a syntax capture name (see [`scopes_for_capture`]).
    pub fn style_for_capture(&self, capture: &str) -> TokenStyle {
        self.style_for_scopes(scopes_for_capture(capture))
    }

    /// Malformed colors and token rules that were skipped (with a warning) while importing
    /// this theme and its includes.
    pub fn skipped_entries(&self) -> usize {
        self.skipped
    }

    /// Style for a token, resolved per property like vscode-textmate's theme trie: the
    /// foreground comes from the most specific rule that sets a foreground, and the font style
    /// from the most specific rule that sets a `fontStyle`, so a fontStyle-only rule keeps a
    /// less specific rule's color. A selector matches when its dot-segments are a prefix of a
    /// given scope's segments; more segments is more specific, and ties go to the later rule.
    /// Scope-less rules match every token with the lowest specificity. Multi-part selectors
    /// ("source.rust entity.name") match on their last part only (v1).
    pub fn style_for_scopes(&self, scopes: &[&str]) -> TokenStyle {
        let mut fg: Option<((usize, usize), Rgba)> = None;
        let mut font: Option<((usize, usize), TokenStyle)> = None;
        for (ix, rule) in self.token_rules.iter().enumerate() {
            let depth = rule
                .scopes
                .iter()
                .filter_map(|sel| selector_depth(sel, scopes))
                .max();
            let Some(depth) = depth else { continue };
            let rank = (depth, ix);
            if let Some(c) = rule.style.foreground
                && fg.is_none_or(|(r, _)| rank >= r)
            {
                fg = Some((rank, c));
            }
            if rule.sets_font_style && font.is_none_or(|(r, _)| rank >= r) {
                font = Some((rank, rule.style));
            }
        }
        let font = font.map(|(_, s)| s).unwrap_or_default();
        TokenStyle {
            foreground: fg.map(|(_, c)| c),
            bold: font.bold,
            italic: font.italic,
            underline: font.underline,
        }
    }
}

/// Specificity of `selector` for the best of `scopes`: its segment count when it is a
/// dot-prefix of a scope, 0 for the scope-less default, `None` when it does not match.
fn selector_depth(selector: &str, scopes: &[&str]) -> Option<usize> {
    let sel = selector.rsplit(' ').next().unwrap_or(selector);
    if sel.is_empty() {
        return Some(0);
    }
    let sel_segs: Vec<&str> = sel.split('.').collect();
    scopes
        .iter()
        .filter(|scope| {
            let segs: Vec<&str> = scope.split('.').collect();
            segs.len() >= sel_segs.len() && segs[..sel_segs.len()] == sel_segs[..]
        })
        .map(|_| sel_segs.len())
        .max()
}
