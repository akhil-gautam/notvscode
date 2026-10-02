//! VS Code `settings.json`: JSONC layers (default → user → workspace) merged like VS Code's
//! configuration model, `[language]` overrides, and a typed view of the settings notvscode
//! reads. No UI dependencies; the shell loads the files and watches them.
// `Layer::defaults` is one big `json!` literal; every setting adds a macro step.
#![recursion_limit = "256"]
mod display_settings;
mod layer;
mod terminal;
mod typed;

pub use display_settings::{
    CursorStyle, DisplaySettings, FoldingStrategy, IndentSize, LineNumbers, MatchBrackets,
    MinimapAutohide, MinimapSide, MinimapSize, RenderFinalNewline, RenderLineHighlight, Ruler,
    SelectedTextMatchMode, ShowFoldingControls, StickyModel, StickyScrollSettings, WordBreak,
    WrappingIndent, WrappingStrategy,
};
pub use layer::{Layer, SettingsError};
pub use terminal::{
    DetectLocale, InactiveCursorStyle, MultiLinePasteWarning, SplitCwd, TabsHideCondition,
    TerminalCursorStyle, TerminalProfileSetting, TerminalSettings,
};
pub use typed::{
    AcceptOnEnter, AutoReveal, AutoSave, BracketPairColorization, CursorBlinking, EditorSettings,
    Eol, ExcludeValue, ExplorerSettings, FilesSettings, GitSettings, GuideSettings, HoverSettings,
    Lightbulb, MinimapSettings, ParameterHintsSettings, PromptToSave, RenderWhitespace,
    SearchSettings, SemanticHighlighting, Settings, SuggestSettings, WordWrap, WorkbenchSettings,
};

use serde_json::Value;
use std::path::{Path, PathBuf};

/// `~/Library/Application Support/notvscode/settings.json`, beside the user's
/// `keybindings.json` (VS Code: `~/Library/Application Support/Code/User/settings.json`).
/// `None` without `$HOME`.
pub fn user_settings_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/notvscode/settings.json"))
}

/// The workspace settings file of a folder: `.vscode/settings.json`, as in VS Code.
pub fn workspace_settings_path(root: &Path) -> PathBuf {
    root.join(".vscode").join("settings.json")
}

/// The three layers and the typed settings they merge to. A layer that fails to parse keeps
/// its last good contents (VS Code keeps working with a broken `settings.json` too).
#[derive(Clone, Debug)]
pub struct SettingsStore {
    default: Layer,
    user: Layer,
    workspace: Layer,
    merged: Settings,
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsStore {
    pub fn new() -> Self {
        let default = Layer::defaults();
        let merged = Settings::from_layers(&[&default], None);
        Self {
            default,
            user: Layer::empty(),
            workspace: Layer::empty(),
            merged,
        }
    }

    /// Replace the user layer with the text of the user's `settings.json` (`None`: the file
    /// does not exist). On a parse error the previous layer stays and the error is returned.
    pub fn set_user(&mut self, text: Option<&str>) -> Result<(), SettingsError> {
        self.user = parse_optional(text)?;
        self.remerge();
        Ok(())
    }

    /// Replace the workspace layer (`.vscode/settings.json` of the open folder).
    pub fn set_workspace(&mut self, text: Option<&str>) -> Result<(), SettingsError> {
        self.workspace = parse_optional(text)?;
        self.remerge();
        Ok(())
    }

    /// The merged settings without language overrides.
    pub fn settings(&self) -> &Settings {
        &self.merged
    }

    /// The merged settings for a file of `language` (a VS Code language id): every layer's
    /// `[language]` block applies on top of every layer's plain values, like VS Code.
    pub fn for_language(&self, language: &str) -> Settings {
        Settings::from_layers(self.layers().as_slice(), Some(language))
    }

    /// The merged raw value of `key` (dotted), for settings without a typed field.
    pub fn value(&self, key: &str) -> Option<Value> {
        layer::merged_value(self.layers().as_slice(), key)
    }

    fn layers(&self) -> [&Layer; 3] {
        [&self.default, &self.user, &self.workspace]
    }

    fn remerge(&mut self) {
        self.merged = Settings::from_layers(self.layers().as_slice(), None);
    }
}

fn parse_optional(text: Option<&str>) -> Result<Layer, SettingsError> {
    match text {
        None => Ok(Layer::empty()),
        Some(t) if t.trim().is_empty() => Ok(Layer::empty()),
        Some(t) => Layer::parse(t),
    }
}
