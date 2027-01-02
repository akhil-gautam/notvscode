//! Notifications in the workbench (P7B-T12): the toasts and the notification center that draw
//! over the window, the bell in the status bar, do-not-disturb, the `notifications.*` and
//! `notification.*` commands, and where errors go (VS Code's `NotificationsToasts` `mK`,
//! `NotificationsCenter` `Vj`, `NotificationsStatus` `rst` and `notificationsCommands`).
//!
//! The model and the toast timing live in `nv_workspace::notifications`; the row widget in
//! `nv_widgets::toast`. This module holds them together: it takes the model's changes after
//! every update ([`Workbench::pump_notifications`]), keeps the bell's counters, owns the
//! keyboard focus of the rows and draws the two layers.
use crate::{
    commands::register_on_workbench,
    context_menus::{MenuTarget, Restore, pointer_anchor},
    globals::{AppHandler, ThemeExt},
    layout as l,
    lists::ListMove,
    quick_input::QuickKind,
    statusbar::{Align, Kind, StatusEntry},
    theme_ext::color,
    workbench::{MessageSource, Workbench},
};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, ListAlignment, ListSizingBehavior,
    ListState, ParentElement, Styled, Task, Window, div, list, prelude::*, px,
};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_palette::QuickPickItem;
use nv_widgets::{
    context_menu::Entry,
    toast::{
        ToastColors, ToastHandlers, ToastProgress, ToastProps, ToastRow, ToastSegment,
        ToastSeverity,
    },
};
use nv_workspace::notifications::{
    Change, Notification, NotificationId, NotificationModel, NotificationSpec, Progress, Segment,
    Severity, Source, ToastEnv, ToastQueue,
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

/// `MAX_DIMENSIONS` of the center and the toasts' `MAX_WIDTH`.
const MAX_WIDTH: f32 = 450.;
const MAX_HEIGHT: f32 = 400.;
/// The center list's height leaves room for the header, the bundle's assumed status bar and
/// title bar heights (22 each) and a margin of 24.
const HEADER: f32 = 35.;
const ASSUMED_BAR: f32 = 22.;
const MARGIN: f32 = 24.;
/// Both layers keep 8 px (`spacing.size80`) of the window's width free on each side.
const SIDE_MARGIN: f32 = 16.;
/// `MAX_NOTIFICATION_SOURCES`: sources the Do Not Disturb menu lists before "More...".
const MAX_SOURCES: usize = 10;

/// Id prefix of the notification menus' rows (they are not commands).
pub const MENU_PREFIX: &str = "notifications.menu:";

/// The text the remote entry and a missing remote server show.
pub const REMOTE_UNAVAILABLE: &str = "Remote development is not available in notvscode.";

/// The bell's icon (`updateNotificationsCenterStatusItem`): a dot for new notifications or
/// progress, a slash while do-not-disturb is on.
pub fn bell_text(has_new_or_progress: bool, dnd: bool) -> &'static str {
    match (dnd, has_new_or_progress) {
        (false, false) => "$(bell)",
        (false, true) => "$(bell-dot)",
        (true, false) => "$(bell-slash)",
        (true, true) => "$(bell-slash-dot)",
    }
}

/// The bell's tooltip (`getTooltip`, nls 7947-7958); do-not-disturb overwrites it.
pub fn bell_tooltip(
    center_visible: bool,
    total: usize,
    new_count: usize,
    in_progress: usize,
    dnd: bool,
) -> String {
    if dnd {
        return "Do Not Disturb Mode is Enabled".into();
    }
    if center_visible {
        return "Hide Notifications".into();
    }
    if total == 0 {
        return "No Notifications".into();
    }
    let new = match new_count {
        0 => "No New Notifications".to_string(),
        1 => "1 New Notification".to_string(),
        n => format!("{n} New Notifications"),
    };
    if in_progress == 0 {
        new
    } else {
        format!("{new} ({in_progress} in progress)")
    }
}

/// The center's `(width, height)` for a window: width `min(450, w - 16)`, height
/// `min(400, h - 35 - 22 - 22 - 24)`, where the 22s count only while the status bar and the
/// title bar show.
pub fn center_size(window: (f32, f32), status_bar: bool, title_bar: bool) -> (f32, f32) {
    let bars = ASSUMED_BAR * (u8::from(status_bar) + u8::from(title_bar)) as f32;
    (
        toast_width(window.0),
        (window.1 - HEADER - bars - MARGIN).clamp(0., MAX_HEIGHT),
    )
}

/// `--vscode-shadow-lg`, `0 0 12px rgba(0, 0, 0, .14)`: the shadow of the toasts and the center
/// (gpui's own `shadow_lg()` is Tailwind's two-layer one).
pub fn shadow_lg() -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., 0.14),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(12.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Whether the center draws a 1 px `notifications.border` line under row `index` of `total`.
pub fn center_row_separator(index: usize, total: usize) -> bool {
    index + 1 < total
}

/// The corners of row `index` of `total` in the center: the last row rounds its bottom ones
/// (`.monaco-list-row:last-child{border-radius:0 0 large large}`, modern layout).
fn center_row_corner_radii(index: usize, total: usize) -> gpui::Corners<gpui::Pixels> {
    let mut radii = gpui::Corners::default();
    if index + 1 == total {
        radii.bottom_left = px(l::NOTIFICATION_CENTER_RADIUS);
        radii.bottom_right = px(l::NOTIFICATION_CENTER_RADIUS);
    }
    radii
}

/// A toast's width: `min(450, w - 16)`.
pub fn toast_width(window_width: f32) -> f32 {
    (window_width - SIDE_MARGIN).clamp(0., MAX_WIDTH)
}

/// What the workbench keeps of the notifications.
#[derive(Default)]
pub(crate) struct NotificationsState {
    pub model: NotificationModel,
    pub toasts: ToastQueue,
    pub center_visible: bool,
    /// `newNotificationsCount`: additions while the center was closed.
    pub new_count: usize,
    /// Toasts the mouse is over: they stay.
    pub hover: HashSet<NotificationId>,
    /// The row that has the keyboard (`notificationFocus`).
    pub focused: Option<NotificationId>,
    handles: HashMap<NotificationId, FocusHandle>,
    timer: Option<Task<()>>,
    /// The model changed where no context was at hand (`show_error`): the next frame takes
    /// the changes.
    pub dirty: bool,
    /// Whether the window is active, as of the last frame or activation change.
    pub window_active: bool,
    /// The editor gets the focus back at the next frame (the center emptied itself).
    refocus_editor: bool,
    /// The center's list: only the rows in view are built.
    list: Option<ListState>,
    /// A notification's content or expansion changed: the list measures its rows again.
    list_stale: bool,
    /// Rows the center built in the last frame it drew.
    pub rows_built: usize,
    /// A page move scrolled the list and waits for the frames that measure the rows it reaches.
    page_pending: Option<PendingPage>,
}

/// The second half of a page move: it runs only while the row it started from keeps the focus
/// in the open center (another key, a click or closing the center drops it).
#[derive(Clone, Copy, Debug)]
struct PendingPage {
    down: bool,
    frames_left: u8,
    from: NotificationId,
}

impl NotificationsState {
    /// The state a new window starts with: do-not-disturb and the silenced sources come from
    /// the storage; a malformed value reads as "off".
    pub(crate) fn load(cx: &App) -> Self {
        let mut state = Self {
            window_active: true,
            ..Self::default()
        };
        if let Some(storage) = crate::folder::storage(cx) {
            state.model.set_do_not_disturb(storage.notifications_dnd);
            for id in &storage.notifications_silenced {
                state.model.set_source_silenced(id, true);
            }
        }
        state
    }

    fn handle(&mut self, id: NotificationId, cx: &mut App) -> FocusHandle {
        self.handles
            .entry(id)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }
}

/// A chosen row of a notification menu.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MenuAction<'a> {
    ToggleDoNotDisturb,
    ToggleSource(&'a str),
    MoreSources,
    SecondaryAction(NotificationId, usize),
    CopyText(NotificationId),
}

pub(crate) fn parse_menu_id(id: &str) -> Option<MenuAction<'_>> {
    let rest = id.strip_prefix(MENU_PREFIX)?;
    if rest == "dnd" {
        return Some(MenuAction::ToggleDoNotDisturb);
    }
    if rest == "more" {
        return Some(MenuAction::MoreSources);
    }
    if let Some(source) = rest.strip_prefix("source:") {
        return Some(MenuAction::ToggleSource(source));
    }
    if let Some(copy) = rest.strip_prefix("copy:") {
        return Some(MenuAction::CopyText(NotificationId(copy.parse().ok()?)));
    }
    let (n, i) = rest.strip_prefix("action:")?.split_once(':')?;
    Some(MenuAction::SecondaryAction(
        NotificationId(n.parse().ok()?),
        i.parse().ok()?,
    ))
}

/// The rows of the sources picker (`Select sources to enable all notifications from`).
pub struct SourcePick {
    /// Source ids, one per shown row.
    pub rows: Vec<String>,
}

fn severity_of(s: Severity) -> ToastSeverity {
    match s {
        Severity::Info => ToastSeverity::Info,
        Severity::Warning => ToastSeverity::Warning,
        Severity::Error => ToastSeverity::Error,
    }
}

fn props_of(n: &Notification, width: f32) -> ToastProps {
    ToastProps {
        severity: severity_of(n.severity()),
        segments: n
            .segment_slice()
            .iter()
            .map(|s| match s {
                Segment::Text(t) => ToastSegment::Text(t.clone()),
                Segment::Link { label, target } => ToastSegment::Link {
                    label: label.clone(),
                    target: target.clone(),
                },
            })
            .collect(),
        source: n.source_label().map(str::to_string),
        expanded: n.expanded(),
        can_collapse: n.can_collapse(),
        primary: n
            .actions()
            .primary
            .iter()
            .map(|a| a.label.clone())
            .collect(),
        has_secondary: !n.actions().secondary.is_empty(),
        progress: match n.progress() {
            Some(Progress::Total { total, worked }) if *total > 0 => Some(ToastProgress::Fraction(
                (*worked as f32 / *total as f32).min(1.),
            )),
            Some(Progress::Infinite | Progress::Total { .. }) => Some(ToastProgress::Infinite),
            Some(Progress::Done) | None => None,
        },
        width,
    }
}

/// Runs `f` on `wb` and this window once the current event is over.
fn later(
    wb: &Entity<Workbench>,
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) {
    let wb = wb.clone();
    window.defer(cx, move |window, cx| {
        wb.update(cx, |wb, cx| f(wb, window, cx));
    });
}

pub(crate) fn spec_of(severity: Severity, message: String) -> NotificationSpec {
    NotificationSpec {
        severity: Some(severity),
        message,
        ..NotificationSpec::default()
    }
}

impl Workbench {
    // ---- adding and closing ----

    /// Shows a notification (`INotificationService.notify`): `None` for an empty message.
    pub fn notify(
        &mut self,
        spec: NotificationSpec,
        cx: &mut Context<Self>,
    ) -> Option<NotificationId> {
        let id = self.notif.model.notify(spec);
        self.pump_notifications(cx);
        id
    }

    pub fn notify_info(
        &mut self,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Option<NotificationId> {
        self.notify(spec_of(Severity::Info, text.into()), cx)
    }

    pub fn notify_warning(
        &mut self,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Option<NotificationId> {
        self.notify(spec_of(Severity::Warning, text.into()), cx)
    }

    pub fn notify_error(
        &mut self,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Option<NotificationId> {
        self.notify(spec_of(Severity::Error, text.into()), cx)
    }

    /// Shows `text` as an error that stays until it is closed. Unlike [`Self::notify_error`]
    /// it needs no context: the next frame takes it up.
    pub fn show_error(&mut self, text: impl Into<String>) {
        self.notif
            .model
            .notify(spec_of(Severity::Error, text.into()));
        self.notif.dirty = true;
    }

    /// An error the keyed `source` replaces and later clears (`open:{path}`, `save:{doc}`,
    /// `settings:user`, `settings:workspace`).
    pub(crate) fn show_keyed_error(&mut self, source: &MessageSource, text: String) {
        let mut spec = spec_of(Severity::Error, text);
        spec.id = Some(source.key());
        self.notif.model.notify(spec);
        self.notif.dirty = true;
    }

    /// Closes the error `source` set, if it is showing.
    pub(crate) fn clear_message(&mut self, source: &MessageSource) {
        if self.notif.model.close_key(&source.key()) {
            self.notif.dirty = true;
        }
    }

    pub fn notifications(&self) -> &NotificationModel {
        &self.notif.model
    }

    /// Whether an error with this notification key (one `MessageSource::Open` key) is showing.
    pub(crate) fn has_open_error_key(&self, key: &str) -> bool {
        self.notif
            .model
            .items()
            .iter()
            .any(|n| n.key().is_some_and(|k| k == key))
    }

    /// Whether the center's list has no pending re-measure. For tests.
    #[doc(hidden)]
    pub fn notif_list_is_fresh(&self) -> bool {
        !self.notif.list_stale
    }

    /// How many rows the center built in its last frame. For tests.
    #[doc(hidden)]
    pub fn notification_rows_built(&self) -> usize {
        self.notif.rows_built
    }

    /// The text of the newest error.
    pub(crate) fn newest_error(&self) -> Option<String> {
        self.notif
            .model
            .items()
            .iter()
            .find(|n| n.severity() == Severity::Error)
            .map(|n| n.text().to_string())
    }

    pub fn close_notification(
        &mut self,
        id: NotificationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_notification_row(id, window, cx) {
            self.question_dismissed(id, window, cx);
        }
    }

    /// Close `id` and move the focus on; `false` if it was not there.
    fn close_notification_row(
        &mut self,
        id: NotificationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let next = (self.notif.focused == Some(id))
            .then(|| self.neighbour_of(id))
            .flatten();
        if !self.notif.model.close(id) {
            return false;
        }
        self.pump_notifications(cx);
        // The row that had the keys went away: the next row takes them, else the editor.
        match next {
            Some(next) if self.notif.model.get(next).is_some() => {
                self.notif.refocus_editor = false;
                self.focus_notification(next, window, cx);
            }
            _ => {
                if std::mem::take(&mut self.notif.refocus_editor) {
                    self.focus_main_part(window, cx);
                }
            }
        }
        true
    }

    /// The row to move to when `id` goes away: the next one in the list, else the previous.
    fn neighbour_of(&self, id: NotificationId) -> Option<NotificationId> {
        let order = self.focus_order();
        let at = order.iter().position(|n| *n == id)?;
        order
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|p| order.get(p)))
            .copied()
    }

    /// The rows the keys move through: the toasts, or the center's list.
    fn focus_order(&self) -> Vec<NotificationId> {
        if self.notif.center_visible {
            self.notif.model.items().iter().map(|n| n.id()).collect()
        } else {
            self.notif.toasts.visible()
        }
    }

    pub fn toggle_notification(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        self.notif.model.toggle(id);
        self.pump_notifications(cx);
    }

    /// The button `index` of notification `id`: its command runs, and the notification closes
    /// unless it is still working.
    pub fn run_notification_action(
        &mut self,
        id: NotificationId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.notif.model.get(id) else {
            return;
        };
        let action = n.actions().primary.get(index);
        let (command, run) = (
            action.and_then(|a| a.command.clone()),
            action.and_then(|a| a.run.clone()),
        );
        let keep = n.has_active_progress();
        if let Some(command) = command {
            if command == crate::git_clone::CANCEL_CLONE_COMMAND {
                // Each clone's button cancels that clone (a waiting one too).
                self.cancel_clone_of(id, cx);
            } else {
                self.run_command(&command, window, cx);
            }
        }
        if let Some(run) = run {
            self.run_notification_closure(run, window, cx);
        }
        if !keep {
            // Answered by the button, not dismissed.
            self.close_notification_row(id, window, cx);
        }
    }

    /// A button that is not a command (the bundle's action closure).
    fn run_notification_closure(
        &mut self,
        run: nv_workspace::notifications::ActionRun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match run {
            nv_workspace::notifications::ActionRun::OpenUserSettings { query } => {
                self.open_settings_query(Some(&query), window, cx);
            }
            nv_workspace::notifications::ActionRun::Document { doc, action } => {
                self.run_document_action(doc, action, window, cx);
            }
            nv_workspace::notifications::ActionRun::RetrySettingWrite {
                workspace,
                key,
                value,
            } => self.retry_setting_write(workspace, key, value, window, cx),
            nv_workspace::notifications::ActionRun::OpenSettingsFile { workspace } => {
                self.open_settings_file(workspace, window, cx);
            }
            nv_workspace::notifications::ActionRun::Extension { message, button } => {
                self.exthost_message_answered(message, button);
            }
            nv_workspace::notifications::ActionRun::ExtensionProgress { handle } => {
                self.exthost_progress_stopped(handle);
            }
        }
    }

    fn run_secondary_action(
        &mut self,
        id: NotificationId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = self
            .notif
            .model
            .get(id)
            .and_then(|n| n.actions().secondary.get(index));
        let (command, run) = (
            action.and_then(|a| a.command.clone()),
            action.and_then(|a| a.run.clone()),
        );
        if let Some(command) = command {
            self.run_command(&command, window, cx);
        }
        if let Some(run) = run {
            self.run_notification_closure(run, window, cx);
        }
        self.close_notification(id, window, cx);
    }

    /// A link in a message: web addresses open in the browser, `command:` targets run.
    pub fn open_notification_link(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(command) = target.strip_prefix("command:") {
            let id = command.split('?').next().unwrap_or(command);
            self.run_command(id, window, cx);
        } else if target.starts_with("https://") || target.starts_with("http://") {
            cx.open_url(target);
        } else {
            tracing::warn!(target, "a notification link with an unsupported target");
        }
    }

    /// `window/showMessage`: the severity follows the message type; LOG is only logged.
    pub fn lsp_show_message(
        &mut self,
        server: &str,
        typ: nv_lsp::lsp::MessageType,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        use nv_lsp::lsp::MessageType;
        let severity = if typ == MessageType::ERROR {
            Severity::Error
        } else if typ == MessageType::WARNING {
            Severity::Warning
        } else if typ == MessageType::INFO {
            Severity::Info
        } else {
            tracing::info!(%server, "{message}");
            return;
        };
        let mut spec = spec_of(severity, message.to_string());
        spec.source = Some(Source {
            id: format!("lsp:{server}"),
            label: server.to_string(),
        });
        self.notify(spec, cx);
    }

    // ---- the model's changes ----

    /// Takes the model's changes: toasts for the added, the bell's counters, the center
    /// closing when it empties, and the purge timer.
    pub(crate) fn pump_notifications(&mut self, cx: &mut Context<Self>) {
        self.notif.dirty = false;
        let changes = self.notif.model.drain_changes();
        let now = cx.background_executor().now();
        for change in changes {
            match change {
                Change::Added(id) => {
                    self.notif.list_stale = true;
                    if !self.notif.center_visible {
                        self.notif.new_count += 1;
                    }
                    let env = ToastEnv {
                        center_visible: self.notif.center_visible,
                        window_focused: self.notif.window_active,
                        focus_in_notification_quarter: false,
                    };
                    if let Some(n) = self.notif.model.get(id) {
                        self.notif.toasts.on_added(n, &env, now);
                    }
                }
                Change::Removed(id) => {
                    self.notif.list_stale = true;
                    self.notif.toasts.on_removed(id);
                    self.exthost_message_closed(id);
                    if !self.notif.center_visible {
                        self.notif.new_count = self.notif.new_count.saturating_sub(1);
                    }
                    self.notif.hover.remove(&id);
                    self.notif.handles.remove(&id);
                    if self.notif.focused == Some(id) {
                        self.notif.focused = None;
                        self.notif.refocus_editor = true;
                    }
                    if self.notif.center_visible && self.notif.model.items().is_empty() {
                        self.notif.center_visible = false;
                        self.notif.refocus_editor = true;
                    }
                }
                Change::Updated(_) | Change::Expansion(_) => self.notif.list_stale = true,
            }
        }
        self.rearm_toast_timer(cx);
        cx.notify();
    }

    /// Called every frame: changes made without a context are taken, and the editor gets the
    /// focus back after the center closed itself.
    pub(crate) fn sync_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notif.window_active = window.is_window_active();
        // The keyboard follows the focus: a row has it while its handle does.
        let actual = self
            .notif
            .handles
            .iter()
            .find(|(_, h)| h.is_focused(window))
            .map(|(id, _)| *id);
        if actual != self.notif.focused {
            self.notif.focused = actual;
        }
        if self.notif.dirty {
            self.pump_notifications(cx);
        }
        if let Some(page) = self.notif.page_pending.take()
            && self.notif.center_visible
            && self.notif.focused == Some(page.from)
        {
            if page.frames_left > 1 {
                self.notif.page_pending = Some(PendingPage {
                    frames_left: page.frames_left - 1,
                    ..page
                });
            } else {
                self.notification_page_focus(page.down, window, cx);
            }
            cx.notify();
        }
        if std::mem::take(&mut self.notif.refocus_editor) {
            cx.defer_in(window, |wb, window, cx| wb.focus_main_part(window, cx));
        }
    }

    fn rearm_toast_timer(&mut self, cx: &mut Context<Self>) {
        self.notif.timer = None;
        let now = cx.background_executor().now();
        let Some(due) = self.notif.toasts.next_due_in(&self.notif.model, now) else {
            return;
        };
        let timer = cx.background_executor().timer(due);
        let window = self.window;
        self.notif.timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            crate::documents::update_workbench_app(&this, window, cx, |wb, cx| wb.purge_toasts(cx))
                .await;
        }));
    }

    /// A purge timer elapsed or the window came back: the due toasts go (a hovered or focused
    /// one waits another round).
    pub(crate) fn purge_toasts(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let hovered: Vec<NotificationId> = self.notif.hover.iter().copied().collect();
        let focused: Vec<NotificationId> = self.notif.focused.into_iter().collect();
        let gone = self.notif.toasts.due(
            &self.notif.model,
            now,
            self.notif.window_active,
            &hovered,
            &focused,
        );
        for id in gone {
            self.notif.hover.remove(&id);
        }
        self.rearm_toast_timer(cx);
        cx.notify();
    }

    // ---- the center ----

    pub fn notification_center_visible(&self) -> bool {
        self.notif.center_visible
    }

    pub fn visible_toasts(&self) -> Vec<NotificationId> {
        self.notif.toasts.visible()
    }

    pub fn focused_notification(&self) -> Option<NotificationId> {
        self.notif.focused
    }

    pub fn show_notification_center(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notif.center_visible {
            return;
        }
        self.notif.toasts.hide_all();
        self.notif.center_visible = true;
        self.notif.new_count = 0;
        self.notif.hover.clear();
        self.rearm_toast_timer(cx);
        match self.notif.model.items().first().map(|n| n.id()) {
            Some(first) => self.focus_notification(first, window, cx),
            None => self.notif.focused = None,
        }
        cx.notify();
    }

    pub fn hide_notification_center(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.notif.center_visible {
            return;
        }
        self.notif.center_visible = false;
        self.notif.page_pending = None;
        if std::mem::take(&mut self.notif.focused).is_some() {
            self.focus_main_part(window, cx);
        }
        cx.notify();
    }

    fn hide_toasts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notif.toasts.hide_all();
        self.notif.hover.clear();
        self.rearm_toast_timer(cx);
        if std::mem::take(&mut self.notif.focused).is_some() {
            self.focus_main_part(window, cx);
        }
        cx.notify();
    }

    fn clear_all_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_notification_center(window, cx);
        let question = self.open_question_notification();
        self.notif.model.clear_all();
        self.pump_notifications(cx);
        if let Some(id) = question {
            self.question_dismissed(id, window, cx);
        }
    }

    // ---- focus ----

    fn focus_notification(
        &mut self,
        id: NotificationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = self.notif.handle(id, cx);
        self.notif.focused = Some(id);
        // A move of the focus supersedes a page move still waiting for its frames.
        self.notif.page_pending = None;
        // In the center only the rows in view are built: bring this one into view so it is in
        // the next frame's dispatch tree.
        if self.notif.center_visible
            && let (Some(list), Some(ix)) = (
                &self.notif.list,
                self.notif.model.items().iter().position(|n| n.id() == id),
            )
        {
            // Rows never laid out have no height yet, so a reveal from far away lands short: put
            // the row at the top and let the layout settle it.
            if list.bounds_for_item(ix).is_none() && ix > list.logical_scroll_top().item_ix {
                list.scroll_to(gpui::ListOffset {
                    item_ix: ix,
                    offset_in_item: px(0.),
                });
            }
            list.scroll_to_reveal_item(ix);
        }
        window.focus(&handle, cx);
        cx.notify();
    }

    fn move_notification_focus(
        &mut self,
        to: impl FnOnce(&[NotificationId], Option<usize>) -> Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let order = self.focus_order();
        let at = self
            .notif
            .focused
            .and_then(|f| order.iter().position(|n| *n == f));
        if let Some(target) = to(&order, at).and_then(|i| order.get(i).copied()) {
            self.focus_notification(target, window, cx);
        }
    }

    /// A `list.focus*` command on the center, while one of its rows has the focus.
    pub(crate) fn notification_list_move(
        &mut self,
        mv: ListMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match mv {
            ListMove::Down => self.move_notification_focus(
                |o, at| at.map(|i| (i + 1).min(o.len() - 1)),
                window,
                cx,
            ),
            ListMove::Up => {
                self.move_notification_focus(|_, at| at.map(|i| i.saturating_sub(1)), window, cx)
            }
            ListMove::First => self.move_notification_focus(|_, _| Some(0), window, cx),
            ListMove::Last => {
                self.move_notification_focus(|o, _| o.len().checked_sub(1), window, cx)
            }
            ListMove::PageDown => self.notification_page(true, window, cx),
            ListMove::PageUp => self.notification_page(false, window, cx),
        }
    }

    /// The first and last rows of the list that are fully in view.
    fn notification_visible_rows(&self) -> Option<(usize, usize)> {
        let list = self.notif.list.as_ref()?;
        let view = list.viewport_bounds();
        let count = self.notif.model.items().len();
        let (mut first, mut last) = (None, None);
        for ix in list.logical_scroll_top().item_ix..count {
            let Some(b) = list.bounds_for_item(ix) else {
                break;
            };
            if b.top() > view.bottom() {
                break;
            }
            if b.top() >= view.top() && b.bottom() <= view.bottom() + px(0.5) {
                first.get_or_insert(ix);
                last = Some(ix);
            }
        }
        first.zip(last)
    }

    /// `list.focusPageDown` / `list.focusPageUp` (the bundle's `focusNextPage` and
    /// `focusPreviousPage`): focus the last (first) row fully in view; when it already has the
    /// focus, scroll one page and take the row at the new edge.
    fn notification_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((first, last)) = self.notification_visible_rows() else {
            return;
        };
        let edge = if down { last } else { first };
        let current = self
            .notif
            .focused
            .and_then(|f| self.notif.model.items().iter().position(|n| n.id() == f));
        let moves = match current {
            None => true,
            Some(i) if down => i < edge,
            Some(i) => i > edge,
        };
        if moves {
            if let Some(id) = self.notif.model.items().get(edge).map(|n| n.id()) {
                self.focus_notification(id, window, cx);
            }
            return;
        }
        let Some(list) = self.notif.list.clone() else {
            return;
        };
        // Rows never laid out have no height, so scroll by rows: one page is the rows in view.
        let rows = last - first + 1;
        let top = if down {
            (first + rows).min(self.notif.model.items().len().saturating_sub(1))
        } else {
            first.saturating_sub(rows)
        };
        list.scroll_to(gpui::ListOffset {
            item_ix: top,
            offset_in_item: px(0.),
        });
        // The rows now in view are measured by the next frames; look then.
        self.notif.page_pending = self.notif.focused.map(|from| PendingPage {
            down,
            frames_left: 2,
            from,
        });
        cx.notify();
    }

    /// The second half of a page move, once the scrolled-to rows are laid out.
    fn notification_page_focus(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((first, last)) = self.notification_visible_rows() else {
            return;
        };
        let ix = if down { last } else { first };
        if let Some(id) = self.notif.model.items().get(ix).map(|n| n.id()) {
            self.focus_notification(id, window, cx);
        }
    }

    // ---- do not disturb ----

    pub fn set_do_not_disturb(&mut self, on: bool, cx: &mut Context<Self>) {
        self.notif.model.set_do_not_disturb(on);
        if on {
            // Toasts showing now that would not have shown: everything but errors.
            let quiet: Vec<NotificationId> = self
                .notif
                .toasts
                .visible()
                .into_iter()
                .filter(|id| {
                    self.notif
                        .model
                        .get(*id)
                        .is_some_and(|n| n.severity() != Severity::Error)
                })
                .collect();
            for id in quiet {
                self.notif.toasts.on_removed(id);
            }
            self.rearm_toast_timer(cx);
        }
        crate::folder::update_storage(cx, move |s| s.notifications_dnd = on);
        cx.notify();
    }

    /// Silences (or allows again) the notifications of source `id`, for good.
    pub fn set_source_do_not_disturb(&mut self, id: &str, silenced: bool, cx: &mut Context<Self>) {
        self.notif.model.set_source_silenced(id, silenced);
        let all: Vec<String> = self
            .notif
            .model
            .sources()
            .into_iter()
            .filter(|(_, s)| *s)
            .map(|(s, _)| s.id)
            .collect();
        crate::folder::update_storage(cx, move |s| s.notifications_silenced = all);
        cx.notify();
    }

    fn is_source_silenced(&self, id: &str) -> bool {
        self.notif
            .model
            .sources()
            .iter()
            .any(|(s, silenced)| s.id == id && *silenced)
    }

    fn show_do_not_disturb_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dnd = self.notif.model.do_not_disturb();
        let mut entries = vec![Entry::item(
            format!("{MENU_PREFIX}dnd"),
            if dnd {
                "Disable Do Not Disturb Mode"
            } else {
                "Enable Do Not Disturb Mode"
            },
        )];
        let sources = self.notif.model.sources();
        if !sources.is_empty() {
            entries.push(Entry::Separator);
        }
        for (source, silenced) in sources.iter().take(MAX_SOURCES) {
            entries.push(
                Entry::item(
                    format!("{MENU_PREFIX}source:{}", source.id),
                    source.label.clone(),
                )
                .checked(!silenced),
            );
        }
        if sources.len() > MAX_SOURCES {
            entries.push(Entry::item(format!("{MENU_PREFIX}more"), "More..."));
        }
        self.present_notification_menu(entries, window, cx);
    }

    fn present_notification_menu(
        &mut self,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = window.mouse_position();
        self.present_context_menu(
            entries,
            pointer_anchor(position),
            nv_command::Args::none(),
            Restore::Previous,
            MenuTarget::Global,
            window,
            cx,
        );
    }

    fn show_secondary_actions_menu(
        &mut self,
        id: NotificationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.notif.model.get(id) else {
            return;
        };
        let entries: Vec<Entry> = n
            .actions()
            .secondary
            .iter()
            .enumerate()
            .map(|(i, a)| Entry::item(format!("{MENU_PREFIX}action:{}:{i}", id.0), a.label.clone()))
            .collect();
        self.present_notification_menu(entries, window, cx);
    }

    fn show_row_menu(&mut self, id: NotificationId, window: &mut Window, cx: &mut Context<Self>) {
        let entries = vec![Entry::item(
            format!("{MENU_PREFIX}copy:{}", id.0),
            "Copy Text",
        )];
        self.present_notification_menu(entries, window, cx);
    }

    /// A chosen row of one of the notification menus.
    pub(crate) fn run_notification_menu_action(
        &mut self,
        action: MenuAction<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MenuAction::ToggleDoNotDisturb => {
                let on = !self.notif.model.do_not_disturb();
                self.set_do_not_disturb(on, cx);
            }
            MenuAction::ToggleSource(id) => {
                let silenced = self.is_source_silenced(id);
                self.set_source_do_not_disturb(id, !silenced, cx);
            }
            MenuAction::MoreSources => self.show_sources_picker(window, cx),
            MenuAction::SecondaryAction(id, index) => {
                self.run_secondary_action(id, index, window, cx)
            }
            MenuAction::CopyText(id) => self.copy_notification_text(id, cx),
        }
    }

    /// "Copy Text": the message as it was given (`message.raw` in the bundle's
    /// `copyNotificationMessage`), not the one-line display text.
    pub fn copy_notification_text(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        if let Some(n) = self.notif.model.get(id) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(n.raw_message().to_string()));
        }
    }

    /// `notifications.toggleDoNotDisturbModeBySource`.
    pub fn show_sources_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (_, rows) = self.source_rows("");
        self.show_quick(
            "Select sources to enable all notifications from",
            QuickKind::Sources(SourcePick { rows }),
            window,
            cx,
        );
    }

    /// The rows of the sources picker for `query`: each source with whether its notifications
    /// are allowed.
    pub(crate) fn source_rows(&self, query: &str) -> (Vec<QuickPickItem>, Vec<String>) {
        let query = query.trim().to_lowercase();
        let mut items = Vec::new();
        let mut ids = Vec::new();
        for (source, silenced) in self.notif.model.sources() {
            if !query.is_empty() && !source.label.to_lowercase().contains(&query) {
                continue;
            }
            items.push(QuickPickItem {
                label: source.label.clone(),
                description: Some(if silenced { "Silenced" } else { "Enabled" }.to_string()),
                ..QuickPickItem::default()
            });
            ids.push(source.id);
        }
        (items, ids)
    }

    pub(crate) fn accept_source_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(QuickKind::Sources(pick)) = self.quick.as_ref().map(|q| &q.kind) else {
            return;
        };
        let Some(id) = pick.rows.get(row).cloned() else {
            return;
        };
        let silenced = self.is_source_silenced(&id);
        self.set_source_do_not_disturb(&id, !silenced, cx);
        self.close_quick(window, cx);
    }

    // ---- the bell ----

    /// The `status.notifications` entry: the bell, last on the right.
    pub fn bell_entry(&self) -> StatusEntry {
        let n = &self.notif;
        let total = n.model.items().len();
        let in_progress = n
            .model
            .items()
            .iter()
            .filter(|i| i.has_active_progress())
            .count();
        let dnd = n.model.do_not_disturb();
        let quiet = !n.center_visible && n.toasts.is_empty();
        let marked = n.new_count > 0 || (in_progress > 0 && quiet);
        StatusEntry {
            id: "status.notifications",
            name: "Notifications",
            align: Align::Right,
            priority: f64::NEG_INFINITY,
            text: bell_text(marked, dnd).into(),
            tooltip: Some(bell_tooltip(
                n.center_visible,
                total,
                n.new_count,
                in_progress,
                dnd,
            )),
            command: Some(if n.center_visible {
                "notifications.hideList"
            } else {
                "notifications.showList"
            }),
            kind: Kind::Standard,
        }
    }

    /// The three context keys the commands' `when` clauses read.
    pub(crate) fn write_notification_context(&self, keys: &mut nv_keymap::ContextKeys) {
        keys.set_bool("notificationCenterVisible", self.notif.center_visible);
        keys.set_bool("notificationToastsVisible", !self.notif.toasts.is_empty());
        keys.set_bool("notificationFocus", self.notif.focused.is_some());
    }

    // ---- drawing ----

    fn toast_colors(&self, cx: &App) -> ToastColors {
        let t = cx.theme();
        ToastColors {
            background: color(t, "notifications.background"),
            foreground: color(t, "notifications.foreground"),
            border: color(t, "notificationToast.border"),
            link: color(t, "notificationLink.foreground"),
            description: color(t, "descriptionForeground"),
            error: color(t, "notificationsErrorIcon.foreground"),
            warning: color(t, "notificationsWarningIcon.foreground"),
            info: color(t, "notificationsInfoIcon.foreground"),
            button_background: color(t, "button.background"),
            button_foreground: color(t, "button.foreground"),
            progress_bar: color(t, "progressBar.background"),
        }
    }

    /// One notification's row, with the focus, hover and menu handling around the widget.
    fn render_notification_row(
        &mut self,
        id: NotificationId,
        width: f32,
        (selector, index): (&'static str, usize),
        colors: ToastColors,
        radii: gpui::Corners<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let handle = self.notif.handle(id, cx);
        // Borrowed from the model: the row owns only what the widget keeps.
        let props = props_of(self.notif.model.get(id)?, width);
        let wb = cx.entity();
        let handlers = ToastHandlers {
            on_toggle: {
                let wb = wb.clone();
                Box::new(move |window, cx| {
                    later(&wb, window, cx, move |wb, _, cx| {
                        wb.toggle_notification(id, cx)
                    })
                })
            },
            on_close: {
                let wb = wb.clone();
                Box::new(move |window, cx| {
                    later(&wb, window, cx, move |wb, window, cx| {
                        wb.close_notification(id, window, cx)
                    })
                })
            },
            on_link: {
                let wb = wb.clone();
                Box::new(move |target, window, cx| {
                    let target = target.to_string();
                    later(&wb, window, cx, move |wb, window, cx| {
                        wb.open_notification_link(&target, window, cx)
                    })
                })
            },
            on_action: {
                let wb = wb.clone();
                Box::new(move |index, window, cx| {
                    later(&wb, window, cx, move |wb, window, cx| {
                        wb.run_notification_action(id, index, window, cx)
                    })
                })
            },
            on_more: {
                let wb = wb.clone();
                Box::new(move |window, cx| {
                    later(&wb, window, cx, move |wb, window, cx| {
                        wb.show_secondary_actions_menu(id, window, cx)
                    })
                })
            },
        };
        let tooltip: nv_widgets::toast::TooltipBuilder = Rc::new(|title, _, cx| {
            let title = title.to_string();
            cx.new(|_| crate::code_actions::ReasonTip(title)).into()
        });
        let row = ToastRow::new(props, handlers, colors)
            .key(id.0)
            .tooltips(tooltip)
            .corner_radii(radii);
        Some(
            div()
                .id(("notification", id.0))
                .debug_selector(move || format!("{selector}-{index}"))
                .track_focus(&handle)
                .on_hover(cx.listener(move |wb, hovered: &bool, _, cx| {
                    let changed = if *hovered {
                        wb.notif.hover.insert(id)
                    } else {
                        wb.notif.hover.remove(&id)
                    };
                    if changed {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |wb, _, window, cx| {
                        cx.stop_propagation();
                        wb.show_row_menu(id, window, cx);
                    }),
                )
                .child(row)
                .into_any_element(),
        )
    }

    /// The center, or else the toasts (newest on top, in the bottom-right corner).
    pub(crate) fn render_notification_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewport = window.viewport_size();
        let size = (viewport.width.as_f32(), viewport.height.as_f32());
        let colors = self.toast_colors(cx);
        if self.notif.center_visible {
            return Some(self.render_notification_center(size, colors, cx));
        }
        let count = self.notif.toasts.len();
        if count == 0 {
            return None;
        }
        let width = toast_width(size.0) - 2. * l::TOAST_MARGIN;
        let last = count - 1;
        let rounded_shadow = |d: gpui::Div| {
            d.rounded(px(l::NOTIFICATION_TOAST_RADIUS))
                .shadow(shadow_lg())
                .overflow_hidden()
        };
        let mut rows: Vec<AnyElement> = Vec::with_capacity(count);
        for i in 0..count {
            let Some(id) = self.notif.toasts.nth_newest(i) else {
                continue;
            };
            let Some(row) = self.render_notification_row(
                id,
                width.max(0.),
                ("notification-toast", i),
                colors,
                // `.notification-toast .monaco-list-row{border-radius:large}`.
                gpui::Corners::all(px(l::NOTIFICATION_TOAST_RADIUS)),
                cx,
            ) else {
                continue;
            };
            // `margin: 4px`, with no bottom margin on all but the last (modern layout),
            // radius `cornerRadius.large` and `shadow-lg`.
            rows.push(
                rounded_shadow(
                    div()
                        .mx(px(l::TOAST_MARGIN))
                        .mt(px(l::TOAST_MARGIN))
                        .when(i == last, |d| d.mb(px(l::TOAST_MARGIN))),
                )
                .child(row)
                .into_any_element(),
            );
        }
        let bottom = if self.status_bar_shown() {
            l::TOAST_BOTTOM
        } else {
            l::TOAST_BOTTOM_NO_STATUS
        };
        Some(
            div()
                .debug_selector(|| "notification-toasts".into())
                // A click or the wheel here is not also one in the editor behind.
                .occlude()
                .absolute()
                .right(px(l::TOAST_RIGHT))
                .bottom(px(bottom))
                .flex()
                .flex_col()
                .children(rows)
                .children(self.covers_pages())
                .into_any_element(),
        )
    }

    fn render_notification_center(
        &mut self,
        window_size: (f32, f32),
        colors: ToastColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let header_fg = color(t, "notificationCenterHeader.foreground");
        let header_bg = color(t, "notificationCenterHeader.background");
        let header_border = color(t, "notificationCenter.border");
        let border = color(t, "editorWidget.border");
        let hover = color(t, "toolbar.hoverBackground");
        let disabled = color(t, "disabledForeground");
        let (width, list_height) = center_size(window_size, self.status_bar_shown(), true);
        let count = self.notif.model.items().len();
        let empty = count == 0;
        let title = if empty {
            "No new notifications"
        } else {
            "Notifications"
        };
        let button = |id: &'static str, glyph: Icon, tip: &'static str, enabled: bool| {
            let fg = if enabled { header_fg } else { disabled };
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(5.))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .tooltip(move |_, cx| {
                            cx.new(|_| crate::code_actions::ReasonTip(tip.to_string()))
                                .into()
                        })
                })
                .child(icon(glyph, px(16.), fg))
        };
        let dnd_icon = if self.notif.model.do_not_disturb() {
            Icon::BellSlash
        } else {
            Icon::Bell
        };
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                button(
                    "notification-clear-all",
                    Icon::ClearAll,
                    "Clear All Notifications",
                    !empty,
                )
                .when(!empty, |d| {
                    d.on_click(
                        cx.listener(|wb, _, window, cx| wb.clear_all_notifications(window, cx)),
                    )
                }),
            )
            .child(
                button("notification-dnd", dnd_icon, "Do Not Disturb", true).on_click(
                    cx.listener(|wb, _, window, cx| wb.show_do_not_disturb_menu(window, cx)),
                ),
            )
            .child(
                button(
                    "notification-hide",
                    Icon::ChevronDown,
                    "Hide Notifications",
                    true,
                )
                .on_click(cx.listener(|wb, _, window, cx| wb.hide_notification_center(window, cx))),
            );
        let header = div()
            .flex_none()
            .h(px(l::NOTIFICATION_HEADER_HEIGHT))
            .pl(px(8.))
            .pr(px(2.))
            .flex()
            .items_center()
            .justify_between()
            .bg(header_bg)
            .text_color(header_fg)
            .border_b_1()
            .border_color(header_border)
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title.to_uppercase()),
            )
            .child(toolbar);
        // The rows draw no border of their own; a line under each but the last separates them.
        let row_colors = ToastColors {
            border: gpui::transparent_black(),
            ..colors
        };
        let separator = color(cx.theme(), "notifications.border");
        let row_width = (width - 2.).max(0.);
        // Only the rows in view are built (the bundle's list is virtualised too).
        let state = self
            .notif
            .list
            .get_or_insert_with(|| ListState::new(count, ListAlignment::Top, px(80.)))
            .clone();
        let stale = std::mem::take(&mut self.notif.list_stale);
        if state.item_count() != count {
            state.reset(count);
        } else if stale {
            state.remeasure();
        }
        self.notif.rows_built = 0;
        let rows = list(
            state,
            cx.processor(move |wb, ix, _window, cx| {
                let Some(id) = wb.notif.model.items().get(ix).map(Notification::id) else {
                    return div().into_any_element();
                };
                wb.notif.rows_built += 1;
                let total = wb.notif.model.items().len();
                let Some(row) = wb.render_notification_row(
                    id,
                    row_width,
                    ("notification-row", ix),
                    row_colors,
                    center_row_corner_radii(ix, total),
                    cx,
                ) else {
                    return div().into_any_element();
                };
                div()
                    .when(center_row_separator(ix, total), |d| {
                        d.border_b_1().border_color(separator)
                    })
                    .child(row)
                    .into_any_element()
            }),
        )
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .max_h(px(list_height));
        let bottom = if self.status_bar_shown() {
            l::NOTIFICATION_CENTER_BOTTOM
        } else {
            l::NOTIFICATION_CENTER_BOTTOM_NO_STATUS
        };
        div()
            .debug_selector(|| "notification-center".into())
            // A click or the wheel here is not also one in the editor behind.
            .occlude()
            .absolute()
            .right(px(l::NOTIFICATION_CENTER_RIGHT))
            .bottom(px(bottom))
            .w(px(width))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.background)
            .text_color(colors.foreground)
            .text_size(px(13.))
            .border_1()
            .children(self.covers_pages())
            .border_color(border)
            .rounded(px(l::NOTIFICATION_CENTER_RADIUS))
            .shadow(shadow_lg())
            .child(header)
            .when(!empty, |d| {
                d.child(
                    div()
                        .id("notification-list")
                        .debug_selector(|| "notification-list".into())
                        .max_h(px(list_height))
                        .overflow_hidden()
                        .child(rows),
                )
            })
            .into_any_element()
    }
}

/// The commands: the center, the toasts, a focused row and do-not-disturb.
pub(crate) fn register_notification_commands(reg: &mut Registry<AppHandler>) {
    const CATEGORY: Option<&str> = Some("Notifications");
    register_on_workbench(
        reg,
        "notifications.showList",
        "Show Notifications",
        CATEGORY,
        |wb, window, cx| wb.show_notification_center(window, cx),
    );
    register_on_workbench(
        reg,
        "notifications.hideList",
        "Hide Notifications",
        CATEGORY,
        |wb, window, cx| wb.hide_notification_center(window, cx),
    );
    register_on_workbench(
        reg,
        "notifications.toggleList",
        "Toggle Notifications",
        CATEGORY,
        |wb, window, cx| {
            if wb.notif.center_visible {
                wb.hide_notification_center(window, cx)
            } else {
                wb.show_notification_center(window, cx)
            }
        },
    );
    register_on_workbench(
        reg,
        "notifications.clearAll",
        "Clear All Notifications",
        CATEGORY,
        |wb, window, cx| wb.clear_all_notifications(window, cx),
    );
    register_on_workbench(
        reg,
        "notifications.hideToasts",
        "Hide Notification Toasts",
        None,
        |wb, window, cx| wb.hide_toasts(window, cx),
    );
    register_on_workbench(
        reg,
        "notifications.focusToasts",
        "Focus Notification Toast",
        CATEGORY,
        |wb, window, cx| {
            if let Some(first) = wb.notif.toasts.visible().first().copied() {
                wb.focus_notification(first, window, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "notifications.focusNextToast",
        "Focus Next Notification Toast",
        None,
        |wb, window, cx| {
            wb.move_notification_focus(
                |order, at| at.map(|i| (i + 1).min(order.len().saturating_sub(1))),
                window,
                cx,
            )
        },
    );
    register_on_workbench(
        reg,
        "notifications.focusPreviousToast",
        "Focus Previous Notification Toast",
        None,
        |wb, window, cx| {
            wb.move_notification_focus(|_, at| at.map(|i| i.saturating_sub(1)), window, cx)
        },
    );
    register_on_workbench(
        reg,
        "notifications.focusFirstToast",
        "Focus First Notification Toast",
        None,
        |wb, window, cx| wb.move_notification_focus(|_, _| Some(0), window, cx),
    );
    register_on_workbench(
        reg,
        "notifications.focusLastToast",
        "Focus Last Notification Toast",
        None,
        |wb, window, cx| {
            wb.move_notification_focus(|order, _| order.len().checked_sub(1), window, cx)
        },
    );
    register_on_workbench(
        reg,
        "notification.collapse",
        "Collapse Notification",
        None,
        |wb, _, cx| {
            if let Some(id) = wb.notif.focused {
                wb.notif.model.collapse(id);
                wb.pump_notifications(cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "notification.expand",
        "Expand Notification",
        None,
        |wb, _, cx| {
            if let Some(id) = wb.notif.focused {
                wb.notif.model.expand(id);
                wb.pump_notifications(cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "notification.toggle",
        "Toggle Notification",
        None,
        |wb, _, cx| {
            if let Some(id) = wb.notif.focused {
                wb.toggle_notification(id, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "notification.clear",
        "Clear Notification",
        None,
        |wb, window, cx| {
            if let Some(id) = wb.notif.focused {
                wb.close_notification(id, window, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "notification.acceptPrimaryAction",
        "Accept Notification Primary Action",
        CATEGORY,
        |wb, window, cx| {
            let target = wb
                .notif
                .focused
                .or_else(|| wb.notif.toasts.visible().first().copied());
            if let Some(id) = target
                && wb
                    .notif
                    .model
                    .get(id)
                    .is_some_and(|n| !n.actions().primary.is_empty())
            {
                wb.run_notification_action(id, 0, window, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "notifications.toggleDoNotDisturbMode",
        "Toggle Do Not Disturb Mode",
        CATEGORY,
        |wb, _, cx| {
            let on = !wb.notif.model.do_not_disturb();
            wb.set_do_not_disturb(on, cx)
        },
    );
    register_on_workbench(
        reg,
        "notifications.toggleDoNotDisturbModeBySource",
        "Toggle Do Not Disturb Mode By Source...",
        CATEGORY,
        |wb, window, cx| wb.show_sources_picker(window, cx),
    );
    // The remote indicator's command: there is no remote support to open.
    register_on_workbench(
        reg,
        "workbench.action.remote.showMenu",
        "Show Remote Menu",
        Some("Remote"),
        |wb, _, cx| {
            wb.notify_info(REMOTE_UNAVAILABLE, cx);
        },
    );
}
