//! Semantic token styles (VS Code `ColorThemeData.getTokenStyle` and the
//! `TokenClassificationRegistry`): a theme's `semanticTokenColors` rules, scored against a
//! token's type, modifiers and language, then for what they leave unset the registry's
//! default TextMate scopes, probed in the theme's `tokenColors`.
use crate::{Rgba, Theme};
use serde_json::{Map, Value};

/// A semantic token's style; `None` leaves the property to the syntax highlighting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SemanticStyle {
    pub foreground: Option<Rgba>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
}

impl SemanticStyle {
    pub fn is_empty(&self) -> bool {
        *self == SemanticStyle::default()
    }

    /// `TokenStyle.fromSettings`: any `fontStyle`, even `""`, sets all four.
    fn from_font_style(foreground: Option<Rgba>, font_style: Option<&str>) -> Self {
        let has = |s: &str| font_style.map(|f| f.split_whitespace().any(|w| w == s));
        SemanticStyle {
            foreground,
            bold: has("bold"),
            italic: has("italic"),
            underline: has("underline"),
            strikethrough: has("strikethrough"),
        }
    }
}

/// A parsed `type.modifier*:language` selector (`parseTokenSelector`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selector {
    token_type: String,
    modifiers: Vec<String>,
    language: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct SemanticRule {
    selector: Selector,
    style: SemanticStyle,
}

fn valid_part(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// What may follow the `:`: the bundle takes any text after the last one (`c++`, `c#`).
fn valid_language(s: &str) -> bool {
    !s.is_empty() && !s.contains(['.', ':']) && !s.chars().any(char::is_whitespace)
}

impl Selector {
    pub(crate) fn parse(s: &str) -> Option<Selector> {
        let (rest, language) = match s.split_once(':') {
            Some((rest, lang)) => (rest, Some(lang)),
            None => (s, None),
        };
        let mut parts = rest.split('.');
        let token_type = parts.next()?;
        let modifiers: Vec<&str> = parts.collect();
        if !(token_type == "*" || valid_part(token_type))
            || !modifiers.iter().all(|m| valid_part(m))
            || language.is_some_and(|l| !valid_language(l))
        {
            return None;
        }
        Some(Selector {
            token_type: token_type.to_string(),
            modifiers: modifiers.iter().map(|m| m.to_string()).collect(),
            language: language.map(str::to_string),
        })
    }

    /// `match`: -1 when it does not apply; else 10 for the language, 100 less the type's
    /// place in its hierarchy, 100 per modifier.
    fn score(&self, token_type: &str, modifiers: &[&str], language: &str) -> i32 {
        let mut score = 0;
        if let Some(l) = &self.language {
            if l != language {
                return -1;
            }
            score += 10;
        }
        if self.token_type != "*" {
            match hierarchy(token_type)
                .iter()
                .position(|t| *t == self.token_type)
            {
                Some(ix) => score += 100 - ix as i32,
                None => return -1,
            }
        }
        if !self
            .modifiers
            .iter()
            .all(|m| modifiers.contains(&m.as_str()))
        {
            return -1;
        }
        score + 100 * self.modifiers.len() as i32
    }
}

/// `getTypeHierarchy`: the type, then its super types (only `member` has one).
fn hierarchy(token_type: &str) -> Vec<&str> {
    match token_type {
        "member" => vec!["member", "method"],
        t => vec![t],
    }
}

/// The registry's `registerTokenStyleDefault`s: a selector and the TextMate scopes it
/// probes, in order (the first the theme styles decides).
const DEFAULTS: &[(&str, &[&str])] = &[
    ("comment", &["comment"]),
    ("string", &["string"]),
    ("keyword", &["keyword.control"]),
    ("number", &["constant.numeric"]),
    ("regexp", &["constant.regexp"]),
    ("operator", &["keyword.operator"]),
    ("namespace", &["entity.name.namespace"]),
    ("type", &["entity.name.type", "support.type"]),
    ("struct", &["entity.name.type.struct"]),
    ("class", &["entity.name.type.class", "support.class"]),
    ("interface", &["entity.name.type.interface"]),
    ("enum", &["entity.name.type.enum"]),
    ("typeParameter", &["entity.name.type.parameter"]),
    ("function", &["entity.name.function", "support.function"]),
    ("member", &[]),
    (
        "method",
        &["entity.name.function.member", "support.function"],
    ),
    ("macro", &["entity.name.function.preprocessor"]),
    (
        "variable",
        &["variable.other.readwrite", "entity.name.variable"],
    ),
    ("parameter", &["variable.parameter"]),
    ("property", &["variable.other.property"]),
    ("enumMember", &["variable.other.enummember"]),
    ("event", &["variable.other.event"]),
    (
        "decorator",
        &["entity.name.decorator", "entity.name.function"],
    ),
    ("variable.readonly", &["variable.other.constant"]),
    ("property.readonly", &["variable.other.constant.property"]),
    ("type.defaultLibrary", &["support.type"]),
    ("class.defaultLibrary", &["support.class"]),
    ("interface.defaultLibrary", &["support.class"]),
    (
        "variable.defaultLibrary",
        &["support.variable", "support.other.variable"],
    ),
    ("variable.defaultLibrary.readonly", &["support.constant"]),
    ("property.defaultLibrary", &["support.variable.property"]),
    (
        "property.defaultLibrary.readonly",
        &["support.constant.property"],
    ),
    ("function.defaultLibrary", &["support.function"]),
    ("member.defaultLibrary", &["support.function"]),
];

/// Read a theme file's `semanticTokenColors`; returns how many entries were malformed.
pub(crate) fn read_rules(map: &Map<String, Value>, out: &mut Vec<SemanticRule>) -> usize {
    let mut skipped = 0;
    for (key, value) in map {
        let Some(selector) = Selector::parse(key) else {
            skipped += 1;
            continue;
        };
        let color = |v: Option<&Value>| v.and_then(Value::as_str).and_then(Rgba::parse);
        let style = match value {
            Value::String(s) => Rgba::parse(s).map(|c| SemanticStyle {
                foreground: Some(c),
                ..Default::default()
            }),
            Value::Object(o) => {
                let mut style = SemanticStyle::from_font_style(
                    color(o.get("foreground")),
                    o.get("fontStyle").and_then(Value::as_str),
                );
                let flag = |k: &str| o.get(k).and_then(Value::as_bool);
                style.bold = flag("bold").or(style.bold);
                style.italic = flag("italic").or(style.italic);
                style.underline = flag("underline").or(style.underline);
                style.strikethrough = flag("strikethrough").or(style.strikethrough);
                (!style.is_empty()).then_some(style)
            }
            _ => None,
        };
        match style {
            Some(style) => out.push(SemanticRule { selector, style }),
            None => skipped += 1,
        }
    }
    skipped
}

/// Per property, the score that set it (`-1`: unset).
struct Scored {
    style: SemanticStyle,
    scores: [i32; 5],
}

impl Scored {
    fn apply(&mut self, score: i32, s: &SemanticStyle) {
        if s.foreground.is_some() && self.scores[0] <= score {
            self.scores[0] = score;
            self.style.foreground = s.foreground;
        }
        let flags = [s.bold, s.italic, s.underline, s.strikethrough];
        for (i, flag) in flags.into_iter().enumerate() {
            if flag.is_some() && self.scores[i + 1] <= score {
                self.scores[i + 1] = score;
                match i {
                    0 => self.style.bold = flag,
                    1 => self.style.italic = flag,
                    2 => self.style.underline = flag,
                    _ => self.style.strikethrough = flag,
                }
            }
        }
    }
}

impl Theme {
    /// The theme's `semanticHighlighting` (for `editor.semanticHighlighting.enabled:
    /// configuredByTheme`).
    pub fn semantic_highlighting(&self) -> bool {
        self.semantic_highlighting.unwrap_or(false)
    }

    /// `getTokenStyle` for a token of `token_type` with `modifiers` in `language`.
    pub fn semantic_style(
        &self,
        token_type: &str,
        modifiers: &[&str],
        language: &str,
    ) -> SemanticStyle {
        let mut acc = Scored {
            style: SemanticStyle::default(),
            scores: [-1; 5],
        };
        for rule in &self.semantic_rules {
            let score = rule.selector.score(token_type, modifiers, language);
            if score >= 0 {
                acc.apply(score, &rule.style);
            }
        }
        if acc.scores.iter().all(|s| *s >= 0) {
            return acc.style;
        }
        // What the theme's rules set stays; the defaults fill in the rest.
        for s in acc.scores.iter_mut().filter(|s| **s >= 0) {
            *s = i32::MAX;
        }
        for (selector, probes) in DEFAULTS {
            let Some(selector) = Selector::parse(selector) else {
                continue;
            };
            let score = selector.score(token_type, modifiers, language);
            if score < 0 {
                continue;
            }
            if let Some(style) = probes.iter().find_map(|scope| self.probe_scope(scope)) {
                acc.apply(score, &style);
            }
        }
        acc.style
    }

    /// `resolveScopes` for one scope: the theme's `tokenColors` rules whose selector (a
    /// single part) matches it, the deepest (then the later) deciding the foreground and
    /// the font style each; `None` when no rule sets either.
    fn probe_scope(&self, scope: &str) -> Option<SemanticStyle> {
        let mut foreground: Option<(usize, Rgba)> = None;
        let mut font: Option<(usize, &crate::TokenRule)> = None;
        for rule in &self.token_rules {
            let depth = rule
                .scopes
                .iter()
                .filter(|sel| !sel.is_empty() && !sel.contains(' '))
                .filter(|sel| crate::matches_scope(scope, sel))
                .map(|sel| sel.split('.').count())
                .max();
            let Some(depth) = depth else { continue };
            if let Some(fg) = rule.style.foreground
                && foreground.is_none_or(|(d, _)| depth >= d)
            {
                foreground = Some((depth, fg));
            }
            if rule.sets_font_style && font.is_none_or(|(d, _)| depth >= d) {
                font = Some((depth, rule));
            }
        }
        if foreground.is_none() && font.is_none() {
            return None;
        }
        let flag = |f: fn(&crate::TokenStyle) -> bool| font.map(|(_, r)| f(&r.style));
        Some(SemanticStyle {
            foreground: foreground.map(|(_, c)| c),
            bold: flag(|s| s.bold),
            italic: flag(|s| s.italic),
            underline: flag(|s| s.underline),
            // The TextMate import keeps no strikethrough: a font style clears it.
            strikethrough: font.map(|_| false),
        })
    }
}
