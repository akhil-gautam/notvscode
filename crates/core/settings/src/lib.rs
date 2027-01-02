//! VS Code `settings.json`: JSONC layers (default → user → workspace) merged like VS Code's
//! configuration model, `[language]` overrides, and a typed view of the settings notvscode
//! reads. No UI dependencies; the shell loads the files and watches them.
mod display_settings;
pub mod display_toggles;
pub mod editor_model;
mod layer;
mod restricted;
pub mod schema;
mod terminal;
mod typed;

pub use display_settings::{
    CursorStyle, DisplaySettings, FoldingStrategy, IndentSize, LineNumbers, MatchBrackets,
    MinimapAutohide, MinimapSide, MinimapSize, RenderFinalNewline, RenderLineHighlight, Ruler,
    SelectedTextMatchMode, ShowFoldingControls, StickyModel, StickyScrollSettings, WordBreak,
    WrappingIndent, WrappingStrategy,
};
pub use layer::{Layer, SettingsError};
pub use restricted::{filter_paths, is_application_scoped, is_restricted, restricted_count_for_ui};
pub use terminal::{
    DetectLocale, InactiveCursorStyle, MultiLinePasteWarning, SplitCwd, TabsHideCondition,
    TerminalCursorStyle, TerminalProfileSetting, TerminalSettings,
};
pub use typed::{
    AcceptOnEnter, AutoIndentMode, AutoReveal, AutoSave, BannerMode, BracketPairColorization,
    CodeLensSettings, CommentsSettings, ConfirmBeforeClose, CursorBlinking, EditorSettings, Eol,
    EolSetting, ExcludeValue, ExplorerSettings, FilesSettings, FormatOnSaveMode, GitSettings,
    GuideSettings, HotExit, HoverSettings, InlayHintsMode, InlayHintsSettings, Lightbulb,
    MinimapSettings, NewWindowDimensions, OnOffDefault, ParameterHintsSettings, PromptToSave,
    RenderWhitespace, RestoreWindows, SaveConflictResolution, SearchSettings, SecuritySettings,
    SemanticHighlighting, Settings, SmartSelectSettings, SnippetSuggestions, StartupEditor,
    StartupPrompt, SuggestSettings, UntrustedFiles, WindowSettings, WordWrap, WorkbenchSettings,
    scoped_builds,
};

use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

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
    /// The workspace layer as built from `workspace_raw`: restricted keys removed while the
    /// workspace is untrusted, application-scope keys always.
    workspace: Layer,
    /// The workspace file as parsed, before any filtering; re-filtered when trust changes.
    workspace_raw: Value,
    /// `workspace_raw` as a layer, nothing filtered: what the Settings editor shows in its
    /// Workspace tab (a restricted key is listed there with "Requires workspace trust").
    workspace_unfiltered: Layer,
    /// Fail closed: a store nobody told about trust is untrusted.
    workspace_trusted: bool,
    merged: Settings,
    /// Counts merges: any change to any layer bumps it, so a reader can tell cheaply that
    /// some setting may have changed.
    revision: u64,
    /// [`Self::for_language`]'s settings by language, built once per merge: a pointer step
    /// or a keystroke reads them without rebuilding every typed key. Emptied by every
    /// change of a layer; it holds one entry per language read since.
    scoped: RefCell<HashMap<String, Rc<Settings>>>,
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
            workspace_raw: Value::Object(Default::default()),
            workspace_unfiltered: Layer::empty(),
            workspace_trusted: false,
            merged,
            revision: 0,
            scoped: RefCell::default(),
        }
    }

    /// A number that changes whenever the merged settings may have (see `revision`).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// What extensions change of the defaults (`contributes.configurationDefaults`), over the
    /// app's own. What is no setting is left out, and so is what the whole app has: folder
    /// trust, for one, is never an extension's to change.
    pub fn set_extension_defaults(&mut self, all: &[Value]) {
        let mut default = Layer::defaults();
        for one in all {
            let theirs = filter_paths(one, &|path| !is_application_scoped(path));
            match Layer::from_value(theirs) {
                Ok(layer) => default.take_in(&layer),
                Err(err) => tracing::warn!(%err, "an extension's defaults are not settings"),
            }
        }
        self.default = default;
        self.remerge();
    }

    /// Replace the user layer with the text of the user's `settings.json` (`None`: the file
    /// does not exist). On a parse error the previous layer stays and the error is returned.
    pub fn set_user(&mut self, text: Option<&str>) -> Result<(), SettingsError> {
        self.user = parse_optional(text)?;
        self.remerge();
        Ok(())
    }

    /// Replace the workspace layer (`.vscode/settings.json` of the open folder).
    ///
    /// While the workspace is untrusted the layer is parsed without the `restricted` keys
    /// (Workspace Trust); a workspace never sets an application-scope key at all.
    pub fn set_workspace(&mut self, text: Option<&str>) -> Result<(), SettingsError> {
        self.workspace_raw = match text {
            Some(t) if !t.trim().is_empty() => Layer::parse_value(t)?,
            _ => Value::Object(Default::default()),
        };
        self.rebuild_workspace();
        Ok(())
    }

    /// Workspace Trust changed: rebuild the workspace layer from the raw file, with or
    /// without its restricted keys.
    pub fn set_workspace_trusted(&mut self, trusted: bool) {
        self.workspace_trusted = trusted;
        self.rebuild_workspace();
    }

    /// Whether the restricted workspace keys apply. `false` until told otherwise.
    pub fn workspace_trusted(&self) -> bool {
        self.workspace_trusted
    }

    fn rebuild_workspace(&mut self) {
        let trusted = self.workspace_trusted;
        let filtered = filter_paths(&self.workspace_raw, &|path| {
            !is_application_scoped(path) && (trusted || !is_restricted(path))
        });
        self.workspace = Layer::from_value(filtered).unwrap_or_default();
        self.workspace_unfiltered =
            Layer::from_value(self.workspace_raw.clone()).unwrap_or_default();
        self.remerge();
    }

    /// The merged settings without language overrides.
    pub fn settings(&self) -> &Settings {
        &self.merged
    }

    /// The merged settings for a file of `language` (a VS Code language id): every layer's
    /// `[language]` block applies on top of every layer's plain values, like VS Code. Built
    /// once per change of the layers and language.
    pub fn for_language(&self, language: &str) -> Rc<Settings> {
        if let Some(s) = self.scoped.borrow().get(language) {
            return s.clone();
        }
        let built = Rc::new(Settings::from_layers_scoped(
            self.layers().as_slice(),
            Some(language),
            self.application_layers().as_slice(),
        ));
        self.scoped
            .borrow_mut()
            .insert(language.to_string(), built.clone());
        built
    }

    /// The merged raw value of `key` (dotted), for settings without a typed field.
    pub fn value(&self, key: &str) -> Option<Value> {
        layer::merged_value(self.layers().as_slice(), key)
    }

    /// The merged raw value of `key` for a file of `language`.
    pub fn value_for_language(&self, language: &str, key: &str) -> Option<Value> {
        let layers = self.layers();
        let of = layers
            .iter()
            .rev()
            .find_map(|l| l.get_override(language, key));
        of.cloned().or_else(|| self.value(key))
    }

    /// The layers as settings files say them: the defaults, the user's and the folder's (of an
    /// untrusted folder only what it may set).
    pub fn layers_json(&self) -> [serde_json::Map<String, Value>; 3] {
        self.layers().map(Layer::to_settings)
    }

    /// Whether a `[language]` block of some layer sets `key` (VS Code `inspect(key,
    /// {overrideIdentifier}).overrideIdentifiers` includes `language`).
    pub fn has_language_override(&self, language: &str, key: &str) -> bool {
        self.layers()
            .iter()
            .any(|l| l.get_override(language, key).is_some())
    }

    /// `key` (dotted) as the user's `settings.json` holds it, if it does.
    pub fn user_value(&self, key: &str) -> Option<Value> {
        self.user.get(key).cloned()
    }

    /// `key` as the workspace file holds it, before the trust and scope filters.
    pub fn workspace_file_value(&self, key: &str) -> Option<Value> {
        self.workspace_unfiltered.get(key).cloned()
    }

    /// `key` in the defaults layer (settings notvscode reads; see `data/defaults.json`).
    pub fn default_value(&self, key: &str) -> Option<Value> {
        self.default.get(key).cloned()
    }

    fn layers(&self) -> [&Layer; 3] {
        [&self.default, &self.user, &self.workspace]
    }

    /// The layers application-scope settings (`security.workspace.trust.*`) are read from:
    /// never the workspace, whatever the filter did (a second line of defence).
    fn application_layers(&self) -> [&Layer; 2] {
        [&self.default, &self.user]
    }

    fn remerge(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.scoped.get_mut().clear();
        self.merged = Settings::from_layers_scoped(
            self.layers().as_slice(),
            None,
            self.application_layers().as_slice(),
        );
    }
}

fn parse_optional(text: Option<&str>) -> Result<Layer, SettingsError> {
    match text {
        None => Ok(Layer::empty()),
        Some(t) if t.trim().is_empty() => Ok(Layer::empty()),
        Some(t) => Layer::parse(t),
    }
}
