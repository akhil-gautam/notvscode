//! VS Code's file-to-language associations (`contributes.languages` of the bundled
//! extensions): exact file names, then the longest matching file-name pattern, then the
//! longest matching extension, all case-insensitive.
use globset::{Glob, GlobMatcher};
use serde::Deserialize;
use std::{collections::HashMap, path::Path, sync::OnceLock};

const LANGUAGES_JSON: &str = include_str!("../../../../assets/icon-themes/languages.json");

#[derive(Default, Deserialize)]
struct Raw {
    #[serde(default)]
    extensions: HashMap<String, String>,
    #[serde(default)]
    filenames: HashMap<String, String>,
    #[serde(default, rename = "filenamePatterns")]
    filename_patterns: Vec<(String, String)>,
    #[serde(default)]
    aliases: HashMap<String, String>,
}

#[derive(Default)]
pub struct Languages {
    /// `.ext` (with the dot) → language id.
    extensions: Vec<(String, String)>,
    filenames: HashMap<String, String>,
    /// (pattern, matcher, language id, matches the whole path).
    patterns: Vec<(String, GlobMatcher, String, bool)>,
    aliases: HashMap<String, String>,
}

impl Languages {
    fn from_raw(raw: Raw) -> Self {
        let patterns = raw
            .filename_patterns
            .into_iter()
            .filter_map(|(pattern, lang)| {
                let glob = Glob::new(&pattern)
                    .map_err(|e| tracing::warn!(pattern, %e, "bad filename pattern; skipped"))
                    .ok()?;
                let whole_path = pattern.contains('/');
                Some((pattern, glob.compile_matcher(), lang, whole_path))
            })
            .collect();
        Self {
            extensions: raw.extensions.into_iter().collect(),
            filenames: raw.filenames,
            patterns,
            aliases: raw.aliases,
        }
    }

    /// The languages in the manifests of extensions: each `contributes.languages`, the one
    /// that wins last.
    pub fn of_manifests<'a>(contributed: impl IntoIterator<Item = &'a serde_json::Value>) -> Self {
        let mut raw = Raw::default();
        for language in contributed {
            let Some(id) = language["id"].as_str() else {
                continue;
            };
            let list = |key: &str| {
                let all = language[key].as_array().into_iter().flatten();
                let all = all.filter_map(|v| v.as_str());
                all.filter(|s| !s.is_empty()).map(str::to_lowercase)
            };
            let to = |what: String| (what, id.to_string());
            raw.extensions.extend(list("extensions").map(to));
            raw.filenames.extend(list("filenames").map(to));
            raw.filename_patterns
                .extend(list("filenamePatterns").map(to));
            if let Some(alias) = language["aliases"][0].as_str() {
                raw.aliases.insert(id.to_string(), alias.to_string());
            }
        }
        Self::from_raw(raw)
    }

    /// The VS Code language id for a path, if any bundled extension claims it.
    pub fn language_for_path(&self, path: &Path) -> Option<&str> {
        self.find(path).map(|(_, language)| language)
    }

    /// [`Self::language_for_path`], where `more` goes before this for a match as good: a whole
    /// name before a pattern before an ending, and the longer before the shorter.
    pub fn language_with<'a>(&'a self, more: &'a Languages, path: &Path) -> Option<&'a str> {
        let (ours, theirs) = (self.find(path), more.find(path));
        match (ours, theirs) {
            (Some(ours), Some(theirs)) if ours.0 > theirs.0 => Some(ours.1),
            (ours, theirs) => theirs.or(ours).map(|(_, language)| language),
        }
    }

    /// The language of a path, and how good the match is.
    fn find(&self, path: &Path) -> Option<((u8, usize), &str)> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        if let Some(lang) = self.filenames.get(&name) {
            return Some(((2, name.len()), lang));
        }
        let full = path.to_string_lossy().replace('\\', "/").to_lowercase();
        let pattern = self
            .patterns
            .iter()
            .filter(|(_, m, _, whole)| m.is_match(if *whole { &full } else { &name }))
            .max_by_key(|(p, ..)| p.len());
        if let Some((pattern, _, lang, _)) = pattern {
            return Some(((1, pattern.len()), lang));
        }
        self.extensions
            .iter()
            .filter(|(ext, _)| name.ends_with(ext.as_str()))
            .max_by_key(|(ext, _)| ext.len())
            .map(|(ext, lang)| ((0, ext.len()), lang.as_str()))
    }

    /// The language's display name ("Shell Script").
    pub fn alias(&self, id: &str) -> Option<&str> {
        self.aliases.get(id).map(String::as_str)
    }
}

/// The bundled table.
pub fn languages() -> &'static Languages {
    static LANGUAGES: OnceLock<Languages> = OnceLock::new();
    LANGUAGES.get_or_init(|| {
        let raw = serde_json::from_str(LANGUAGES_JSON).unwrap_or_else(|e| {
            tracing::error!(%e, "bundled language table does not parse");
            Raw::default()
        });
        Languages::from_raw(raw)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn languages_of_extensions_join_the_bundled_ones() {
        let all = json!([
            {"id": "vue", "extensions": [".vue"], "aliases": ["Vue"]},
            {"id": "mine", "extensions": [".JSON"], "filenames": [".prettierrc"]},
            {"id": "bake", "filenamePatterns": ["*.bake.json"]}, {"extensions": [".x"]},
        ]);
        let more = Languages::of_manifests(all.as_array().unwrap());
        let of = |name: &str| languages().language_with(&more, Path::new(name));
        assert_eq!(of("/a/b.vue"), Some("vue"));
        assert_eq!(of("/a/b.json"), Some("mine"), "as good, and brought later");
        assert_eq!(of("/a/c.bake.json"), Some("bake"));
        assert_ne!(of("/a/package.json"), Some("bake"));
        assert_eq!(of("/a/b.rs"), Some("rust"));
        assert_eq!(more.alias("vue"), Some("Vue"));
        assert_eq!(of("/a/b.x"), None);
    }
}
