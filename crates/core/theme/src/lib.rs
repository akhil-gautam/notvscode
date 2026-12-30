//! VS Code theme model: workbench colors + TextMate token rules, imported from theme JSON.
mod color;
mod import;
mod pack;
mod registry;
mod scopes;
mod semantic;
mod user;

pub use color::Rgba;
pub use pack::{
    FIELDS, PACKS, Pack, Palette, UserPack, Variant, contrast, ink_on, pack_of, palette_of,
    read_pack, template, theme_json,
};
pub use registry::{ColorRegistry, RegistryType};
pub use scopes::{CAPTURE_COUNT, known_captures, scopes_for_capture};
pub use semantic::SemanticStyle;
use std::collections::{HashMap, HashSet};
pub use user::{
    FileContents, ThemeFile, UserThemeEntry, list_user_themes, load_theme_file, load_user_theme,
    looks_like_theme, read_theme_file, read_theme_text,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    Light,
    HighContrastDark,
    HighContrastLight,
}

/// The group the Color Theme picker puts a theme in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeCategory {
    Light,
    Dark,
    HighContrast,
}

impl ThemeKind {
    /// The kind of a package.json `uiTheme`: `vs`, `vs-dark`, `hc-black` or `hc-light`.
    pub fn from_ui_theme(ui_theme: &str) -> Option<ThemeKind> {
        match ui_theme {
            "vs" => Some(ThemeKind::Light),
            "vs-dark" => Some(ThemeKind::Dark),
            "hc-black" => Some(ThemeKind::HighContrastDark),
            "hc-light" => Some(ThemeKind::HighContrastLight),
            _ => None,
        }
    }

    /// The kind a theme file's `type` names: `dark`, `light`, `hc` or `hcLight` (also the
    /// `hc-black` / `hc-light` spellings).
    pub fn from_type(kind: &str) -> Option<ThemeKind> {
        match kind.to_ascii_lowercase().as_str() {
            "dark" | "vs-dark" => Some(ThemeKind::Dark),
            "light" | "vs" => Some(ThemeKind::Light),
            "hc" | "hc-black" => Some(ThemeKind::HighContrastDark),
            "hclight" | "hc-light" => Some(ThemeKind::HighContrastLight),
            _ => None,
        }
    }

    pub fn category(self) -> ThemeCategory {
        match self {
            ThemeKind::Light => ThemeCategory::Light,
            ThemeKind::Dark => ThemeCategory::Dark,
            ThemeKind::HighContrastDark | ThemeKind::HighContrastLight => {
                ThemeCategory::HighContrast
            }
        }
    }

    /// A light background: the light and the high contrast light themes.
    pub fn is_light(self) -> bool {
        matches!(self, ThemeKind::Light | ThemeKind::HighContrastLight)
    }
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
    #[error("cannot read theme file: {0}")]
    Read(String),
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
    /// `semanticHighlighting`, the last file in the include chain that sets it deciding.
    semantic_highlighting: Option<bool>,
    /// `semanticTokenColors`, included files' first.
    semantic_rules: Vec<semantic::SemanticRule>,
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
    (
        "./hc_black.json",
        include_str!("../../../../assets/themes/hc_black.json"),
    ),
    (
        "./hc_light.json",
        include_str!("../../../../assets/themes/hc_light.json"),
    ),
    (
        "./abyss-color-theme.json",
        include_str!("../../../../assets/themes/abyss-color-theme.json"),
    ),
    (
        "./kimbie-dark-color-theme.json",
        include_str!("../../../../assets/themes/kimbie-dark-color-theme.json"),
    ),
    (
        "./monokai-color-theme.json",
        include_str!("../../../../assets/themes/monokai-color-theme.json"),
    ),
    (
        "./dimmed-monokai-color-theme.json",
        include_str!("../../../../assets/themes/dimmed-monokai-color-theme.json"),
    ),
    (
        "./quietlight-color-theme.json",
        include_str!("../../../../assets/themes/quietlight-color-theme.json"),
    ),
    (
        "./Red-color-theme.json",
        include_str!("../../../../assets/themes/Red-color-theme.json"),
    ),
    (
        "./solarized-dark-color-theme.json",
        include_str!("../../../../assets/themes/solarized-dark-color-theme.json"),
    ),
    (
        "./solarized-light-color-theme.json",
        include_str!("../../../../assets/themes/solarized-light-color-theme.json"),
    ),
    (
        "./tomorrow-night-blue-color-theme.json",
        include_str!("../../../../assets/themes/tomorrow-night-blue-color-theme.json"),
    ),
];

fn embedded(name: &str) -> Option<String> {
    EMBEDDED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| s.to_string())
}

/// A color theme VS Code ships (extension `theme-defaults`) and notvscode embeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinTheme {
    /// The `workbench.colorTheme` value (the theme's `id` in VS Code's package.json).
    pub id: &'static str,
    /// The name the Color Theme picker shows (`package.nls.json`).
    pub label: &'static str,
    pub kind: ThemeKind,
    file: &'static str,
}

/// VS Code's `rgt`: the names settings used before the themes were renamed.
fn migrated_theme_name(name: &str) -> &str {
    match name {
        "Default Dark Modern" => "Dark Modern",
        "Default Light Modern" => "Light Modern",
        "Default Dark+" => "Dark+",
        "Default Light+" => "Light+",
        "Experimental Dark" | "VS Code Dark" => "Dark 2026",
        "Experimental Light" | "VS Code Light" => "Light 2026",
        other => other,
    }
}

/// The embedded theme a `workbench.colorTheme` value names, by id or else by label, after
/// VS Code's migration of legacy names.
fn builtin_theme(id: &str) -> Option<&'static BuiltinTheme> {
    let id = migrated_theme_name(id);
    BUILTIN_THEMES
        .iter()
        .find(|b| b.id == id)
        .or_else(|| BUILTIN_THEMES.iter().find(|b| b.label == id))
}

/// The id (and so the loaded theme's name) of the embedded theme `id` names, by id or label:
/// one of VS Code's, or a half of one of our packs.
pub fn builtin_theme_id(id: &str) -> Option<&'static str> {
    builtin_theme(id)
        .map(|b| b.id)
        .or_else(|| pack_of(id).map(|(p, v)| p.id(v)))
}

const fn builtin(
    id: &'static str,
    label: &'static str,
    kind: ThemeKind,
    file: &'static str,
) -> BuiltinTheme {
    BuiltinTheme {
        id,
        label,
        kind,
        file,
    }
}

/// The embedded themes: `theme-defaults` in its package.json order, then the other bundled
/// theme extensions.
pub const BUILTIN_THEMES: [BuiltinTheme; 19] = [
    builtin(
        "Light 2026",
        "Light 2026",
        ThemeKind::Light,
        "./2026-light.json",
    ),
    builtin(
        "Dark 2026",
        "Dark 2026",
        ThemeKind::Dark,
        "./2026-dark.json",
    ),
    builtin("Dark+", "Dark+", ThemeKind::Dark, "./dark_plus.json"),
    builtin(
        "Dark Modern",
        "Dark Modern",
        ThemeKind::Dark,
        "./dark_modern.json",
    ),
    builtin("Light+", "Light+", ThemeKind::Light, "./light_plus.json"),
    builtin(
        "Light Modern",
        "Light Modern",
        ThemeKind::Light,
        "./light_modern.json",
    ),
    builtin(
        "Visual Studio Dark",
        "Dark (Visual Studio)",
        ThemeKind::Dark,
        "./dark_vs.json",
    ),
    builtin(
        "Visual Studio Light",
        "Light (Visual Studio)",
        ThemeKind::Light,
        "./light_vs.json",
    ),
    builtin(
        "Default High Contrast",
        "Dark High Contrast",
        ThemeKind::HighContrastDark,
        "./hc_black.json",
    ),
    builtin(
        "Default High Contrast Light",
        "Light High Contrast",
        ThemeKind::HighContrastLight,
        "./hc_light.json",
    ),
    builtin(
        "Abyss",
        "Abyss",
        ThemeKind::Dark,
        "./abyss-color-theme.json",
    ),
    builtin(
        "Kimbie Dark",
        "Kimbie Dark",
        ThemeKind::Dark,
        "./kimbie-dark-color-theme.json",
    ),
    builtin(
        "Monokai",
        "Monokai",
        ThemeKind::Dark,
        "./monokai-color-theme.json",
    ),
    builtin(
        "Monokai Dimmed",
        "Monokai Dimmed",
        ThemeKind::Dark,
        "./dimmed-monokai-color-theme.json",
    ),
    builtin(
        "Quiet Light",
        "Quiet Light",
        ThemeKind::Light,
        "./quietlight-color-theme.json",
    ),
    builtin("Red", "Red", ThemeKind::Dark, "./Red-color-theme.json"),
    builtin(
        "Solarized Dark",
        "Solarized Dark",
        ThemeKind::Dark,
        "./solarized-dark-color-theme.json",
    ),
    builtin(
        "Solarized Light",
        "Solarized Light",
        ThemeKind::Light,
        "./solarized-light-color-theme.json",
    ),
    builtin(
        "Tomorrow Night Blue",
        "Tomorrow Night Blue",
        ThemeKind::Dark,
        "./tomorrow-night-blue-color-theme.json",
    ),
];

/// VS Code's `workbench.colorTheme` default on a dark system.
pub const DEFAULT_THEME_ID: &str = "Dark 2026";

impl Theme {
    pub fn from_json(
        name: &str,
        json: &str,
        resolve_include: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Theme, ThemeError> {
        Self::from_json_as(name, json, resolve_include, None)
    }

    /// [`Theme::from_json`] with the kind given (a package.json `uiTheme`, a user theme's
    /// `type`) instead of read from the file; the kind picks the registry column the
    /// unset colors default from.
    pub fn from_json_as(
        name: &str,
        json: &str,
        resolve_include: &dyn Fn(&str) -> Option<String>,
        kind: Option<ThemeKind>,
    ) -> Result<Theme, ThemeError> {
        let mut theme = import::load(name, json, resolve_include, &mut HashSet::new())?;
        if let Some(kind) = kind {
            theme.kind = kind;
            theme.kind_declared = true;
        }
        theme.defaults = ColorRegistry::builtin().resolve_all(&theme.colors, theme.registry_type());
        for (ix, capture) in known_captures().enumerate() {
            theme.capture_styles[ix] = theme.style_for_scopes(scopes_for_capture(capture));
        }
        theme.default_style = theme.style_for_scopes(&[]);
        Ok(theme)
    }

    /// Registry column for this theme's defaults.
    pub fn registry_type(&self) -> RegistryType {
        match self.kind {
            ThemeKind::Dark => RegistryType::Dark,
            ThemeKind::Light => RegistryType::Light,
            ThemeKind::HighContrastDark => RegistryType::HcDark,
            ThemeKind::HighContrastLight => RegistryType::HcLight,
        }
    }

    /// True when the theme (or its include chain) sets `key` itself.
    pub fn defines(&self, key: &str) -> bool {
        self.colors.contains_key(key)
    }

    /// The embedded theme whose `workbench.colorTheme` id is `id`. VS Code also accepts a
    /// theme's label (settings written before themes had ids), so labels match too.
    pub fn builtin(id: &str) -> Option<Theme> {
        if let Some((pack, variant)) = pack_of(id) {
            return pack::load(pack.id(variant), &pack.palette(variant), variant, None).ok();
        }
        let b = builtin_theme(id)?;
        let json = embedded(b.file)?;
        match Self::from_json_as(b.id, &json, &embedded, Some(b.kind)) {
            Ok(t) => Some(t),
            Err(err) => {
                tracing::warn!(id, %err, "embedded theme failed to load");
                None
            }
        }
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

    /// The colour to draw for `key`, following CSS where a theme leaves it unset: text takes
    /// the colour around it, a fill, border or shadow draws nothing. An id the registry lacks
    /// (a misspelled one) is magenta.
    pub fn drawn_color(&self, key: &str) -> Rgba {
        if let Some(c) = self.color(key) {
            return c;
        }
        let magenta = Rgba::rgb(0xff, 0x00, 0xff);
        let clear = Rgba {
            a: 0.,
            ..Rgba::rgb(0, 0, 0)
        };
        match key {
            _ if !ColorRegistry::builtin().contains(key) => magenta,
            // High contrast: VS Code only outlines a selected row. Our lists draw no such
            // outline, so its colour tints the row.
            "list.activeSelectionBackground" | "list.inactiveSelectionBackground" => self
                .color("contrastActiveBorder")
                .map_or(clear, |c| Rgba { a: 0.35, ..c }),
            _ if key.ends_with("oreground") => self.color_or("foreground", magenta),
            _ => clear,
        }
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
    /// stack. `scopes` go most specific first (the leaf scope, then its ancestors). For each
    /// property, the first scope whose match sets that property decides (an unset property is
    /// inherited from the enclosing scope); scope-less rules come last, for every token.
    /// A selector's last part matches when its dot-segments are a prefix of the scope's;
    /// the parts before it are ancestors (see [`Theme::rule_for`]).
    pub fn style_for_scopes(&self, scopes: &[&str]) -> TokenStyle {
        let resolve = |sets: &dyn Fn(&TokenRule) -> bool| {
            (0..scopes.len())
                .find_map(|i| self.rule_for(scopes[i], &scopes[i + 1..], sets))
                .or_else(|| self.plain_rule_for(None, sets).map(|(_, rule)| rule))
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

    /// The rule that sets a property (`sets`) for `scope` inside `ancestors` (innermost
    /// first), ported from vscode-textmate's `Theme.match` over its `ThemeTrieElement`:
    ///
    /// ```text
    /// match(e){…const t=e.scopeName,n=this._cachedMatchRoot.get(t).find((t=>function(e,t){
    ///   if(0===t.length)return!0;for(let n=0;n<t.length;n++){let s=t[n],r=!1;
    ///   if(">"===s){if(n===t.length-1)return!1;s=t[++n],r=!0}
    ///   for(;e&&!o(e.scopeName,s);){if(r)return!1;e=e.parent}if(!e)return!1;e=e.parent}
    ///   return!0}(e.parent,t.parentScopes)));…}
    /// _cmpBySpecificity(e,t){if(e.scopeDepth!==t.scopeDepth)return t.scopeDepth-e.scopeDepth;
    ///   …const r=t.parentScopes[s].length-e.parentScopes[n].length;if(0!==r)return r;…
    ///   return t.parentScopes.length-e.parentScopes.length}
    /// ```
    ///
    /// The trie node for `scope` offers its plain rule (every rule without ancestors, merged
    /// along the dot-prefixes, its depth the deepest such selector) and the rules with
    /// ancestors whose last part prefixes `scope`, sorted deepest first, then by their
    /// ancestors' specificity; the first whose ancestors match wins outright. So a rule with
    /// ancestors wins only at the plain rule's depth or deeper, and a property it leaves unset
    /// comes from the plain rule (vscode-textmate fills it in at insertion).
    fn rule_for(
        &self,
        scope: &str,
        ancestors: &[&str],
        sets: &dyn Fn(&TokenRule) -> bool,
    ) -> Option<&TokenRule> {
        let plain_depth = self
            .token_rules
            .iter()
            .flat_map(|r| &r.scopes)
            .filter(|sel| !sel.contains(' '))
            .filter_map(|sel| selector_depth(sel, Some(scope)))
            .max()
            .unwrap_or(0);
        let mut winner: Option<(usize, &str, Vec<&str>)> = None;
        for sel in self.token_rules.iter().flat_map(|r| &r.scopes) {
            let Some((leaf, parents)) = split_selector(sel) else {
                continue;
            };
            let Some(depth) = selector_depth(leaf, Some(scope)) else {
                continue;
            };
            if depth < plain_depth || !parents_match(&parents, ancestors) {
                continue;
            }
            let better = winner.as_ref().is_none_or(|(d, _, p)| {
                (depth, parent_specificity(&parents, p)) > (*d, std::cmp::Ordering::Equal)
            });
            if better {
                winner = Some((depth, leaf, parents));
            }
        }
        if let Some((_, winner_leaf, parents)) = winner {
            // Rules with the same selector merge, later ones overriding what they set.
            let own = self.token_rules.iter().rev().find(|r| {
                sets(r)
                    && r.scopes.iter().any(|sel| {
                        split_selector(sel)
                            .is_some_and(|(leaf, p)| leaf == winner_leaf && p == parents)
                    })
            });
            if own.is_some() {
                return own;
            }
        }
        self.plain_rule_for(Some(scope), sets).map(|(_, rule)| rule)
    }

    /// Among the rules without ancestors that set a property, the one for `scope`: the
    /// deepest matching selector, ties to the later rule. `None` asks for the scope-less
    /// default.
    fn plain_rule_for(
        &self,
        scope: Option<&str>,
        sets: &dyn Fn(&TokenRule) -> bool,
    ) -> Option<((usize, usize), &TokenRule)> {
        let mut best: Option<((usize, usize), &TokenRule)> = None;
        for (ix, rule) in self.token_rules.iter().enumerate() {
            if !sets(rule) {
                continue;
            }
            let depth = rule
                .scopes
                .iter()
                .filter(|sel| !sel.contains(' '))
                .filter_map(|sel| selector_depth(sel, scope))
                .max();
            if let Some(depth) = depth
                && best.is_none_or(|(r, _)| (depth, ix) >= r)
            {
                best = Some(((depth, ix), rule));
            }
        }
        best
    }
}

/// A multi-part selector's last part and its ancestor parts, innermost first
/// (vscode-textmate `parseTheme`: `s=i[t].trim().split(" "),o=s[s.length-1]`, then
/// `f=s.slice(0,s.length-1),f.reverse()`). `None` for a single-part selector.
fn split_selector(selector: &str) -> Option<(&str, Vec<&str>)> {
    let mut parts: Vec<&str> = selector.split(' ').collect();
    let leaf = parts.pop()?;
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    Some((leaf, parts))
}

/// vscode-textmate's `_matchesScope` (`t===e||e.startsWith(t)&&"."===e[t.length]`).
pub(crate) fn matches_scope(scope: &str, selector: &str) -> bool {
    scope
        .strip_prefix(selector)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// True when each ancestor part (innermost first) is found walking outwards through
/// `ancestors` in order; after `>` it must be the very next ancestor.
fn parents_match(parts: &[&str], ancestors: &[&str]) -> bool {
    let mut stack = ancestors.iter();
    let mut i = 0;
    while i < parts.len() {
        let mut part = parts[i];
        let child = part == ">";
        if child {
            if i + 1 == parts.len() {
                return false;
            }
            i += 1;
            part = parts[i];
        }
        loop {
            match stack.next() {
                None => return false,
                Some(scope) if matches_scope(scope, part) => break,
                Some(_) if child => return false,
                Some(_) => {}
            }
        }
        i += 1;
    }
    true
}

/// `_cmpBySpecificity` between two ancestor lists of equal depth: longer parts first
/// (skipping `>`), then more parts. `Greater` means `a` is more specific.
fn parent_specificity(a: &[&str], b: &[&str]) -> std::cmp::Ordering {
    let strip =
        |p: &[&str]| -> Vec<usize> { p.iter().filter(|s| **s != ">").map(|s| s.len()).collect() };
    let (a_lens, b_lens) = (strip(a), strip(b));
    a_lens
        .iter()
        .zip(&b_lens)
        .map(|(x, y)| x.cmp(y))
        .find(|o| o.is_ne())
        .unwrap_or_else(|| a.len().cmp(&b.len()))
}

/// Specificity of `selector` for `scope`: its segment count when it is a dot-prefix of the
/// scope, `None` when it does not match. The scope-less default (`""`) matches only when
/// `scope` is `None` (the last-resort lookup), with depth 0.
fn selector_depth(sel: &str, scope: Option<&str>) -> Option<usize> {
    match scope {
        None => sel.is_empty().then_some(0),
        Some(_) if sel.is_empty() => None,
        Some(scope) => matches_scope(scope, sel).then(|| sel.split('.').count()),
    }
}
