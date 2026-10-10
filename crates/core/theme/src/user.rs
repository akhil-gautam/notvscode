//! User themes: VS Code theme JSON files the user keeps outside the app (`colors`,
//! `tokenColors`, `semanticTokenColors`, `include`).
//!
//! A file in the themes directory is listed by [`list_user_themes`] under its `name` (else its
//! file stem); [`load_user_theme`] loads one, with `include`s resolved next to the file (and
//! then among the embedded themes). The kind comes from the file's `type` (`dark`, `light`,
//! `hc`, `hcLight`); a file without one is a dark theme.
use crate::{Theme, ThemeError, ThemeKind};
use std::path::{Path, PathBuf};

/// A theme file found in the themes directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserThemeEntry {
    pub path: PathBuf,
    pub label: String,
    pub kind: ThemeKind,
}

/// What the picker needs of a theme file, without importing it.
fn header(text: &str) -> Result<(Option<String>, ThemeKind), ThemeError> {
    let cleaned = nv_jsonc::strip_comments(text);
    let value: serde_json::Value =
        serde_json::from_str(&cleaned).map_err(|e| ThemeError::Json(e.to_string()))?;
    let serde_json::Value::Object(raw) = value else {
        return Err(ThemeError::Json("theme is not a JSON object".into()));
    };
    let name = raw
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|n| !n.trim().is_empty())
        .map(str::to_string);
    let kind = raw
        .get("type")
        .and_then(|v| v.as_str())
        .and_then(ThemeKind::from_type)
        .unwrap_or(ThemeKind::Dark);
    Ok((name, kind))
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Load the theme file at `path`. Its name is the file's `name`, else the file stem.
pub fn load_user_theme(path: &Path) -> Result<Theme, ThemeError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| ThemeError::Read(format!("{}: {e}", path.display())))?;
    let (name, kind) = header(&text)?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let resolve = move |include: &str| {
        std::fs::read_to_string(dir.join(include))
            .ok()
            .or_else(|| crate::embedded(include))
    };
    Theme::from_json_as(
        &name.unwrap_or_else(|| stem(path)),
        &text,
        &resolve,
        Some(kind),
    )
}

/// What was last read of a theme file, and the stamp it was read at.
type Stamp = (Option<std::time::SystemTime>, u64);
type Listed = Option<(String, ThemeKind)>;

fn header_cache() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, (Stamp, Listed)>>
{
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, (Stamp, Listed)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The `*.json` files of `dir`, sorted by label. A file that cannot be read or is not a theme
/// is skipped (and logged). A file is read and parsed only when its modified time or size
/// changed since it was last listed.
pub fn list_user_themes(dir: &Path) -> Vec<UserThemeEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut cache = header_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out: Vec<UserThemeEntry> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let stamp = (meta.modified().ok(), meta.len());
            let listed = match cache.get(&path) {
                Some((seen, listed)) if *seen == stamp && stamp.0.is_some() => listed.clone(),
                _ => {
                    let parsed = std::fs::read_to_string(&path)
                        .map_err(|e| ThemeError::Read(e.to_string()))
                        .and_then(|t| header(&t));
                    let listed = match parsed {
                        Ok((name, kind)) => Some((name.unwrap_or_else(|| stem(&path)), kind)),
                        Err(err) => {
                            tracing::warn!(path = %path.display(), %err, "skipping user theme");
                            None
                        }
                    };
                    cache.insert(path.clone(), (stamp, listed.clone()));
                    listed
                }
            };
            listed.map(|(label, kind)| UserThemeEntry { path, label, kind })
        })
        .collect();
    out.sort_by_key(|e| e.label.to_lowercase());
    out
}
