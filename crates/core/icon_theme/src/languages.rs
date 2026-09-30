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

    /// The VS Code language id for a path, if any bundled extension claims it.
    pub fn language_for_path(&self, path: &Path) -> Option<&str> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        if let Some(lang) = self.filenames.get(&name) {
            return Some(lang);
        }
        let full = path.to_string_lossy().replace('\\', "/").to_lowercase();
        let pattern = self
            .patterns
            .iter()
            .filter(|(_, m, _, whole)| m.is_match(if *whole { &full } else { &name }))
            .max_by_key(|(p, ..)| p.len());
        if let Some((_, _, lang, _)) = pattern {
            return Some(lang);
        }
        self.extensions
            .iter()
            .filter(|(ext, _)| name.ends_with(ext.as_str()))
            .max_by_key(|(ext, _)| ext.len())
            .map(|(_, lang)| lang.as_str())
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
