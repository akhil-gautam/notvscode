//! Zen Mode and the activity bar's visibility. VS Code 1.141.0: `Layout.toggleZenMode`,
//! `ZEN_MODE_EXIT_INFO` and the `zenMode.*` settings (`workbench.desktop.main.js`, search
//! `toggleZenMode(`); `workbench.action.toggleZenMode`, `exitZenMode` and
//! `toggleActivityBarVisibility`.
use crate::{
    focus_parts::FocusPart, globals::AppHandler, layout::ActivityBarLocation, tab_modes::ShowTabs,
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::Registry;
use nv_settings::SettingsStore;
use nv_workspace::session::ZenSession;

/// The `zenMode.*` settings (`registerConfiguration({ id: "zenMode", order: 9 })`).
#[derive(Clone, Debug, PartialEq)]
pub struct ZenSettings {
    pub full_screen: bool,
    pub center_layout: bool,
    pub show_tabs: ShowTabs,
    pub hide_status_bar: bool,
    pub hide_activity_bar: bool,
    pub hide_line_numbers: bool,
    pub restore: bool,
    pub silent_notifications: bool,
}

impl ZenSettings {
    /// Each key's value, or its default (all `true`, `showTabs` `multiple`) when the value is
    /// missing or of the wrong type. The old `zenMode.hideTabs: true` means `showTabs: single`.
    pub fn read(settings: &SettingsStore) -> ZenSettings {
        let flag = |key: &str| {
            settings
                .value(key)
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        };
        let show_tabs = match settings.value("zenMode.showTabs") {
            Some(v @ serde_json::Value::String(_))
                if matches!(v.as_str(), Some("multiple" | "single" | "none")) =>
            {
                ShowTabs::parse(Some(&v))
            }
            _ if settings.value("zenMode.hideTabs").and_then(|v| v.as_bool()) == Some(true) => {
                ShowTabs::Single
            }
            _ => ShowTabs::Multiple,
        };
        ZenSettings {
            full_screen: flag("zenMode.fullScreen"),
            center_layout: flag("zenMode.centerLayout"),
            show_tabs,
            hide_status_bar: flag("zenMode.hideStatusBar"),
            hide_activity_bar: flag("zenMode.hideActivityBar"),
            hide_line_numbers: flag("zenMode.hideLineNumbers"),
            restore: flag("zenMode.restore"),
            silent_notifications: flag("zenMode.silentNotifications"),
        }
    }
}

/// What entering Zen Mode changed, so leaving it undoes exactly that (`ZEN_MODE_EXIT_INFO`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZenExit {
    pub to_full_screen: bool,
    pub to_centered: bool,
    pub handle_dnd: bool,
    pub was_sidebar: bool,
    pub was_panel: bool,
    pub was_aux: bool,
}

impl ZenExit {
    /// The persisted form (`ZEN_MODE_EXIT_INFO`, a runtime state key of the workspace).
    pub fn to_session(&self) -> ZenSession {
        ZenSession {
            transitioned_to_full_screen: self.to_full_screen,
            transitioned_to_centered_layout: self.to_centered,
            handle_notification_do_not_disturb: self.handle_dnd,
            was_visible_sidebar: self.was_sidebar,
            was_visible_panel: self.was_panel,
            was_visible_aux: self.was_aux,
        }
    }

    pub fn from_session(saved: &ZenSession) -> ZenExit {
        ZenExit {
            to_full_screen: saved.transitioned_to_full_screen,
            to_centered: saved.transitioned_to_centered_layout,
            handle_dnd: saved.handle_notification_do_not_disturb,
            was_sidebar: saved.was_visible_sidebar,
            was_panel: saved.was_visible_panel,
            was_aux: saved.was_visible_aux,
        }
    }
}

/// Zen Mode while it is on.
pub struct ZenState {
    pub exit: ZenExit,
    /// The part that had the focus when Zen Mode began.
    pub focused: FocusPart,
    /// Whether Zen Mode hides the status bar / the activity bar right now (flipped by their
    /// toggle commands and by a changed `zenMode.*` setting).
    pub status_bar_hidden: bool,
    pub activity_bar_hidden: bool,
    /// The values applied last, to see which key changed.
    pub settings: ZenSettings,
}

/// The settings the chrome reads on every frame, read again only when the settings change
/// (by revision), so a frame allocates nothing for them.
#[derive(Clone, Debug)]
pub(crate) struct ChromeSettings {
    pub show_tabs: ShowTabs,
    pub tab_sizing_fit: bool,
    pub wrap_tabs: bool,
    pub centered_auto_resize: bool,
    pub centered_fixed_width: bool,
    pub zen: ZenSettings,
}

impl ChromeSettings {
    pub(crate) fn read(settings: &SettingsStore) -> ChromeSettings {
        let flag = |key: &str, default: bool| {
            settings
                .value(key)
                .and_then(|v| v.as_bool())
                .unwrap_or(default)
        };
        ChromeSettings {
            show_tabs: ShowTabs::parse(settings.value("workbench.editor.showTabs").as_ref()),
            tab_sizing_fit: settings
                .value("workbench.editor.tabSizing")
                .as_ref()
                .and_then(|v| v.as_str())
                .unwrap_or("fit")
                == "fit",
            wrap_tabs: flag("workbench.editor.wrapTabs", false),
            centered_auto_resize: flag("workbench.editor.centeredLayoutAutoResize", true),
            centered_fixed_width: flag("workbench.editor.centeredLayoutFixedWidth", false),
            zen: ZenSettings::read(settings),
        }
    }
}

impl Workbench {
    pub fn zen_mode_active(&self) -> bool {
        self.zen.is_some()
    }

    /// The `zenMode.*` values in force (those Zen Mode applied last while it is on).
    pub(crate) fn zen_settings(&self) -> &ZenSettings {
        match &self.zen {
            Some(zen) => &zen.settings,
            None => &self.chrome.zen,
        }
    }

    /// Whether the status bar is drawn: Zen Mode's override while it is on, else the user's
    /// `workbench.statusBar.visible`.
    pub fn status_bar_shown(&self) -> bool {
        match &self.zen {
            Some(zen) => !zen.status_bar_hidden,
            None => self.status.visible,
        }
    }

    /// Whether the activity bar is drawn: Zen Mode's override while it is on, else
    /// `workbench.activityBar.location` is not `hidden`.
    pub fn activity_bar_shown(&self) -> bool {
        match &self.zen {
            Some(zen) => !zen.activity_bar_hidden,
            None => self.activity_bar_location != ActivityBarLocation::Hidden,
        }
    }

    /// The activity bar's width in the row of cards: its own width, or nothing while hidden.
    pub(crate) fn activity_bar_width(&self) -> f32 {
        if self.activity_bar_shown() {
            crate::layout::ACTIVITY_BAR_WIDTH
        } else {
            0.0
        }
    }

    /// The status bar's height under the cards: its own height, or nothing while hidden.
    pub(crate) fn status_bar_height(&self) -> f32 {
        if self.status_bar_shown() {
            crate::layout::STATUS_BAR_HEIGHT
        } else {
            0.0
        }
    }

    /// `inZenMode` with `zenMode.hideLineNumbers`: the editors show no line numbers
    /// (7A-1's `editor.lineNumbers` treats a true seam as `off`).
    pub fn zen_hides_line_numbers(&self) -> bool {
        self.zen
            .as_ref()
            .is_some_and(|zen| zen.settings.hide_line_numbers)
    }

    /// `workbench.action.toggleZenMode`.
    pub fn toggle_zen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zen.is_some() {
            self.leave_zen_mode(window, cx);
        } else {
            self.enter_zen_mode(None, window, cx);
        }
    }

    /// What leaving Zen Mode would bring back, while the window is in it: the part of the
    /// session that survives a restart (`ZEN_MODE_EXIT_INFO`).
    pub fn zen_exit_info(&self) -> Option<ZenExit> {
        self.zen.as_ref().map(|zen| zen.exit.clone())
    }

    /// A window closed in Zen Mode starts in it again (`toggleZenMode(false, true)`): nothing
    /// is recorded, the stored exit information is read back (`getRuntimeValue(
    /// ZEN_MODE_EXIT_INFO)`), so leaving Zen Mode brings back the parts that were shown before
    /// it, un-centres and leaves full screen as the first session would have. Without stored
    /// information leaving re-shows nothing. Call it only when `zenMode.restore` holds.
    pub fn restore_zen_mode(
        &mut self,
        exit: Option<ZenExit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.zen.is_none() {
            self.enter_zen_mode(Some(exit.unwrap_or_default()), window, cx);
        }
    }

    /// A saved Zen Mode state with `zenMode.restore` off: the window does not start in Zen
    /// Mode, and the exit that would have run does: the parts Zen Mode had hidden come back,
    /// the layout is un-centred, Do Not Disturb goes off and full screen is left
    /// (`toggleZenMode` leaving, with the stored `ZEN_MODE_EXIT_INFO`).
    pub(crate) fn drop_saved_zen_mode(
        &mut self,
        saved: &ZenSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let exit = ZenExit::from_session(saved);
        self.panel_visible |= exit.was_panel;
        self.aux_visible |= exit.was_aux;
        self.sidebar_visible |= exit.was_sidebar;
        if exit.to_centered {
            self.set_centered(false, window, cx);
        }
        if exit.handle_dnd {
            self.set_do_not_disturb(false, cx);
        }
        if exit.to_full_screen && window.is_fullscreen() {
            window.toggle_fullscreen();
            self.fullscreen = window.is_fullscreen();
        }
    }

    fn enter_zen_mode(
        &mut self,
        restored: Option<ZenExit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Zen Mode hides the secondary side bar, which un-maximizes it: leaving Zen Mode finds
        // the parts from before.
        self.leave_aux_maximized(cx);
        let settings = ZenSettings::read(&self.settings);
        let focused = self.focused_part(window, cx).unwrap_or(FocusPart::Editor);
        // `r = !mainWindowFullscreen && zenMode.fullScreen`, also for a restore (where it is
        // not recorded).
        let to_full_screen = !window.is_fullscreen() && settings.full_screen;
        let exit = if let Some(stored) = restored {
            stored
        } else {
            ZenExit {
                to_full_screen,
                to_centered: !self.centered_flag() && settings.center_layout,
                handle_dnd: !self.notifications().do_not_disturb(),
                was_sidebar: self.sidebar_visible,
                was_panel: self.panel_visible,
                was_aux: self.aux_visible,
            }
        };
        let handle_dnd = exit.handle_dnd;
        self.activity_setting_changed = false;
        self.zen = Some(ZenState {
            exit,
            focused,
            // A bar the user already hid stays hidden.
            status_bar_hidden: settings.hide_status_bar || !self.status.visible,
            activity_bar_hidden: settings.hide_activity_bar
                || self.activity_bar_location == ActivityBarLocation::Hidden,
            settings: settings.clone(),
        });
        // The panel, the secondary side bar and the side bar always go; none of them takes
        // the focus (it is put back at the end). Hiding a maximized panel un-maximizes it
        // (`e&&n&&this.toggleMaximizedPanel()`). The grid's own maximize and sizes are not
        // touched, as in the bundle.
        self.panel_visible = false;
        self.panel_maximized = false;
        self.aux_visible = false;
        self.sidebar_visible = false;
        if settings.silent_notifications && handle_dnd {
            self.set_do_not_disturb(true, cx);
        }
        if settings.center_layout {
            self.set_centered(true, window, cx);
        }
        if to_full_screen {
            window.toggle_fullscreen();
            self.fullscreen = window.is_fullscreen();
        }
        self.restyle_editors(cx);
        self.restore_focus_after_zen(focused, window, cx);
        self.note_session_dirty(cx);
        cx.notify();
    }

    pub(crate) fn leave_zen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zen) = self.zen.take() else { return };
        let exit = zen.exit;
        if exit.was_panel {
            self.panel_visible = true;
        }
        if exit.was_aux {
            self.aux_visible = true;
        }
        if exit.was_sidebar {
            self.sidebar_visible = true;
        }
        // The activity bar and the status bar follow the user's own values again
        // (`getRuntimeValue(ACTIVITYBAR_HIDDEN, true)`): see `activity_bar_shown`.
        if exit.to_centered {
            self.set_centered(false, window, cx);
        }
        if exit.handle_dnd {
            self.set_do_not_disturb(false, cx);
        }
        // `r = transitionedToFullScreen && mainWindowFullscreen`.
        let leave_full_screen = exit.to_full_screen && window.is_fullscreen();
        self.restyle_editors(cx);
        self.restore_focus_after_zen(zen.focused, window, cx);
        if leave_full_screen {
            window.toggle_fullscreen();
            self.fullscreen = window.is_fullscreen();
        }
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// The part that had the focus gets it back when it is visible, else the editor does;
    /// not while a quick pick or a menu is up (it owns the keyboard).
    fn restore_focus_after_zen(
        &mut self,
        part: FocusPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quick.is_some() || self.context_menu.is_some() {
            return;
        }
        if self.part_visible(part) {
            self.focus_part(part, window, cx);
        } else {
            self.focus_active_editor(window, cx);
        }
    }

    /// Read the settings the chrome keeps (when the settings changed, by revision) and follow
    /// `workbench.activityBar.location`: only a change of the setting moves the location, so
    /// a toggle that could not be written stays until the setting itself changes.
    pub(crate) fn sync_chrome_settings(&mut self) {
        let revision = self.settings.revision();
        if revision == self.chrome_revision {
            return;
        }
        self.chrome_revision = revision;
        self.chrome = ChromeSettings::read(&self.settings);
        self.sync_position_settings();
        let seen = ActivityBarLocation::parse(
            self.settings
                .value("workbench.activityBar.location")
                .as_ref(),
        );
        if seen != self.activity_bar_seen {
            self.activity_bar_seen = seen;
            self.activity_bar_location = seen;
            self.activity_setting_changed = true;
        }
        if self.activity_bar_location != ActivityBarLocation::Hidden {
            self.remembered_activity_bar = self.activity_bar_location;
        }
    }

    /// A changed setting while Zen Mode is on applies at once, key by key (`zenMode.*` and
    /// `workbench.activityBar.location`).
    pub(crate) fn apply_zen_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zen) = &self.zen else { return };
        let old = zen.settings.clone();
        let handle_dnd = zen.exit.handle_dnd;
        let new = ZenSettings::read(&self.settings);
        let location_hidden = self.activity_bar_location == ActivityBarLocation::Hidden;
        let location_changed = std::mem::take(&mut self.activity_setting_changed);
        let user_status_hidden = !self.status.visible;
        if let Some(zen) = &mut self.zen {
            if new.hide_activity_bar != old.hide_activity_bar || location_changed {
                zen.activity_bar_hidden = new.hide_activity_bar || location_hidden;
            }
            if new.hide_status_bar != old.hide_status_bar {
                zen.status_bar_hidden = new.hide_status_bar || user_status_hidden;
            }
            zen.settings = new.clone();
        }
        if new.center_layout != old.center_layout {
            self.set_centered(new.center_layout, window, cx);
        }
        if new.silent_notifications != old.silent_notifications && handle_dnd {
            self.set_do_not_disturb(new.silent_notifications, cx);
        }
        cx.notify();
    }

    /// `workbench.action.toggleActivityBarVisibility`: a hidden bar goes back to the last
    /// visible position, else the position is remembered and the bar hidden.
    pub fn toggle_activity_bar_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.activity_bar_shown();
        let next = if self.activity_bar_location == ActivityBarLocation::Hidden {
            self.remembered_activity_bar
        } else if shown {
            self.remembered_activity_bar = self.activity_bar_location;
            ActivityBarLocation::Hidden
        } else {
            // Zen Mode hides a bar the setting shows: the toggle shows it.
            self.activity_bar_location
        };
        self.activity_bar_location = next;
        if let Some(zen) = &mut self.zen {
            zen.activity_bar_hidden = shown;
        }
        self.write_activity_bar_location(next, window, cx);
        cx.notify();
    }
}

impl Workbench {
    /// `workbench.action.activityBarLocation.{default,hide}`: the commands write
    /// `workbench.activityBar.location` (`updateValue`); the window follows even when there
    /// is no settings file to write.
    pub fn set_activity_bar_location(
        &mut self,
        location: ActivityBarLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if location != ActivityBarLocation::Hidden {
            self.remembered_activity_bar = location;
        } else if self.activity_bar_location != ActivityBarLocation::Hidden {
            self.remembered_activity_bar = self.activity_bar_location;
        }
        self.activity_bar_location = location;
        if let Some(zen) = &mut self.zen {
            zen.activity_bar_hidden =
                zen.settings.hide_activity_bar || location == ActivityBarLocation::Hidden;
        }
        self.write_activity_bar_location(location, window, cx);
        cx.notify();
    }

    fn write_activity_bar_location(
        &mut self,
        location: ActivityBarLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write_user_setting(
            "workbench.activityBar.location",
            location.as_str().into(),
            window,
            cx,
        )
        .ok();
    }
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    use crate::commands::register_on_workbench;
    register_on_workbench(
        reg,
        "workbench.action.activityBarLocation.default",
        "Move Activity Bar to Side",
        Some("View"),
        |wb, window, cx| wb.set_activity_bar_location(ActivityBarLocation::Default, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.activityBarLocation.hide",
        "Hide Activity Bar",
        Some("View"),
        |wb, window, cx| wb.set_activity_bar_location(ActivityBarLocation::Hidden, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.toggleZenMode",
        "Toggle Zen Mode",
        Some("View"),
        |wb, window, cx| wb.toggle_zen_mode(window, cx),
    );
    // `Escape Escape` while in Zen Mode; the keymap lists it first, which is the lowest
    // priority (weight -900), so an editor's or a widget's own Escape wins.
    register_on_workbench(
        reg,
        "workbench.action.exitZenMode",
        "Exit Zen Mode",
        None,
        |wb, window, cx| {
            if wb.zen_mode_active() {
                wb.toggle_zen_mode(window, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "workbench.action.toggleActivityBarVisibility",
        "Toggle Activity Bar Visibility",
        None,
        |wb, window, cx| wb.toggle_activity_bar_visibility(window, cx),
    );
}
