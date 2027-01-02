//! The notification model, headless: VS Code's `NotificationsModel` and `NotificationViewItem`
//! (workbench bundle `Hqe.create`, `addNotification`, `equals`), the toast scheduling of
//! `NotificationsToasts` (`addToast`, `purgeNotification`, the spam counter) and nothing that
//! draws. No clocks: callers pass an `Instant`, so tests move time by hand.
//!
//! The list is not capped, as in the bundle (nothing in `NotificationsModel` bounds it): an
//! equal notification replaces the old one, so it grows only with distinct messages.
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// Messages longer than this are cut and end with `...` (`MAX_MESSAGE_LENGTH`).
pub const MAX_MESSAGE_LENGTH: usize = 1000;
/// Toasts shown at once, and the spam limit inside [`SPAM_INTERVAL`] (`MAX_NOTIFICATIONS`).
pub const MAX_NOTIFICATIONS: usize = 3;
/// The widest a toast or the center gets (`MAX_WIDTH`).
pub const MAX_WIDTH: f32 = 450.;
/// `SPAM_PROTECTION.interval`.
pub const SPAM_INTERVAL: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info = 1,
    Warning = 2,
    Error = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Default = 0,
    Optional = 1,
    Silent = 2,
    Urgent = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub command: Option<String>,
    /// What the button does when it is not a command (the bundle's action closure).
    pub run: Option<ActionRun>,
}

/// A notification button's own action, run by the workbench instead of a command id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionRun {
    /// `IPreferencesService.openUserSettings({ query })`.
    OpenUserSettings { query: String },
    /// A button about one open document (a save that is still running, a failed save).
    Document { doc: u64, action: DocumentAction },
    /// "Save and Retry" of a settings write refused for a settings file with unsaved changes:
    /// the write again, saving the file first. `value` is the JSON text, `None` a removal.
    RetrySettingWrite {
        workspace: bool,
        key: String,
        value: Option<String>,
    },
    /// "Open Settings": the user's or the workspace's `settings.json`.
    OpenSettingsFile { workspace: bool },
    /// A button of an extension's message: the extension gets the answer.
    Extension { message: u64, button: usize },
    /// Stops what an extension is doing.
    ExtensionProgress { handle: i64 },
}

/// What a document notification's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentAction {
    /// The Skip button of "Running Code Actions and Formatters..." of one save (a document's
    /// overlapping saves each have their own).
    SkipSaveParticipants { save: u64 },
    /// The failed save's "Retry": saves again as an explicit save.
    Retry,
    /// "Overwrite": makes a read-only file writable, then writes.
    Overwrite,
    /// "Save As...".
    SaveAs,
    /// "Revert": discards the edits and reads the file again.
    Revert,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Actions {
    pub primary: Vec<Action>,
    pub secondary: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NotificationId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Infinite,
    Total { total: u64, worked: u64 },
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    Link { label: String, target: String },
}

#[derive(Clone, Debug, Default)]
pub struct NotificationSpec {
    pub id: Option<String>,
    pub severity: Option<Severity>,
    pub message: String,
    pub source: Option<Source>,
    pub actions: Actions,
    pub sticky: bool,
    pub priority: Option<Priority>,
    pub progress: Option<Progress>,
}

/// One notification (`NotificationViewItem`).
#[derive(Clone, Debug)]
pub struct Notification {
    id: NotificationId,
    key: Option<String>,
    severity: Severity,
    priority: Priority,
    raw: String,
    text: String,
    segments: Vec<Segment>,
    source: Option<Source>,
    actions: Actions,
    sticky: bool,
    expanded: bool,
    progress: Option<Progress>,
}

impl Notification {
    pub fn id(&self) -> NotificationId {
        self.id
    }
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }
    pub fn severity(&self) -> Severity {
        self.severity
    }
    pub fn priority(&self) -> Priority {
        self.priority
    }
    pub fn raw_message(&self) -> &str {
        &self.raw
    }
    /// Newline-free, trimmed, at most [`MAX_MESSAGE_LENGTH`] characters plus `...`.
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn segments(&self) -> Vec<Segment> {
        self.segments.clone()
    }
    /// The message pieces without a copy, for code that draws every frame.
    pub fn segment_slice(&self) -> &[Segment] {
        &self.segments
    }
    pub fn source_label(&self) -> Option<&str> {
        self.source.as_ref().map(|s| s.label.as_str())
    }
    pub fn source_id(&self) -> Option<&str> {
        self.source.as_ref().map(|s| s.id.as_str())
    }
    pub fn actions(&self) -> &Actions {
        &self.actions
    }
    pub fn expanded(&self) -> bool {
        self.expanded
    }
    pub fn has_actions(&self) -> bool {
        !self.actions.primary.is_empty()
    }
    pub fn can_collapse(&self) -> bool {
        !self.has_actions()
    }
    /// `sticky` of the bundle: explicit, an error with actions, an expanded one without
    /// actions, or one with active progress.
    pub fn sticky(&self) -> bool {
        let actions = self.has_actions();
        self.sticky
            || (actions && self.severity == Severity::Error)
            || (!actions && self.expanded)
            || self.has_active_progress()
    }
    pub fn has_progress(&self) -> bool {
        self.progress.is_some()
    }
    pub fn has_active_progress(&self) -> bool {
        matches!(
            self.progress,
            Some(Progress::Infinite | Progress::Total { .. })
        )
    }
    pub fn progress(&self) -> Option<&Progress> {
        self.progress.as_ref()
    }

    /// `equals` of the bundle.
    fn equals(&self, other: &Notification) -> bool {
        if self.has_progress() || other.has_progress() {
            return false;
        }
        if self.key.is_some() || other.key.is_some() {
            return self.key == other.key;
        }
        if self.source != other.source || self.raw != other.raw {
            return false;
        }
        let pairs = |n: &Notification| -> Vec<(String, String)> {
            n.actions
                .primary
                .iter()
                .map(|a| (a.id.clone(), a.label.clone()))
                .collect()
        };
        // `id + label` of the bundle: compare the concatenations.
        let cat = |n: &Notification| -> Vec<String> {
            pairs(n).into_iter().map(|(i, l)| i + &l).collect()
        };
        cat(self) == cat(other)
    }
}

/// Cuts, flattens and trims a message; `None` for an empty one. Returns the text.
fn normalize_message(raw: &str) -> Option<String> {
    if raw.trim().is_empty() {
        return None;
    }
    let truncated = raw.chars().count() > MAX_MESSAGE_LENGTH;
    let cut: String = raw.chars().take(MAX_MESSAGE_LENGTH).collect();
    let flat = cut.replace("\r\n", " ").replace(['\n', '\r'], " ");
    let mut text = flat.trim_start().to_string();
    if truncated {
        text.push_str("...");
    } else {
        text.truncate(text.trim_end().len());
    }
    Some(text)
}

/// Splits `[label](target)` pieces out of `text`. Both parts must be non-empty; anything
/// that does not close stays text.
fn split_links(text: &str) -> Vec<Segment> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Segment> = Vec::new();
    let mut plain = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some((label, target, end)) = link_at(&chars, i)
        {
            if !plain.is_empty() {
                out.push(Segment::Text(std::mem::take(&mut plain)));
            }
            out.push(Segment::Link { label, target });
            i = end;
            continue;
        }
        plain.push(chars[i]);
        i += 1;
    }
    if !plain.is_empty() {
        out.push(Segment::Text(plain));
    }
    out
}

/// A link starting at `chars[start] == '['`: its label, target and the index after it.
fn link_at(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let close = (start + 1..chars.len()).find(|&j| chars[j] == ']')?;
    if close == start + 1 || chars[start + 1..close].contains(&'[') {
        return None;
    }
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = (close + 2..chars.len()).find(|&j| chars[j] == ')')?;
    if end == close + 2 {
        return None;
    }
    let label = chars[start + 1..close].iter().collect();
    let target = chars[close + 2..end].iter().collect();
    Some((label, target, end + 1))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Added(NotificationId),
    Updated(NotificationId),
    Expansion(NotificationId),
    Removed(NotificationId),
}

#[derive(Default)]
pub struct NotificationModel {
    items: Vec<Notification>,
    changes: Vec<Change>,
    next_id: u64,
    dnd: bool,
    /// Every source seen or silenced: id -> (label, silenced).
    sources: BTreeMap<String, (String, bool)>,
}

impl NotificationModel {
    /// Adds a notification (`addNotification`): `None` for an empty message; an equal one is
    /// closed first, then the new one goes in at index 0.
    pub fn notify(&mut self, spec: NotificationSpec) -> Option<NotificationId> {
        let text = normalize_message(&spec.message)?;
        let severity = spec.severity.unwrap_or(Severity::Info);
        let mut priority = spec.priority.unwrap_or(Priority::Default);
        if let Some(source) = &spec.source {
            self.sources
                .entry(source.id.clone())
                .and_modify(|(label, _)| label.clone_from(&source.label))
                .or_insert_with(|| (source.label.clone(), false));
        }
        if matches!(priority, Priority::Default | Priority::Optional) && severity != Severity::Error
        {
            let source_silenced = spec.source.as_ref().is_some_and(|s| {
                self.sources
                    .get(&s.id)
                    .is_some_and(|(_, silenced)| *silenced)
            });
            if self.dnd || source_silenced {
                priority = Priority::Silent;
            }
        }
        let has_actions = !spec.actions.primary.is_empty();
        self.next_id += 1;
        let id = NotificationId(self.next_id);
        let segments = split_links(&text);
        let item = Notification {
            id,
            key: spec.id,
            severity,
            priority,
            raw: spec.message,
            text,
            segments,
            source: spec.source,
            actions: spec.actions,
            sticky: spec.sticky,
            expanded: has_actions,
            progress: spec.progress,
        };
        if let Some(equal) = self.items.iter().find(|n| n.equals(&item)).map(|n| n.id) {
            self.close(equal);
        }
        self.items.insert(0, item);
        self.changes.push(Change::Added(id));
        Some(id)
    }

    pub fn close(&mut self, id: NotificationId) -> bool {
        let Some(at) = self.items.iter().position(|n| n.id == id) else {
            return false;
        };
        self.items.remove(at);
        self.changes.push(Change::Removed(id));
        true
    }

    /// Closes the notification made with `NotificationSpec.id == key`.
    pub fn close_key(&mut self, key: &str) -> bool {
        match self.items.iter().find(|n| n.key.as_deref() == Some(key)) {
            Some(n) => {
                let id = n.id;
                self.close(id)
            }
            None => false,
        }
    }

    /// Closes every notification without active progress (`clearAll`).
    pub fn clear_all(&mut self) {
        let ids: Vec<NotificationId> = self
            .items
            .iter()
            .filter(|n| !n.has_active_progress())
            .map(|n| n.id)
            .collect();
        for id in ids {
            self.close(id);
        }
    }

    pub fn expand(&mut self, id: NotificationId) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id)
            && !n.expanded
            && n.can_collapse()
        {
            n.expanded = true;
            self.changes.push(Change::Expansion(id));
        }
    }

    pub fn collapse(&mut self, id: NotificationId) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id)
            && n.expanded
            && n.can_collapse()
        {
            n.expanded = false;
            self.changes.push(Change::Expansion(id));
        }
    }

    pub fn toggle(&mut self, id: NotificationId) {
        match self.get(id).map(Notification::expanded) {
            Some(true) => self.collapse(id),
            Some(false) => self.expand(id),
            None => {}
        }
    }

    /// `updateMessage`: an empty message or an unchanged one does nothing.
    pub fn update_message(&mut self, id: NotificationId, message: &str) {
        let Some(text) = normalize_message(message) else {
            return;
        };
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id)
            && n.raw != message
        {
            n.raw = message.to_string();
            n.segments = split_links(&text);
            n.text = text;
            self.changes.push(Change::Updated(id));
        }
    }

    pub fn update_severity(&mut self, id: NotificationId, severity: Severity) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id)
            && n.severity != severity
        {
            n.severity = severity;
            self.changes.push(Change::Updated(id));
        }
    }

    pub fn update_progress(&mut self, id: NotificationId, progress: Progress) {
        if let Some(n) = self.items.iter_mut().find(|n| n.id == id)
            && n.progress.as_ref() != Some(&progress)
        {
            n.progress = Some(progress);
            self.changes.push(Change::Updated(id));
        }
    }

    /// Newest first.
    pub fn items(&self) -> &[Notification] {
        &self.items
    }

    pub fn get(&self, id: NotificationId) -> Option<&Notification> {
        self.items.iter().find(|n| n.id == id)
    }

    pub fn set_do_not_disturb(&mut self, on: bool) {
        self.dnd = on;
    }

    pub fn do_not_disturb(&self) -> bool {
        self.dnd
    }

    /// Silences (or allows again) the notifications of one source. Unknown sources are
    /// remembered with their id as the label until a notification names them.
    pub fn set_source_silenced(&mut self, source_id: &str, silenced: bool) {
        self.sources
            .entry(source_id.to_string())
            .and_modify(|(_, s)| *s = silenced)
            .or_insert_with(|| (source_id.to_string(), silenced));
    }

    /// Every known source with whether it is silenced, sorted by label.
    pub fn sources(&self) -> Vec<(Source, bool)> {
        let mut all: Vec<(Source, bool)> = self
            .sources
            .iter()
            .map(|(id, (label, silenced))| {
                (
                    Source {
                        id: id.clone(),
                        label: label.clone(),
                    },
                    *silenced,
                )
            })
            .collect();
        all.sort_by(|a, b| a.0.label.cmp(&b.0.label).then(a.0.id.cmp(&b.0.id)));
        all
    }

    pub fn drain_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }
}

/// `PURGE_TIMEOUT`: how long a toast stays.
pub fn purge_timeout(severity: Severity) -> Duration {
    match severity {
        Severity::Info => Duration::from_secs(10),
        Severity::Warning => Duration::from_secs(12),
        Severity::Error => Duration::from_secs(15),
    }
}

/// `OBt`: counts events inside an interval. The window starts at the first event after a gap
/// longer than the interval, not at the last event, as in the bundle.
pub struct IntervalCounter {
    interval: Duration,
    last: Option<Instant>,
    value: u32,
}

impl IntervalCounter {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
            value: 0,
        }
    }

    pub fn increment(&mut self, now: Instant) -> u32 {
        let expired = match self.last {
            Some(last) => now.saturating_duration_since(last) > self.interval,
            None => true,
        };
        if expired {
            self.last = Some(now);
            self.value = 0;
        }
        self.value += 1;
        self.value
    }
}

struct Entry {
    id: NotificationId,
    severity: Severity,
    armed_at: Instant,
    /// The timer fired while the window lacked focus: it restarts when focus returns.
    waiting_for_focus: bool,
}

/// The toasts that are showing, in show order, with their purge timers.
pub struct ToastQueue {
    entries: Vec<Entry>,
    counter: IntervalCounter,
}

impl Default for ToastQueue {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            counter: IntervalCounter::new(SPAM_INTERVAL),
        }
    }
}

/// What `addToast` looks at besides the notification.
pub struct ToastEnv {
    pub center_visible: bool,
    pub window_focused: bool,
    pub focus_in_notification_quarter: bool,
}

impl ToastQueue {
    /// Called for every `Change::Added`: decides whether the toast shows (silent, centre open,
    /// optional-in-quarter, spam) and returns true when it was added.
    pub fn on_added(&mut self, n: &Notification, env: &ToastEnv, now: Instant) -> bool {
        if env.center_visible || n.priority() == Priority::Silent {
            return false;
        }
        if n.priority() == Priority::Optional && env.focus_in_notification_quarter {
            return false;
        }
        if self.counter.increment(now) as usize > MAX_NOTIFICATIONS {
            return false;
        }
        self.entries.push(Entry {
            id: n.id(),
            severity: n.severity(),
            armed_at: now,
            waiting_for_focus: false,
        });
        true
    }

    pub fn on_removed(&mut self, id: NotificationId) {
        self.entries.retain(|e| e.id != id);
    }

    /// Removes every toast (the hide toasts command, opening the centre, Do Not Disturb).
    pub fn hide_all(&mut self) {
        self.entries.clear();
    }

    /// Newest first.
    pub fn visible(&self) -> Vec<NotificationId> {
        self.entries.iter().rev().map(|e| e.id).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many toasts show.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The `n`th toast counting from the newest (the order of [`ToastQueue::visible`]), for
    /// the render path, which must not allocate a list per frame.
    pub fn nth_newest(&self, n: usize) -> Option<NotificationId> {
        self.entries.iter().rev().nth(n).map(|e| e.id)
    }

    pub fn contains(&self, id: NotificationId) -> bool {
        self.entries.iter().any(|e| e.id == id)
    }

    /// Time until the earliest armed timer; `None` when no toast has a running timer.
    pub fn next_due_in(&self, model: &NotificationModel, now: Instant) -> Option<Duration> {
        let _ = model;
        self.entries
            .iter()
            .filter(|e| !e.waiting_for_focus)
            .map(|e| (e.armed_at + purge_timeout(e.severity)).saturating_duration_since(now))
            .min()
    }

    /// Toasts whose purge timer elapsed and may go now. A sticky, hovered or keyboard-focused
    /// toast is re-armed for another full timeout; while the window is unfocused nothing goes
    /// and the elapsed timers restart when a later call sees the window focused.
    pub fn due(
        &mut self,
        model: &NotificationModel,
        now: Instant,
        window_focused: bool,
        hovered: &[NotificationId],
        focused: &[NotificationId],
    ) -> Vec<NotificationId> {
        let mut gone = Vec::new();
        self.entries.retain_mut(|e| {
            let Some(n) = model.get(e.id) else {
                return false;
            };
            if e.waiting_for_focus {
                if window_focused {
                    e.waiting_for_focus = false;
                    e.armed_at = now;
                }
                return true;
            }
            if now.saturating_duration_since(e.armed_at) < purge_timeout(e.severity) {
                return true;
            }
            if !window_focused {
                e.waiting_for_focus = true;
                return true;
            }
            if n.sticky() || hovered.contains(&e.id) || focused.contains(&e.id) {
                e.armed_at = now;
                return true;
            }
            gone.push(e.id);
            false
        });
        gone
    }
}
