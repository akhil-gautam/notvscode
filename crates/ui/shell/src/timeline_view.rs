//! The Timeline view of the Explorer container (`timeline`, VS Code's `TimelinePane` over the git
//! extension's `GitTimelineProvider`): the git history of the active file, or of the file it was
//! pinned to. Pages are asked for with one entry more than the page size and the extra one's hash
//! is the next page's cursor; the next page loads at the end of the list (`timeline.pageOnScroll`)
//! or from a "Load more" row. The git source is [`crate::git_timeline`], run through
//! `run_git_result`.
use crate::{
    diff_editor::{Change, Side},
    git_timeline::{
        self, Item, ItemKind, Settings, commit_page, first_page_extras, max_entries, relative_times,
    },
    globals::ThemeExt,
    layout as l,
    panes::{PaneBox, TIMELINE},
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, FocusHandle, MouseButton, MouseDownEvent,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_scm::timeline::LogFileOptions;
use nv_workspace::OpenMode;
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const VIEW_ID: &str = TIMELINE;

/// Strings of `timelinePane` (nls 24732-24738).
pub mod strings {
    pub const NO_EDITOR: &str = "The active editor cannot provide timeline information.";
    pub fn loading(name: &str) -> String {
        format!("Loading timeline for {name}...")
    }
    pub const NO_INFORMATION: &str = "No timeline information was provided.";
    pub const NO_SOURCE: &str = "Source Control has not been configured.";
    pub const LOAD_MORE: &str = "Load more";
    pub const LOADING: &str = "Loading...";
    pub const PIN: &str = "Pin the Current Timeline";
    pub const UNPIN: &str = "Unpin the Current Timeline";
    pub const OPEN_COMPARISON: &str = "Open Comparison";
}

/// What the pane says instead of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    NoEditor,
    Loading(String),
    NoInformation,
    NoSource,
}

impl Message {
    pub fn text(&self) -> String {
        match self {
            Message::NoEditor => strings::NO_EDITOR.to_string(),
            Message::Loading(name) => strings::loading(name),
            Message::NoInformation => strings::NO_INFORMATION.to_string(),
            // `this.message+=" "+d(24737)` when `scm.providerCount` is 0 (WB 18579586).
            Message::NoSource => format!("{} {}", strings::NO_INFORMATION, strings::NO_SOURCE),
        }
    }
}

/// What a status refresh must leave unchanged for the list to stay: where HEAD is and the
/// file's state in the index and the working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fingerprint {
    head: Option<String>,
    staged: Option<&'static str>,
    working: Option<&'static str>,
}

/// The relative times of the loaded items and what they were built for: the list's revision,
/// its length and the minute.
#[derive(Default)]
struct TimesCache {
    key: Option<(u64, usize, i64)>,
    rows: Vec<(String, bool)>,
}

pub struct TimelineView {
    pub(crate) focus: FocusHandle,
    pub(crate) focused: bool,
    pub(crate) hovered: bool,
    pub(crate) scroll: UniformListScrollHandle,
    /// `followActiveEditor`: the pane shows the active editor's file until it is pinned.
    pub(crate) follow: bool,
    pub(crate) uri: Option<PathBuf>,
    pub(crate) items: Vec<Item>,
    /// The hash the next page starts at.
    pub(crate) cursor: Option<String>,
    pub(crate) loading: bool,
    /// Bumped by every request; a reply for an older one is dropped.
    epoch: u64,
    pub(crate) selected: Option<usize>,
    /// `git.timeline.selectedForCompare`: the item and the file it was selected for.
    pub(crate) compare: Option<(PathBuf, Item)>,
    /// What was loaded: the file, and whether it has been loaded since the pane opened.
    loaded: Option<PathBuf>,
    stale: bool,
    fingerprint: Option<Fingerprint>,
    /// The settings the list was built with: a change reloads it.
    settings_seen: Option<Settings>,
    /// `repoOperationDate`: when the last operation ran (the Staged Changes entry's time).
    operation_ms: i64,
    /// The pane's body height as last drawn, for a `null` page size.
    pub(crate) body_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// Bumped whenever `items` changes, so the cached times know when to be rebuilt.
    items_rev: u64,
    /// `rjn`'s output (the relative time and whether it repeats the row above) for each item,
    /// built once per list change or minute rather than once per drawn row.
    times: std::cell::RefCell<TimesCache>,
    /// How many times the times were built. For tests.
    pub(crate) time_builds: std::cell::Cell<u64>,
    /// The log requests made. For tests.
    pub(crate) requests: std::cell::Cell<u64>,
    /// The `-n` of each request. For tests.
    pub(crate) asked: std::cell::RefCell<Vec<usize>>,
}

impl TimelineView {
    pub(crate) fn new(cx: &mut Context<Workbench>) -> Self {
        TimelineView {
            focus: cx.focus_handle(),
            focused: false,
            hovered: false,
            scroll: UniformListScrollHandle::new(),
            follow: true,
            uri: None,
            items: Vec::new(),
            cursor: None,
            loading: false,
            epoch: 0,
            selected: None,
            compare: None,
            loaded: None,
            stale: true,
            fingerprint: None,
            settings_seen: None,
            operation_ms: now_ms(),
            body_height: Default::default(),
            items_rev: 0,
            times: Default::default(),
            time_builds: Default::default(),
            requests: Default::default(),
            asked: Default::default(),
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn base_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The side of a diff a ref names: `HEAD`, `~` (the index), empty (the working tree) or a
/// commit.
fn side_of(reference: &str) -> Side {
    match reference {
        "HEAD" => Side::Head,
        "~" => Side::Index,
        "" => Side::WorkingTree,
        other => Side::Commit(other.to_string()),
    }
}

impl Workbench {
    fn timeline_settings(&self) -> Settings {
        let get = |key: &str| self.settings.value(key);
        let defaults = Settings::default();
        Settings {
            page_size: match get("timeline.pageSize") {
                Some(v) if v.is_null() => None,
                Some(v) => v.as_u64().map(|n| n as usize).or(defaults.page_size),
                None => defaults.page_size,
            },
            page_on_scroll: get("timeline.pageOnScroll")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.page_on_scroll),
            show_author: get("git.timeline.showAuthor")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.show_author),
            authored: get("git.timeline.date").is_some_and(|v| v.as_str() == Some("authored")),
            show_uncommitted: get("git.timeline.showUncommitted")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.show_uncommitted),
        }
    }

    /// The list was emptied: the cached times go with it.
    fn timeline_items_changed(&mut self) {
        self.timeline.items.clear();
        self.timeline.items_rev += 1;
    }

    /// The settings the pane draws with: those the list was built with, read once per change
    /// rather than once per row.
    fn timeline_settings_cached(&self) -> Settings {
        self.timeline
            .settings_seen
            .unwrap_or_else(|| self.timeline_settings())
    }

    /// The `(time, repeats the row above)` of item `ix`, built once per list change or minute.
    fn timeline_time(&self, ix: usize) -> (String, bool) {
        let minute = now_ms() / 60_000;
        let key = (self.timeline.items_rev, self.timeline.items.len(), minute);
        let mut cache = self.timeline.times.borrow_mut();
        if cache.key != Some(key) {
            cache.rows = relative_times(&self.timeline.items, now_ms() / 1000);
            cache.key = Some(key);
            self.timeline
                .time_builds
                .set(self.timeline.time_builds.get() + 1);
        }
        cache.rows.get(ix).cloned().unwrap_or_default()
    }

    /// The active editor's file (not an untitled, diff or pane tab).
    fn timeline_active_file(&self) -> Option<PathBuf> {
        let doc = self.active_document()?;
        // A diff of a file's versions shows that file's timeline (`SideBySideEditor.PRIMARY`);
        // a compare of texts or other files has none.
        if let Some(diff) = &doc.diff {
            let change = &diff.change;
            return matches!(
                change.modified,
                Side::WorkingTree | Side::Index | Side::Head | Side::Commit(_)
            )
            .then(|| change.file.clone());
        }
        (doc.pane.is_none() && doc.virtual_name.is_none())
            .then(|| doc.path.clone())
            .flatten()
    }

    fn timeline_shown(&self) -> bool {
        self.panes.is_visible(TIMELINE) && !self.panes.is_collapsed(TIMELINE)
    }

    pub(crate) fn timeline_message(&self) -> Option<Message> {
        let Some(path) = &self.timeline.uri else {
            return Some(Message::NoEditor);
        };
        if self.scm.repository().is_none() {
            return Some(Message::NoSource);
        }
        if self.timeline.items.is_empty() {
            return Some(if self.timeline.loading {
                Message::Loading(base_name(path))
            } else {
                Message::NoInformation
            });
        }
        None
    }

    /// The pane follows the active editor (unless pinned) and loads when what it shows is
    /// not what it holds. Cheap: called on every cursor move.
    pub(crate) fn timeline_sync(&mut self, cx: &mut Context<Self>) {
        if self.timeline.follow {
            let file = self.timeline_active_file();
            if file != self.timeline.uri {
                self.timeline.uri = file;
                self.timeline.stale = true;
            }
        }
        if !self.timeline_shown() {
            return;
        }
        if self.timeline.stale || self.timeline.loaded != self.timeline.uri {
            self.timeline_schedule(true, cx);
        }
    }

    /// Start a request from where a window is at hand.
    fn timeline_schedule(&mut self, reset: bool, cx: &mut Context<Self>) {
        // One request per state: whatever asks again before it starts is served by it.
        self.timeline.stale = false;
        self.timeline.loaded = self.timeline.uri.clone();
        if reset {
            self.timeline_items_changed();
            self.timeline.cursor = None;
            self.timeline.selected = None;
        }
        let window = self.window;
        cx.spawn(async move |this, cx| {
            nv_widgets::busy::update_window_when_free(window, cx, |window, app| {
                this.update(app, |wb, cx| wb.timeline_load(reset, window, cx))
            })
            .await;
        })
        .detach();
        cx.notify();
    }

    /// Ask the log for a page: the first (`reset`) or the one at `cursor`.
    fn timeline_load(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.timeline.uri.clone() else {
            self.timeline_items_changed();
            cx.notify();
            return;
        };
        if self.scm.repository().is_none() || !self.git_allowed() {
            self.timeline_items_changed();
            cx.notify();
            return;
        }
        let cursor = if reset {
            None
        } else {
            self.timeline.cursor.clone()
        };
        if !reset && cursor.is_none() {
            return;
        }
        let settings = self.timeline_settings();
        self.timeline.settings_seen = Some(settings);
        let limit = git_timeline::limit(&settings, self.timeline.body_height.get());
        let n = max_entries(limit);
        self.timeline.epoch += 1;
        let epoch = self.timeline.epoch;
        self.timeline.loading = true;
        self.timeline.requests.set(self.timeline.requests.get() + 1);
        self.timeline.asked.borrow_mut().push(n);
        let first = cursor.is_none();
        let log_path = path.clone();
        self.run_git_result(
            None,
            move |repo| {
                let entries = repo.log_file(
                    &log_path,
                    &LogFileOptions {
                        max_entries: Some(n),
                        hash: cursor,
                        follow: true,
                        short_stats: true,
                    },
                )?;
                let empty = repo.empty_tree().unwrap_or_default();
                Ok((entries, empty))
            },
            move |wb, result, _window, cx| {
                // A reply for a file the pane no longer shows, or for a request since made
                // again, is for nothing.
                if wb.timeline.epoch != epoch || wb.timeline.uri.as_ref() != Some(&path) {
                    return;
                }
                wb.timeline.loading = false;
                match result {
                    Ok((entries, empty)) => {
                        let now = now_ms() / 1000;
                        let page = commit_page(entries, Some(n), &empty, &settings, now);
                        let mut items = Vec::new();
                        if first {
                            let (staged, working) = wb.timeline_file_status(&path);
                            items = first_page_extras(
                                staged,
                                working,
                                &settings,
                                wb.timeline.operation_ms,
                                now_ms(),
                            );
                            wb.timeline.fingerprint = Some(wb.timeline_fingerprint(&path));
                        }
                        items.extend(page.items);
                        wb.timeline.items.extend(items);
                        wb.timeline.items_rev += 1;
                        wb.timeline.cursor = page.cursor;
                    }
                    Err(err) => {
                        tracing::warn!(%err, "the timeline could not be read");
                        wb.timeline.cursor = None;
                    }
                }
                cx.notify();
            },
            window,
            cx,
        );
    }

    /// `path`'s status text in the index and working tree groups.
    fn timeline_file_status(&self, path: &Path) -> (Option<&'static str>, Option<&'static str>) {
        let Some(state) = self.scm.state() else {
            return (None, None);
        };
        let find = |group: &[nv_scm::Resource]| {
            group
                .iter()
                .find(|r| r.path == path)
                .map(|r| r.status.text())
        };
        (find(&state.index), find(&state.working_tree))
    }

    fn timeline_fingerprint(&self, path: &Path) -> Fingerprint {
        let (staged, working) = self.timeline_file_status(path);
        Fingerprint {
            head: self.scm.state().and_then(|s| s.head.commit.clone()),
            staged,
            // The working tree entry only matters while it shows.
            working: working.filter(|_| self.timeline_settings().show_uncommitted),
        }
    }

    /// A status run landed: reload when HEAD moved or the file's state changed (a commit,
    /// checkout, pull, push, stage). Not on every run: reading the log itself runs one.
    pub(crate) fn timeline_status_landed(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.timeline.uri.clone() else {
            return;
        };
        let now = self.timeline_fingerprint(&path);
        match &self.timeline.fingerprint {
            Some(before) if *before == now => {}
            Some(_) => {
                self.timeline.operation_ms = now_ms();
                self.timeline.fingerprint = Some(now);
                if self.timeline_shown() {
                    self.timeline_schedule(true, cx);
                } else {
                    self.timeline.stale = true;
                }
            }
            None => {
                self.timeline.fingerprint = Some(now);
                if self.timeline_shown() && self.timeline.loaded.is_none() {
                    self.timeline.stale = true;
                    self.timeline_sync(cx);
                }
            }
        }
    }

    /// A `git.timeline.*` or `timeline.*` setting changed.
    pub(crate) fn timeline_settings_changed(&mut self, cx: &mut Context<Self>) {
        let now = self.timeline_settings();
        let before = self.timeline.settings_seen.replace(now);
        if before.is_none_or(|b| b == now) {
            return;
        }
        if self.timeline_shown() {
            self.timeline_schedule(true, cx);
        } else {
            self.timeline.stale = true;
        }
    }

    /// `timeline.refresh`.
    pub(crate) fn timeline_refresh(&mut self, cx: &mut Context<Self>) {
        self.timeline.stale = true;
        if self.timeline_shown() {
            self.timeline_schedule(true, cx);
        }
    }

    /// `timeline.toggleFollowActiveEditor`.
    pub(crate) fn timeline_toggle_follow(&mut self, cx: &mut Context<Self>) {
        self.timeline.follow = !self.timeline.follow;
        if self.timeline.follow {
            // Following again: the active editor's file replaces the pinned one.
            self.timeline_sync(cx);
        }
        cx.notify();
    }

    /// `files.openTimeline`: `TimelineService.setUri` opens the view (expanded, list focused),
    /// then the pane pins itself to the file and loads it.
    #[doc(hidden)]
    pub fn timeline_open_for(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timeline.follow = false;
        self.timeline.uri = Some(path);
        self.timeline.stale = true;
        self.open_timeline_view(window, cx);
    }

    /// Show the Explorer with the Timeline pane open, and schedule its load.
    fn open_timeline_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        self.sidebar_view = crate::search_view::SidebarView::Explorer;
        self.panes.set_visible(TIMELINE, true);
        self.panes.set_collapsed(TIMELINE, false);
        self.timeline_sync(cx);
        window.focus(&self.timeline.focus.clone(), cx);
        cx.notify();
    }

    /// `timeline.focus`: show the Explorer, open the pane and focus its list.
    pub fn focus_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_timeline_view(window, cx);
    }

    /// The next page (the end of the list was reached, or "Load more" was clicked).
    pub(crate) fn timeline_load_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.timeline.loading || self.timeline.cursor.is_none() {
            return;
        }
        self.timeline_load(false, window, cx);
        cx.notify();
    }

    // ---- items -------------------------------------------------------------------------------

    pub(crate) fn timeline_item(&self, ix: usize) -> Option<&Item> {
        self.timeline.items.get(ix)
    }

    /// `git.timeline.openDiff`: the commit against the one before it, in a preview tab.
    pub(crate) fn timeline_open_diff(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(path)) = (self.timeline_item(ix).cloned(), self.timeline.uri.clone())
        else {
            return;
        };
        let change = Change {
            title: item.open_diff_title(&base_name(&path)),
            head_path: path.clone(),
            file: path,
            original: Some(side_of(&item.previous_ref)),
            modified: side_of(&item.reference),
        };
        self.open_change(change, OpenMode::Preview, window, cx);
    }

    pub(crate) fn timeline_copy(&mut self, ix: usize, message: bool, cx: &mut Context<Self>) {
        let Some(item) = self
            .timeline_item(ix)
            .filter(|i| i.kind == ItemKind::Commit)
        else {
            return;
        };
        let text = if message {
            item.message.clone()
        } else {
            item.reference.clone()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    pub(crate) fn timeline_select_for_compare(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (Some(item), Some(path)) = (self.timeline_item(ix).cloned(), self.timeline.uri.clone())
        else {
            return;
        };
        self.timeline.compare = Some((path, item));
        cx.notify();
    }

    /// `git.timeline.compareWithSelected`: the item chosen earlier against this one.
    pub(crate) fn timeline_compare_with_selected(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(path)) = (self.timeline_item(ix).cloned(), self.timeline.uri.clone())
        else {
            return;
        };
        let Some((for_path, selected)) = self.timeline.compare.clone() else {
            return;
        };
        if for_path != path {
            return;
        }
        let name = base_name(&path);
        let change = Change {
            title: format!(
                "{} \u{2194} {}",
                selected.compare_title(&name),
                item.compare_title(&name)
            ),
            head_path: path.clone(),
            file: path,
            original: Some(side_of(&selected.reference)),
            modified: side_of(&item.reference),
        };
        self.open_change(change, OpenMode::Preview, window, cx);
    }

    /// The row a command from a menu names (`{"index": n}`), else the selected one.
    pub(crate) fn timeline_target(&self, args: &nv_command::Args) -> Option<usize> {
        args.get::<usize>("index").or(self.timeline.selected)
    }

    #[doc(hidden)]
    pub fn timeline_pane_open(&self) -> bool {
        self.timeline_shown()
    }

    #[doc(hidden)]
    pub fn timeline_time_builds(&self) -> u64 {
        self.timeline.time_builds.get()
    }

    #[doc(hidden)]
    pub fn timeline_items(&self) -> Vec<Item> {
        self.timeline.items.clone()
    }

    #[doc(hidden)]
    pub fn timeline_message_text(&self) -> Option<String> {
        self.timeline_message().map(|m| m.text())
    }

    #[doc(hidden)]
    pub fn timeline_following(&self) -> bool {
        self.timeline.follow
    }

    #[doc(hidden)]
    pub fn timeline_file(&self) -> Option<PathBuf> {
        self.timeline.uri.clone()
    }

    #[doc(hidden)]
    pub fn timeline_has_more(&self) -> bool {
        self.timeline.cursor.is_some()
    }

    #[doc(hidden)]
    pub fn timeline_requests(&self) -> Vec<usize> {
        self.timeline.asked.borrow().clone()
    }

    #[doc(hidden)]
    pub fn timeline_load_more_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.timeline_load_more(window, cx);
    }

    // ---- keyboard ----------------------------------------------------------------------------

    pub(crate) fn timeline_list_command(
        &mut self,
        command: crate::lists::ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lists::ListCommand as C;
        let len = self.timeline.items.len();
        match command {
            C::Move(mv) => {
                if let Some(ix) = crate::lists::move_row(self.timeline.selected, len, mv) {
                    self.timeline.selected = Some(ix);
                    self.timeline
                        .scroll
                        .scroll_to_item(ix, gpui::ScrollStrategy::Nearest);
                    if ix + 1 == len && self.timeline_settings().page_on_scroll {
                        self.timeline_load_more(window, cx);
                    }
                }
            }
            C::Select => {
                if let Some(ix) = self.timeline.selected {
                    self.timeline_open_diff(ix, window, cx);
                }
            }
            C::Clear => self.timeline.selected = None,
            C::Expand | C::Collapse | C::CollapseAll | C::ToggleExpand => {}
        }
        cx.notify();
    }

    pub(crate) fn write_timeline_context(&self, keys: &mut nv_keymap::ContextKeys) {
        // `updateHasProviderContext`: the Git extension's timeline provider is registered.
        let git_on = self
            .settings
            .value("git.enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        keys.set_bool("timelineHasProvider", git_on && self.git_allowed());
        keys.set_bool("timelineFollowActiveEditor", self.timeline.follow);
        keys.set_bool(
            "timelineFocused",
            self.timeline.focused && !self.panes.is_collapsed(TIMELINE),
        );
        keys.set_bool(
            "git.timeline.selectedForCompare",
            self.timeline.compare.is_some(),
        );
    }

    // ---- drawing -----------------------------------------------------------------------------

    fn render_timeline_body(&self, body: f32, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        self.timeline.body_height.set(body);
        let frame = div()
            .id("timeline-body")
            .debug_selector(|| "timeline-body".into())
            .track_focus(&self.timeline.focus)
            .relative()
            .flex_none()
            .h(px(body))
            .w_full()
            .overflow_hidden();
        let message = self.timeline_message();
        let more =
            self.timeline.cursor.is_some() && !self.timeline_settings_cached().page_on_scroll;
        let count = self.timeline.items.len() + usize::from(more);
        let list = (count > 0).then(|| {
            uniform_list(
                "timeline-list",
                count,
                cx.processor(
                    move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                        range
                            .filter_map(|ix| {
                                Some(crate::parts::list_item(wb.render_timeline_row(ix, cx)?))
                            })
                            .collect()
                    },
                ),
            )
            .track_scroll(&self.timeline.scroll)
            .debug_selector(|| "timeline-list".into())
            .size_full()
        });
        frame
            .children(list)
            .children(message.map(|m| {
                div()
                    .debug_selector(|| "timeline-message".into())
                    .absolute()
                    .px(px(22.))
                    .pt(px(10.))
                    .opacity(0.5)
                    .text_color(color(t, "sideBar.foreground"))
                    .child(m.text())
            }))
            .into_any_element()
    }

    fn render_timeline_row(
        &self,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let t = cx.theme();
        let selected = self.timeline.selected == Some(ix);
        let focused = self.timeline.focused;
        let on_selection = selected && focused;
        let fg = if on_selection {
            color(t, "list.activeSelectionForeground")
        } else {
            color(t, "sideBar.foreground")
        };
        let base = div()
            .id(("timeline-row", ix))
            .debug_selector(move || format!("timeline-row-{ix}"))
            .h(px(l::LIST_ROW_HEIGHT))
            .mx(px(l::LIST_ROW_INSET))
            .pl(px(6.))
            .flex()
            .items_center()
            .rounded(px(l::LIST_ROW_RADIUS))
            .text_color(fg)
            .when(on_selection, |d| {
                d.bg(color(t, "list.activeSelectionBackground"))
            })
            .when(selected && !focused, |d| {
                d.bg(color(t, "list.inactiveSelectionBackground"))
            })
            .when(!selected, |d| {
                d.hover(|d| d.bg(color(t, "list.hoverBackground")))
            });
        // The "Load more" row after the last item.
        let Some(item) = self.timeline.items.get(ix) else {
            let label = if self.timeline.loading {
                strings::LOADING
            } else {
                strings::LOAD_MORE
            };
            return Some(
                base.child(div().flex_none().w(px(22.)))
                    .child(label)
                    .on_click(cx.listener(|wb, _: &ClickEvent, window, cx| {
                        wb.timeline_load_more(window, cx)
                    })),
            );
        };
        // The last row asks for the next page when the pane pages on scroll.
        if ix + 1 == self.timeline.items.len()
            && self.timeline.cursor.is_some()
            && !self.timeline.loading
            && self.timeline_settings_cached().page_on_scroll
        {
            let window = self.window;
            cx.spawn(async move |this, cx| {
                update_workbench_later(window, this, cx).await;
            })
            .detach();
        }
        let (time, duplicate) = self.timeline_time(ix);
        let icon_kind = if item.kind == ItemKind::Uncommitted {
            Icon::CircleOutline
        } else {
            Icon::GitCommit
        };
        let tip = item.tooltip.clone();
        Some(
            base.child(
                div()
                    .flex_none()
                    .pr(px(6.))
                    .child(icon(icon_kind, px(16.), fg)),
            )
            .child(
                div()
                    .id(("timeline-label", ix))
                    .debug_selector(move || format!("timeline-label-{ix}"))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .tooltip(move |_, cx| {
                        cx.new(|_| crate::code_actions::ReasonTip(tip.clone()))
                            .into()
                    })
                    .child(item.label.clone())
                    .when(!item.description.is_empty(), |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("timeline-description-{ix}"))
                                .ml(px(6.))
                                .opacity(0.7)
                                .text_size(px(13. * 0.9))
                                .child(item.description.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .debug_selector(move || format!("timeline-time-{ix}"))
                    .flex_none()
                    .ml(px(2.))
                    .mr(px(4.))
                    .opacity(0.5)
                    .when(duplicate && !selected, |d| d.invisible().w(px(10.)))
                    .child(time),
            )
            .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                window.focus(&wb.timeline.focus.clone(), cx);
                wb.timeline.selected = Some(ix);
                wb.timeline_open_diff(ix, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    wb.timeline.selected = Some(ix);
                    wb.show_timeline_item_menu(ix, ev.position, window, cx);
                }),
            ),
        )
    }

    /// The pane's box in the container.
    pub(crate) fn render_timeline_pane(&self, b: &PaneBox, cx: &Context<Self>) -> AnyElement {
        let collapsed = self.panes.is_collapsed(TIMELINE);
        let show_actions = self.timeline.focused || self.timeline.hovered;
        let t = cx.theme();
        let fg = color(t, "icon.foreground");
        let button = |id: &'static str, i: Icon, command: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .size(px(l::TOOLBAR_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(l::LIST_ROW_RADIUS))
                .hover(|d| d.bg(color(t, "toolbar.hoverBackground")))
                .child(icon(i, px(l::TOOLBAR_ICON), fg))
                .on_click(cx.listener(move |wb, _, window, cx| {
                    cx.stop_propagation();
                    wb.run_command(command, window, cx)
                }))
                .into_any_element()
        };
        // `navigation` order 98 (pin) then 99 (refresh).
        let actions: Vec<AnyElement> = if collapsed || !show_actions {
            Vec::new()
        } else {
            vec![
                if self.timeline.follow {
                    button(
                        "timeline-pin",
                        Icon::Pin,
                        "timeline.toggleFollowActiveEditor",
                    )
                } else {
                    button(
                        "timeline-unpin",
                        Icon::Pinned,
                        "timeline.toggleFollowActiveEditor",
                    )
                },
                button("timeline-refresh", Icon::Refresh, "timeline.refresh"),
            ]
        };
        // `updateFilename`: the file's name, with `(pinned)` once pinned.
        let description = self.timeline.uri.as_ref().map(|p| {
            if self.timeline.follow {
                base_name(p)
            } else {
                format!("{} (pinned)", base_name(p))
            }
        });
        let header =
            self.render_pane_header(TIMELINE, "Timeline", description, collapsed, actions, cx);
        let body = (!collapsed).then(|| self.render_timeline_body(b.body, cx));
        div()
            .id("timeline-pane")
            .debug_selector(|| "timeline-pane".into())
            .flex_none()
            .h(px(b.header + b.body))
            .w_full()
            .flex()
            .flex_col()
            .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                wb.timeline.hovered = *hovered;
                cx.notify();
            }))
            .child(header)
            .children(body)
            .into_any_element()
    }

    /// Right click on an item (`MenuId.TimelineItemContext`).
    pub(crate) fn show_timeline_item_menu(
        &mut self,
        ix: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.timeline_item(ix) else {
            return;
        };
        let mut keys = self.overflow_keys();
        keys.set("view", VIEW_ID);
        keys.set("timelineItem", item.kind.context_value());
        self.write_timeline_context(&mut keys);
        self.show_context_menu(
            crate::context_menus::MenuRequest {
                menu: crate::context_menus::TIMELINE_ITEM_CONTEXT,
                keys,
                args: nv_command::Args(serde_json::json!({ "index": ix })),
                anchor: crate::context_menus::pointer_anchor(position),
                restore: crate::context_menus::Restore::Previous,
                label_arg: None,
                target: crate::context_menus::MenuTarget::Global,
            },
            window,
            cx,
        );
    }
}

/// The next page, once the app is free (the row that asks is being drawn).
async fn update_workbench_later(
    window: gpui::AnyWindowHandle,
    this: gpui::WeakEntity<Workbench>,
    cx: &mut gpui::AsyncApp,
) {
    nv_widgets::busy::update_window_when_free(window, cx, |window, app| {
        this.update(app, |wb, cx| wb.timeline_load_more(window, cx))
    })
    .await;
}

pub(crate) fn register_timeline_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench as register;
    // `timeline.focus` is the view's focus command (`focus_views`).
    register(
        reg,
        "timeline.refresh",
        "Refresh",
        Some("Timeline"),
        |wb, _, cx| wb.timeline_refresh(cx),
    );
    // The two titles of the one command (`wLo`): the title bar shows the one that applies.
    register(
        reg,
        "timeline.toggleFollowActiveEditor",
        strings::PIN,
        Some("Timeline"),
        |wb, _, cx| wb.timeline_toggle_follow(cx),
    );
    // The item commands act on the row a menu names (`{"index": n}`), else the selected one.
    type Action = fn(&mut Workbench, usize, &mut Window, &mut Context<Workbench>);
    let items: [(&'static str, &'static str, Action); 6] = [
        ("git.timeline.openDiff", "Open Changes", |wb, ix, w, cx| {
            wb.timeline_open_diff(ix, w, cx)
        }),
        ("git.timeline.viewCommit", "Open Commit", |wb, ix, w, cx| {
            wb.timeline_open_diff(ix, w, cx)
        }),
        (
            "git.timeline.copyCommitId",
            "Copy Commit Hash",
            |wb, ix, _, cx| wb.timeline_copy(ix, false, cx),
        ),
        (
            "git.timeline.copyCommitMessage",
            "Copy Commit Message",
            |wb, ix, _, cx| wb.timeline_copy(ix, true, cx),
        ),
        (
            "git.timeline.selectForCompare",
            "Select for Compare",
            |wb, ix, _, cx| wb.timeline_select_for_compare(ix, cx),
        ),
        (
            "git.timeline.compareWithSelected",
            "Compare with Selected",
            |wb, ix, w, cx| wb.timeline_compare_with_selected(ix, w, cx),
        ),
    ];
    for (id, title, action) in items {
        reg.register(
            nv_command::CommandMeta {
                id: nv_command::CommandId(id),
                title,
                category: Some("Git"),
            },
            std::rc::Rc::new(move |args: &nv_command::Args, _window, cx| {
                let args = args.clone();
                Workbench::update_active(cx, move |wb, w, cx| {
                    if let Some(ix) = wb.timeline_target(&args) {
                        action(wb, ix, w, cx)
                    }
                })
            }),
        )
        .expect("unique");
    }
    // `files.openTimeline` acts on the Explorer entry a menu was opened on.
    reg.register(
        nv_command::CommandMeta {
            id: nv_command::CommandId("files.openTimeline"),
            title: "Open Timeline",
            category: None,
        },
        std::rc::Rc::new(|args: &nv_command::Args, _window, cx| {
            let path = args.get::<PathBuf>("path");
            Workbench::update_active(cx, move |wb, window, cx| {
                if let Some(path) = path.or_else(|| wb.timeline_active_file()) {
                    wb.timeline_open_for(path, window, cx)
                }
            })
        }),
    )
    .expect("unique");
}
