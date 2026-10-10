//! The editor tab modes: `workbench.editor.showTabs` is `multiple` (today's strip), `single`
//! (only the active editor's tab) or `none` (no tab row), and the six commands that write it
//! or `zenMode.showTabs`. VS Code 1.141.0: `workbench.action.showMultipleEditorTabs` (nls
//! 7175), `showEditorTab` (7179), `hideEditorTabs` (7097) and the `zen*` forms (7177, 7181,
//! 7099); the old boolean migrates `true` to `multiple` and `false` to `single`.
use crate::{globals::AppHandler, workbench::Workbench};
use gpui::{App, Context};
use nv_command::Registry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowTabs {
    Multiple,
    Single,
    None,
}

impl ShowTabs {
    /// `true` is `multiple`, `false` is `single`, a known string is itself, anything else
    /// (a wrong type, an unknown string, no value) is `multiple`.
    pub fn parse(v: Option<&serde_json::Value>) -> ShowTabs {
        match v {
            Some(serde_json::Value::Bool(false)) => ShowTabs::Single,
            Some(serde_json::Value::String(s)) => match s.as_str() {
                "single" => ShowTabs::Single,
                "none" => ShowTabs::None,
                _ => ShowTabs::Multiple,
            },
            _ => ShowTabs::Multiple,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ShowTabs::Multiple => "multiple",
            ShowTabs::Single => "single",
            ShowTabs::None => "none",
        }
    }
}

impl Workbench {
    /// The tab mode in force: Zen Mode's `zenMode.showTabs` while it is on, else
    /// `workbench.editor.showTabs`.
    pub fn tabs_mode(&self) -> ShowTabs {
        match &self.zen {
            Some(zen) => zen.settings.show_tabs,
            None => self.chrome.show_tabs,
        }
    }
}

/// Write `key` = `mode` unless the setting already holds it. The window follows the setting
/// when the file is applied; with no settings file loaded the write fails and nothing changes.
fn write_tabs(cx: &mut App, key: &'static str, current: ShowTabs, mode: ShowTabs) {
    if current == mode {
        return;
    }
    let value = serde_json::to_string(mode.as_str()).unwrap_or_default();
    if let Err(err) = crate::settings::write_user_setting(cx, key, &value) {
        tracing::warn!(%err, key, "tab mode not written");
    }
}

fn register_mode(
    reg: &mut Registry<AppHandler>,
    id: &'static str,
    title: &'static str,
    key: &'static str,
    mode: ShowTabs,
    in_zen: bool,
) {
    // Each command acts only where VS Code's precondition holds: the plain forms outside Zen
    // Mode, the Zen forms inside it (the write is also skipped when the value already holds).
    let run = move |wb: &mut Workbench, _: &mut gpui::Window, cx: &mut Context<Workbench>| {
        if wb.zen_mode_active() != in_zen {
            return;
        }
        let current = if in_zen {
            wb.zen_settings().show_tabs
        } else {
            wb.chrome.show_tabs
        };
        write_tabs(cx, key, current, mode);
    };
    crate::commands::register_on_workbench(reg, id, title, Some("View"), run);
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    const KEY: &str = "workbench.editor.showTabs";
    const ZEN_KEY: &str = "zenMode.showTabs";
    for (id, title, mode) in [
        (
            "workbench.action.showMultipleEditorTabs",
            "Show Multiple Editor Tabs",
            ShowTabs::Multiple,
        ),
        (
            "workbench.action.showEditorTab",
            "Show Single Editor Tab",
            ShowTabs::Single,
        ),
        (
            "workbench.action.hideEditorTabs",
            "Hide Editor Tabs",
            ShowTabs::None,
        ),
    ] {
        register_mode(reg, id, title, KEY, mode, false);
    }
    for (id, title, mode) in [
        (
            "workbench.action.zenShowMultipleEditorTabs",
            "Show Multiple Editor Tabs in Zen Mode",
            ShowTabs::Multiple,
        ),
        (
            "workbench.action.zenShowEditorTab",
            "Show Single Editor Tab in Zen Mode",
            ShowTabs::Single,
        ),
        (
            "workbench.action.zenHideEditorTabs",
            "Hide Editor Tabs in Zen Mode",
            ShowTabs::None,
        ),
    ] {
        register_mode(reg, id, title, ZEN_KEY, mode, true);
    }
}
