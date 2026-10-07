//! The Settings editor's tab (VS Code's `SettingsEditor2`): the state the commands drive. The
//! view over `nv_settings::editor_model` is built on top of this.
use crate::workbench::Workbench;
use gpui::{
    App, Context, FocusHandle, Focusable, IntoElement, Render, WeakEntity, Window, div, prelude::*,
};
use nv_settings::editor_model::Scope;

/// Where the keyboard is inside the editor (the context keys `inSettingsSearch`,
/// `settingsTocRowFocus` and `settingRowFocus` follow it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsFocus {
    #[default]
    None,
    Search,
    Toc,
    List,
    /// The control of the focused setting row.
    Control,
    /// The first row of the list (so Up goes back to the search box).
    FirstRow,
}

pub struct SettingsEditor {
    #[allow(dead_code)]
    wb: WeakEntity<Workbench>,
    pub(crate) scope: Scope,
    pub(crate) query: String,
    pub(crate) focus_target: SettingsFocus,
    /// Searches run in this editor, most recent last (`showPreviousSearch`).
    pub(crate) history: Vec<String>,
    pub(crate) history_cursor: Option<usize>,
    focus: FocusHandle,
}

impl SettingsEditor {
    pub(crate) fn new(wb: WeakEntity<Workbench>, cx: &mut Context<Self>) -> Self {
        Self {
            wb,
            scope: Scope::User,
            query: String::new(),
            focus_target: SettingsFocus::None,
            history: Vec::new(),
            history_cursor: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn focus_target(&self) -> SettingsFocus {
        self.focus_target
    }

    /// Show `query` in `scope`.
    pub fn show(&mut self, scope: Scope, query: &str, cx: &mut Context<Self>) {
        self.scope = scope;
        self.set_query(query, cx);
    }

    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.query != query {
            self.query = query.to_string();
            if !query.is_empty() && self.history.last().map(String::as_str) != Some(query) {
                self.history.push(query.to_string());
            }
            self.history_cursor = None;
        }
        cx.notify();
    }

    pub fn set_focus_target(&mut self, target: SettingsFocus, cx: &mut Context<Self>) {
        self.focus_target = target;
        cx.notify();
    }
}

impl Focusable for SettingsEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsEditor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("settings-editor")
            .track_focus(&self.focus)
            .size_full()
            .child(self.query.clone())
    }
}
