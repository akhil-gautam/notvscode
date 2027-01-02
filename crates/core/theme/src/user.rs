//! User themes: files the user keeps outside the app, each a VS Code theme (`colors`,
//! `tokenColors`, `semanticTokenColors`, `include`) or a pack ([`crate::pack`]), which is one
//! theme for the day and one for the night.
//!
//! A file in the themes directory is listed by [`list_user_themes`] under its `name` (else its
//! file stem), a pack's halves with `Day` and `Night` after it; [`load_theme_file`] loads one,
//! with `include`s resolved next to the file (and then among the embedded themes). The kind of
//! a VS Code theme comes from the file's `type` (`dark`, `light`, `hc`, `hcLight`); a file
//! without one is a dark theme.
use crate::{
    Palette, Theme, ThemeError, ThemeKind, Variant,
    pack::{self, UserPack},
    palette_of,
};
use std::path::{Path, PathBuf};

/// A theme in a file: which half when the file is a pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeFile {
    pub path: PathBuf,
    /// `None` for a VS Code theme (and for a pack named by its path alone: its first half).
    pub variant: Option<Variant>,
    /// The name and kind when the file does not say them itself (an extension's manifest does).
    pub known_as: Option<(String, ThemeKind)>,
}

/// A theme found in the themes directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserThemeEntry {
    pub path: PathBuf,
    pub label: String,
    pub kind: ThemeKind,
    pub variant: Option<Variant>,
}

impl UserThemeEntry {
    pub fn file(&self) -> ThemeFile {
        ThemeFile {
            path: self.path.clone(),
            variant: self.variant,
            known_as: None,
        }
    }
}

enum Contents {
    Pack(UserPack),
    Theme(Option<String>, ThemeKind),
}

fn contents(text: &str) -> Result<Contents, ThemeError> {
    let cleaned = nv_jsonc::strip_comments(text);
    let value: serde_json::Value =
        serde_json::from_str(&cleaned).map_err(|e| ThemeError::Json(e.to_string()))?;
    let serde_json::Value::Object(raw) = value else {
        return Err(ThemeError::Json("theme is not a JSON object".into()));
    };
    if let Some(pack) = pack::read_pack(&raw) {
        return Ok(Contents::Pack(pack));
    }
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
    Ok(Contents::Theme(name, kind))
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn half_name(name: &str, variant: Variant) -> String {
    format!("{name} {}", variant.label())
}

/// Load the theme file at `path` (a pack's first half). Its name is the file's `name`, else
/// the file stem.
pub fn load_user_theme(path: &Path) -> Result<Theme, ThemeError> {
    load_theme_file(&ThemeFile {
        path: path.to_path_buf(),
        variant: None,
        known_as: None,
    })
}

pub fn load_theme_file(file: &ThemeFile) -> Result<Theme, ThemeError> {
    let path = &file.path;
    let text = std::fs::read_to_string(path)
        .map_err(|e| ThemeError::Read(format!("{}: {e}", path.display())))?;
    match contents(&text)? {
        Contents::Pack(pack) => {
            let name = pack.name.clone().unwrap_or_else(|| stem(path));
            let half = pack
                .halves
                .iter()
                .find(|(v, ..)| file.variant.is_none_or(|want| want == *v));
            let Some((variant, palette, extra)) = half else {
                let gone = file.variant.map_or("theme", Variant::key);
                return Err(ThemeError::Json(format!("the file has no \"{gone}\"")));
            };
            pack::load(&half_name(&name, *variant), palette, *variant, Some(extra))
        }
        Contents::Theme(name, kind) => {
            let (name, kind) = match &file.known_as {
                Some((name, kind)) => (Some(name.clone()), *kind),
                None => (name, kind),
            };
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
    }
}

/// What a theme file holds, for importing and previewing it.
#[derive(Clone, Debug)]
pub struct FileContents {
    pub name: String,
    pub about: Option<String>,
    /// Each theme in the file: its setting value, kind, half and colors.
    pub themes: Vec<(String, ThemeKind, Option<Variant>, Palette)>,
    pub notes: Vec<String>,
}

pub fn read_theme_file(path: &Path) -> Result<FileContents, ThemeError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| ThemeError::Read(format!("{}: {e}", path.display())))?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    read_theme(&text, &stem(path), &|include: &str| {
        std::fs::read_to_string(dir.join(include)).ok()
    })
}

/// The themes in `text`, a theme file that has to work without the files beside it.
/// `unnamed` is its name when it gives none.
pub fn read_theme_text(text: &str, unnamed: &str) -> Result<FileContents, ThemeError> {
    read_theme(text, unnamed, &|_| None)
}

fn read_theme(
    text: &str,
    unnamed: &str,
    beside: &dyn Fn(&str) -> Option<String>,
) -> Result<FileContents, ThemeError> {
    match contents(text)? {
        Contents::Pack(pack) => {
            let name = pack.name.unwrap_or_else(|| unnamed.to_string());
            Ok(FileContents {
                themes: pack
                    .halves
                    .iter()
                    .map(|(v, p, _)| (half_name(&name, *v), v.kind(), Some(*v), *p))
                    .collect(),
                name,
                about: pack.about,
                notes: pack.notes,
            })
        }
        Contents::Theme(name, kind) => {
            let name = name.unwrap_or_else(|| unnamed.to_string());
            let resolve = |include: &str| beside(include).or_else(|| crate::embedded(include));
            let theme = Theme::from_json_as(&name, text, &resolve, Some(kind))?;
            let notes = match theme.skipped_entries() {
                0 => Vec::new(),
                n => vec![format!("{n} of its entries could not be read")],
            };
            Ok(FileContents {
                themes: vec![(name.clone(), theme.kind, None, palette_of(&theme))],
                name,
                about: None,
                notes,
            })
        }
    }
}

/// Whether `text` is about colors at all: any JSON object loads as a theme of defaults.
pub fn looks_like_theme(text: &str) -> bool {
    let cleaned = nv_jsonc::strip_comments(text);
    serde_json::from_str::<serde_json::Value>(&cleaned).is_ok_and(|v| {
        ["day", "night", "colors", "tokenColors", "include"]
            .iter()
            .any(|key| v.get(key).is_some())
    })
}

/// What was last read of a theme file, and the stamp it was read at.
type Stamp = (Option<std::time::SystemTime>, u64);
type Listed = Vec<(String, ThemeKind, Option<Variant>)>;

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
                        .and_then(|t| contents(&t));
                    let listed = match parsed {
                        Ok(Contents::Theme(name, kind)) => {
                            vec![(name.unwrap_or_else(|| stem(&path)), kind, None)]
                        }
                        Ok(Contents::Pack(pack)) => {
                            let name = pack.name.unwrap_or_else(|| stem(&path));
                            pack.halves
                                .iter()
                                .map(|(v, ..)| (half_name(&name, *v), v.kind(), Some(*v)))
                                .collect()
                        }
                        Err(err) => {
                            tracing::warn!(path = %path.display(), %err, "skipping user theme");
                            Vec::new()
                        }
                    };
                    cache.insert(path.clone(), (stamp, listed.clone()));
                    listed
                }
            };
            Some(
                listed
                    .into_iter()
                    .map(move |(label, kind, variant)| UserThemeEntry {
                        path: path.clone(),
                        label,
                        kind,
                        variant,
                    }),
            )
        })
        .flatten()
        .collect();
    out.sort_by_key(|e| e.label.to_lowercase());
    out
}
