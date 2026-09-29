//! VS Code theme model: workbench colors + TextMate token rules, imported from theme JSON.
mod color;
mod import;
mod scopes;

pub use color::Rgba;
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
    pub scopes: Vec<String>,
    pub style: TokenStyle,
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
    colors: HashMap<String, Rgba>,
    token_rules: Vec<TokenRule>,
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
        import::load(name, json, resolve_include, &mut HashSet::new())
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

    pub fn color(&self, key: &str) -> Option<Rgba> {
        self.colors.get(key).copied()
    }

    pub fn color_or(&self, key: &str, fallback: Rgba) -> Rgba {
        self.color(key).unwrap_or(fallback)
    }

    /// Style for a syntax capture name (see [`scopes_for_capture`]).
    pub fn style_for_capture(&self, capture: &str) -> TokenStyle {
        self.style_for_scopes(scopes_for_capture(capture))
    }

    /// Best rule for a token: a rule selector matches if its dot-segments are a prefix of
    /// any given scope's segments. Deeper selector wins; ties go to the later rule.
    /// Multi-part selectors ("source.rust entity.name") match on their last part only (v1).
    pub fn style_for_scopes(&self, scopes: &[&str]) -> TokenStyle {
        let mut best: Option<(usize, usize, &TokenStyle)> = None; // (depth, rule index, style)
        for (ix, rule) in self.token_rules.iter().enumerate() {
            for sel in &rule.scopes {
                let sel = sel.rsplit(' ').next().unwrap_or(sel);
                let sel_segs: Vec<&str> = sel.split('.').collect();
                for scope in scopes {
                    let segs: Vec<&str> = scope.split('.').collect();
                    if segs.len() >= sel_segs.len() && segs[..sel_segs.len()] == sel_segs[..] {
                        let cand = (sel_segs.len(), ix, &rule.style);
                        if best.is_none_or(|b| (cand.0, cand.1) >= (b.0, b.1)) {
                            best = Some(cand);
                        }
                    }
                }
            }
        }
        best.map(|b| *b.2).unwrap_or_default()
    }
}
