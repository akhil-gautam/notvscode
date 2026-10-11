//! The one adapter from the app's settings to `nv_scm`'s [`SettingSource`], and the
//! process-wide git settings that follow them: what `git.useIntegratedAskPass` and
//! `git.useEditorAsCommitInput` do to every git process's environment, and which commands'
//! output `git.commandsToLog` puts in the Git channel.
use crate::workbench::Workbench;
use nv_scm::{GitSettings, SettingSource};
use nv_settings::SettingsStore;
use serde_json::Value;
use std::collections::BTreeMap;

/// The merged settings (defaults, user, workspace) as nv_scm reads them. A value of the wrong
/// type is no value, so the extension's default stands.
pub(crate) struct StoreSource<'a>(pub(crate) &'a SettingsStore);

impl SettingSource for StoreSource<'_> {
    fn bool(&self, key: &str) -> Option<bool> {
        self.0.value(key)?.as_bool()
    }

    fn u64(&self, key: &str) -> Option<u64> {
        self.0.value(key)?.as_u64()
    }

    fn string(&self, key: &str) -> Option<String> {
        match self.0.value(key)? {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    fn strings(&self, key: &str) -> Option<Vec<String>> {
        let Value::Array(items) = self.0.value(key)? else {
            return None;
        };
        Some(
            items
                .into_iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s),
                    _ => None,
                })
                .collect(),
        )
    }

    fn bool_map(&self, key: &str) -> Option<BTreeMap<String, bool>> {
        let Value::Object(map) = self.0.value(key)? else {
            return None;
        };
        Some(
            map.into_iter()
                .filter_map(|(k, v)| Some((k, v.as_bool()?)))
                .collect(),
        )
    }
}

impl Workbench {
    /// The `git.*` settings as they are now.
    pub fn git_settings(&self) -> GitSettings {
        GitSettings::read(&StoreSource(&self.settings))
    }

    /// Hand the settings that act on every git process to the process-wide code: the askpass
    /// and editor environment (`git.useIntegratedAskPass`, `git.useEditorAsCommitInput`) and
    /// `git.commandsToLog` for the process-wide Git log. Called whenever the settings are
    /// applied.
    pub(crate) fn apply_git_settings(&self) {
        let settings = self.git_settings();
        nv_git::askpass::set_enabled(
            settings.use_integrated_ask_pass,
            settings.use_editor_as_commit_input,
        );
        nv_scm::set_commands_to_log(settings.commands_to_log);
    }
}
