//! File icon themes (VS Code's `vs-seti`, bundled) and the file-to-language table the icon
//! lookup needs. No UI dependencies: the view draws [`FileIcon::character`] in the
//! [`SETI_FONT_FAMILY`] font.
mod languages;

pub use languages::{Languages, languages};

use nv_theme::Rgba;
use serde::Deserialize;
use std::{collections::HashMap, path::Path, sync::OnceLock};

/// The font family name inside `assets/fonts/seti.ttf`.
pub const SETI_FONT_FAMILY: &str = "seti";
/// The bundled Seti font (MIT, see `assets/fonts/NOTICE.md`).
pub const SETI_FONT: &[u8] = include_bytes!("../../../../assets/fonts/seti.ttf");
const SETI_JSON: &str = include_str!("../../../../assets/icon-themes/vs-seti-icon-theme.json");

/// The Seti font's and icon theme's attribution for users: MIT asks for the copyright and
/// permission notice in every copy. `assets/fonts/NOTICE.md` has the full notice.
pub const NOTICE: &str = "Seti file icons (font and icon theme) from Seti UI \
(https://github.com/jesseweed/seti-ui), Copyright (c) 2014 Jesse Weed, as bundled in VS Code's \
theme-seti extension, Copyright (c) Microsoft Corporation, both under the MIT License. This \
copy of the font is modified: an empty \"m\" glyph is added.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software \
and associated documentation files (the \"Software\"), to deal in the Software without \
restriction, including without limitation the rights to use, copy, modify, merge, publish, \
distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the \
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or \
substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, \
INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR \
PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR \
ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, \
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE \
SOFTWARE.";

/// VS Code's `workbench.iconTheme` default.
pub const DEFAULT_ICON_THEME: &str = "vs-seti";

#[derive(Debug, thiserror::Error)]
pub enum IconThemeError {
    #[error("icon theme is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileIcon {
    pub character: char,
    /// `None` inherits the label color.
    pub color: Option<Rgba>,
}

#[derive(Deserialize)]
struct RawDef {
    #[serde(rename = "fontCharacter")]
    font_character: Option<String>,
    #[serde(rename = "fontColor")]
    font_color: Option<String>,
}

#[derive(Default, Deserialize)]
struct RawAssociations {
    file: Option<String>,
    #[serde(default, rename = "fileExtensions")]
    file_extensions: HashMap<String, String>,
    #[serde(default, rename = "fileNames")]
    file_names: HashMap<String, String>,
    #[serde(default, rename = "languageIds")]
    language_ids: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawFont {
    size: Option<String>,
}

#[derive(Deserialize)]
struct RawTheme {
    #[serde(default)]
    fonts: Vec<RawFont>,
    #[serde(default, rename = "iconDefinitions")]
    icon_definitions: HashMap<String, RawDef>,
    #[serde(flatten)]
    dark: RawAssociations,
    #[serde(default)]
    light: Option<RawAssociations>,
}

struct Associations {
    file: Option<String>,
    file_extensions: HashMap<String, String>,
    file_names: HashMap<String, String>,
    language_ids: HashMap<String, String>,
}

impl From<RawAssociations> for Associations {
    /// VS Code matches names and extensions lowercased.
    fn from(raw: RawAssociations) -> Self {
        let lower = |m: HashMap<String, String>| {
            m.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect()
        };
        Self {
            file: raw.file,
            file_extensions: lower(raw.file_extensions),
            file_names: lower(raw.file_names),
            language_ids: raw.language_ids,
        }
    }
}

pub struct IconTheme {
    definitions: HashMap<String, FileIcon>,
    dark: Associations,
    light: Option<Associations>,
    /// The icon font size relative to the label (`fonts[0].size`, "150%" for Seti).
    pub font_size_percent: f32,
}

/// `"\E001"` → U+E001; a literal character is taken as is.
fn parse_font_character(s: &str) -> Option<char> {
    match s.strip_prefix('\\') {
        Some(hex) => u32::from_str_radix(hex, 16).ok().and_then(char::from_u32),
        None => s.chars().next(),
    }
}

impl IconTheme {
    pub fn from_json(json: &str) -> Result<Self, IconThemeError> {
        let raw: RawTheme = serde_json::from_str(json)?;
        let definitions = raw
            .icon_definitions
            .into_iter()
            .filter_map(|(id, def)| {
                let character = def.font_character.as_deref().and_then(parse_font_character);
                let Some(character) = character else {
                    tracing::debug!(id, "icon definition without a font character; skipped");
                    return None;
                };
                let color = def.font_color.as_deref().and_then(Rgba::parse);
                Some((id, FileIcon { character, color }))
            })
            .collect();
        let font_size_percent = raw
            .fonts
            .first()
            .and_then(|f| f.size.as_deref())
            .and_then(|s| s.strip_suffix('%'))
            .and_then(|s| s.parse().ok())
            .unwrap_or(100.0);
        Ok(Self {
            definitions,
            dark: raw.dark.into(),
            light: raw.light.map(Into::into),
            font_size_percent,
        })
    }

    /// The bundled `vs-seti` theme.
    pub fn seti() -> &'static IconTheme {
        static SETI: OnceLock<IconTheme> = OnceLock::new();
        SETI.get_or_init(|| {
            IconTheme::from_json(SETI_JSON).unwrap_or_else(|e| {
                tracing::error!(%e, "bundled Seti icon theme does not parse");
                IconTheme {
                    definitions: HashMap::new(),
                    dark: RawAssociations::default().into(),
                    light: None,
                    font_size_percent: 100.0,
                }
            })
        })
    }

    /// The icon for a file, resolved like VS Code's icon classes: file name, then the longest
    /// matching extension (`d.ts` before `ts`), then the language, then the default file icon.
    /// A light theme uses the theme's `light` overrides where it has them.
    pub fn file_icon(&self, path: &Path, language: Option<&str>, light: bool) -> Option<FileIcon> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let pick = |get: &dyn Fn(&Associations) -> Option<String>| -> Option<String> {
            let from_light = if light {
                self.light.as_ref().and_then(get)
            } else {
                None
            };
            from_light.or_else(|| get(&self.dark))
        };
        let id = pick(&|a| a.file_names.get(&name).cloned())
            .or_else(|| {
                name.match_indices('.').find_map(|(i, _)| {
                    let ext = &name[i + 1..];
                    pick(&|a| a.file_extensions.get(ext).cloned())
                })
            })
            .or_else(|| {
                let lang = language?;
                pick(&|a| a.language_ids.get(lang).cloned())
            })
            .or_else(|| pick(&|a| a.file.clone()))?;
        self.definitions.get(&id).copied()
    }

    /// [`IconTheme::file_icon`] with the language looked up in the bundled table.
    pub fn icon_for_path(&self, path: &Path, light: bool) -> Option<FileIcon> {
        self.file_icon(path, languages().language_for_path(path), light)
    }
}
