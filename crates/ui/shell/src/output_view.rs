//! The Output panel view: VS Code's `OutputViewPane` and `workbench.output.*` /
//! `workbench.action.output.*` commands (workbench bundle, `registerActions` at ~16719900).
//!
//! The channels live in an [`OutputHub`] (nv_output, which bounds every channel's memory); the
//! view keeps no copy of them. It draws the lines of the active channel that pass the filter
//! through a `uniform_list`, so a frame builds only the visible rows, and it keeps the indexes
//! of the passing lines (not the lines), extended incrementally when the channel grows. The
//! rows are drawn in the editor font; there is no word wrap and no text selection yet.
use crate::{
    commands::register_on_workbench,
    context_menus::{MenuRequest, MenuTarget, OUTPUT_FILTER_MENU, Restore},
    globals::{AppHandler, ThemeExt},
    layout as l,
    panel::PanelView,
    pickers::{ItemsPick, PickAction, PickItem},
    quick_input::QuickKind,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, Context, Entity, Focusable, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_command::Registry;
use nv_icons::{Icon, icon};
use nv_output::{
    Channel, ChannelGroup, ChannelId, ChannelInfo, ChannelKind, Filter, LevelMask, LogLevel,
    OutputHub, parse,
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// The hub is shared with the threads that log into it.
pub type SharedHub = Arc<Mutex<OutputHub>>;

/// The id of the Git channel (the git extension's "Git" output channel).
pub const GIT_CHANNEL: &str = "git";

pub mod strings {
    pub const FILTER_PLACEHOLDER: &str = "Filter (e.g. text, !excludeText, text1,text2)";
    pub const SELECT_CHANNEL: &str = "Select Output Channel";
    pub const CLEAR_FILTER: &str = "Clear filters text";
    pub const SMART_SCROLL_KEY: &str = "output.smartScroll.enabled";
}

const CLEAR_OUTPUT: &str = "workbench.output.action.clearOutput";
const TOGGLE_AUTO_SCROLL: &str = "workbench.output.action.toggleAutoScroll";
const OPEN_ACTIVE: &str = "workbench.action.openActiveLogOutputFile";
const SHOW_CHANNELS: &str = "workbench.action.showOutputChannels";
const SWITCH_OUTPUT: &str = "workbench.output.action.switchBetweenOutputs";
const CLEAR_FILTER_TEXT: &str = "workbench.actions.workbench.panel.output.clearFilterText";

/// The level toggles: command id, title (the bundle's `ydt`), level.
const LEVEL_TOGGLES: [(&str, &str, LogLevel); 5] = [
    (
        "workbench.actions.workbench.panel.output.toggle.trace",
        "Trace",
        LogLevel::Trace,
    ),
    (
        "workbench.actions.workbench.panel.output.toggle.debug",
        "Debug",
        LogLevel::Debug,
    ),
    (
        "workbench.actions.workbench.panel.output.toggle.info",
        "Info",
        LogLevel::Info,
    ),
    (
        "workbench.actions.workbench.panel.output.toggle.warn",
        "Warning",
        LogLevel::Warning,
    ),
    (
        "workbench.actions.workbench.panel.output.toggle.error",
        "Error",
        LogLevel::Error,
    ),
];

/// The context key of each level (the bundle's `pti`..`fti`; the fourth says "warning").
const LEVEL_KEYS: [(&str, LogLevel); 5] = [
    ("output.filter.trace", LogLevel::Trace),
    ("output.filter.debug", LogLevel::Debug),
    ("output.filter.info", LogLevel::Info),
    ("output.filter.warning", LogLevel::Warning),
    ("output.filter.error", LogLevel::Error),
];

/// The context keys the Output view sets (see [`Workbench::write_output_context`]).
pub const OUTPUT_CONTEXT_KEYS: [&str; 9] = [
    "outputFilterFocus",
    "outputView.scrollLock",
    "activeOutputChannel",
    "activeLogOutput.isLog",
    "output.filter.trace",
    "output.filter.debug",
    "output.filter.info",
    "output.filter.warning",
    "output.filter.error",
];

/// A hub with the channels every window has.
pub(crate) fn new_hub() -> SharedHub {
    let mut hub = OutputHub::new();
    hub.channel(
        ChannelId(GIT_CHANNEL.into()),
        "Git",
        ChannelKind::Log,
        ChannelGroup::Extension,
    );
    Arc::new(Mutex::new(hub))
}

/// The indexes of the lines of one channel that pass one filter, for one state of the channel.
#[derive(Default)]
struct FilterCache {
    channel: Option<ChannelId>,
    text: String,
    levels: Option<LevelMask>,
    /// `text` parsed, with `levels`; parsed again only when `text` changes.
    filter: Option<Filter>,
    /// How often `text` was parsed (a frame that changes nothing adds none).
    parses: u32,
    /// How many lines of the channel were looked at, and what it had dropped by then.
    scanned: usize,
    dropped: u64,
    generation: u64,
    /// Indexes into the channel, ascending.
    indexes: Vec<u32>,
}

impl FilterCache {
    /// Bring the cache up to date with `channel` under `filter` (parsed from `text`). Lines the
    /// channel dropped from its front are dropped here too; new lines are looked at once; the
    /// last line is looked at again (an append without a newline continues it).
    fn sync(&mut self, id: &ChannelId, channel: &Channel, text: &str, levels: LevelMask) {
        let same =
            self.channel.as_ref() == Some(id) && self.text == text && self.levels == Some(levels);
        if !same {
            if self.text != text || self.filter.is_none() {
                let mut filter = parse(text);
                filter.levels = levels;
                self.filter = Some(filter);
                self.parses += 1;
            } else if let Some(filter) = &mut self.filter {
                filter.levels = levels;
            }
            self.channel = Some(id.clone());
            self.text.clear();
            self.text.push_str(text);
            self.levels = Some(levels);
            self.scanned = 0;
            self.dropped = channel.dropped_lines();
            self.indexes.clear();
        } else if self.generation == channel.generation() {
            return;
        }
        let delta = channel.dropped_lines().saturating_sub(self.dropped) as usize;
        if delta > 0 {
            self.dropped = channel.dropped_lines();
            self.indexes.retain(|&i| i as usize >= delta);
            for i in &mut self.indexes {
                *i -= delta as u32;
            }
            self.scanned = self.scanned.saturating_sub(delta);
        }
        let len = channel.len();
        if self.scanned > len {
            self.scanned = 0;
            self.indexes.clear();
        }
        if self.scanned > 0 {
            // The last line may have grown.
            self.scanned -= 1;
            if self
                .indexes
                .last()
                .is_some_and(|&i| i as usize == self.scanned)
            {
                self.indexes.pop();
            }
        }
        let Some(filter) = &self.filter else { return };
        for ix in self.scanned..len {
            if let Some(line) = channel.get(ix)
                && filter.matches(&line.text, line.level)
            {
                self.indexes.push(ix as u32);
            }
        }
        self.scanned = len;
        self.generation = channel.generation();
    }
}

/// The Output view's state.
pub struct OutputState {
    /// The channel shown (`None`: the first one the hub has).
    pub active: Option<ChannelId>,
    pub filter: String,
    pub levels: LevelMask,
    pub scroll_lock: bool,
    scroll: UniformListScrollHandle,
    cache: RefCell<FilterCache>,
    /// The rows of the last frame, and the most rows one frame built.
    rendered: Cell<(usize, usize)>,
    max_rendered: Cell<usize>,
    /// The channel generation and line count the view last followed to its end; and a
    /// request to follow.
    followed: Cell<(u64, usize)>,
    follow: Cell<bool>,
    input: Entity<TextInput>,
    pub(crate) filter_focused: bool,
    /// The editor font as of the last settings change: family, size, line height.
    font: (SharedString, f32, f32),
    _subscriptions: Vec<Subscription>,
}

pub(crate) fn input_style(cx: &App) -> TextInputStyle {
    let t = cx.theme();
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: color(t, "input.foreground"),
        placeholder: color(t, "input.placeholderForeground"),
        selection: color(t, "editor.selectionBackground"),
        cursor: color(t, "editorCursor.foreground"),
    }
}

impl OutputState {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workbench>) -> OutputState {
        let style = input_style(cx);
        let input = cx.new(|cx| TextInput::new(strings::FILTER_PLACEHOLDER, style, cx));
        let changed = cx.subscribe(&input, |wb, input, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                wb.output.filter = input.read(cx).text().to_string();
                cx.notify();
            }
        });
        let handle = input.focus_handle(cx);
        let focus_in = cx.on_focus_in(&handle, window, |wb: &mut Workbench, _, cx| {
            wb.output.filter_focused = true;
            cx.notify();
        });
        let focus_out = cx.on_focus_out(&handle, window, |wb: &mut Workbench, _, _, cx| {
            wb.output.filter_focused = false;
            cx.notify();
        });
        OutputState {
            active: None,
            filter: String::new(),
            levels: LevelMask::default(),
            scroll_lock: false,
            scroll: UniformListScrollHandle::new(),
            cache: RefCell::default(),
            rendered: Cell::new((0, 0)),
            max_rendered: Cell::new(0),
            followed: Cell::new((0, 0)),
            follow: Cell::new(true),
            input,
            filter_focused: false,
            font: ("Menlo".into(), 12., 18.),
            _subscriptions: vec![changed, focus_in, focus_out],
        }
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The channel the view shows: `active` when the hub has it, else the first registered.
fn shown_id(active: Option<&ChannelId>, hub: &OutputHub) -> Option<ChannelId> {
    match active.filter(|id| hub.get(id).is_some()) {
        Some(id) => Some(id.clone()),
        None => hub.registered().into_iter().next().map(|i| i.id),
    }
}

impl Workbench {
    /// The hub every producer logs into.
    pub fn output_hub(&self) -> SharedHub {
        self.output_hub.clone()
    }

    /// Follow the editor font (`editor.fontFamily`, `editor.fontSize`); called when the
    /// settings are applied.
    pub(crate) fn refresh_output_font(&mut self, cx: &mut App) {
        let settings = self.settings.for_language(nv_editor::PLAIN_TEXT.id);
        let style = crate::settings::editor_style(&settings, cx);
        self.output.font = (
            style.font_family.clone(),
            style.font_size.as_f32(),
            style.line_height.as_f32(),
        );
    }

    /// Log `msg` at `level` into channel `id` (stamped now), and redraw.
    pub fn output_log(
        &mut self,
        id: &ChannelId,
        level: LogLevel,
        msg: &str,
        cx: &mut Context<Self>,
    ) {
        self.output_hub
            .lock()
            .unwrap()
            .append_log(id, level, msg, now_unix_ms());
        cx.notify();
    }

    /// `OutputService.showChannel`: open the Output view on `id`.
    pub fn show_output_channel(
        &mut self,
        id: &ChannelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.output.active = Some(id.clone());
        self.output.scroll_lock = false;
        self.output.follow.set(true);
        self.panel_visible = true;
        self.panel_view = PanelView::Output;
        self.panel_changed(window, cx);
        window.focus(&self.panel_focus, cx);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// Bring the cache of passing lines up to date; how many lines pass and the channel's
    /// generation.
    fn output_sync(&self) -> (usize, u64) {
        let hub = self.output_hub.lock().unwrap();
        let Some(id) = shown_id(self.output.active.as_ref(), &hub) else {
            return (0, 0);
        };
        let Some(channel) = hub.get(&id) else {
            return (0, 0);
        };
        let mut cache = self.output.cache.borrow_mut();
        cache.sync(&id, channel, &self.output.filter, self.output.levels);
        (cache.indexes.len(), channel.generation())
    }

    /// How often the filter text was parsed.
    pub fn output_filter_parses(&self) -> u32 {
        self.output.cache.borrow().parses
    }

    /// How many lines pass the filter in the active channel.
    pub fn output_shown_count(&self) -> usize {
        self.output_sync().0
    }

    /// The text of the rows drawn in the last frame.
    pub fn output_visible_text(&self) -> Vec<String> {
        let (start, end) = self.output.rendered.get();
        let hub = self.output_hub.lock().unwrap();
        let Some(channel) = shown_id(self.output.active.as_ref(), &hub).and_then(|id| hub.get(&id))
        else {
            return Vec::new();
        };
        let cache = self.output.cache.borrow();
        (start..end)
            .filter_map(|row| {
                let ix = *cache.indexes.get(row)? as usize;
                Some(channel.get(ix)?.text.clone())
            })
            .collect()
    }

    /// The most rows any one frame built (a test hook for the visible-range bound).
    pub fn output_max_rendered_rows(&self) -> usize {
        self.output.max_rendered.get()
    }

    /// Whether the list is scrolled to its last row.
    pub fn output_at_end(&self) -> bool {
        self.output.scroll.is_scrolled_to_end().unwrap_or(true)
    }

    /// `output.smartScroll.enabled` (default true).
    fn smart_scroll(&self) -> bool {
        self.settings
            .value(strings::SMART_SCROLL_KEY)
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    /// A click in row `row` (VS Code's `layoutBodyContent`: `scrollLock = lineCount !==
    /// clickedLine`): above the last line it locks the scrolling, in the last it unlocks.
    pub fn output_click_line(&mut self, row: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.output_shown_count();
        if self.smart_scroll() && shown > 0 {
            self.set_output_scroll_lock(row.min(shown - 1) + 1 != shown, cx);
        }
    }

    fn set_output_scroll_lock(&mut self, lock: bool, cx: &mut Context<Self>) {
        if self.output.scroll_lock != lock {
            self.output.scroll_lock = lock;
            if !lock {
                self.output.follow.set(true);
            }
            cx.notify();
        }
    }

    pub fn focus_output_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.output.input.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Set the filter text (the input shows it too).
    pub fn set_output_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let input = self.output.input.clone();
        input.update(cx, |i, cx| i.set_text(text.to_string(), cx));
        self.output.filter = text.to_string();
        cx.notify();
    }

    pub fn output_filter_text(&self, cx: &App) -> String {
        self.output.input.read(cx).text().to_string()
    }

    fn clear_output(&mut self, cx: &mut Context<Self>) {
        let mut hub = self.output_hub.lock().unwrap();
        if let Some(id) = shown_id(self.output.active.as_ref(), &hub) {
            hub.clear(&id);
        }
        drop(hub);
        cx.notify();
    }

    /// The context keys of the Output view.
    pub(crate) fn write_output_context(&self, ctx: &mut nv_keymap::ContextKeys) {
        ctx.set_bool(
            "outputFilterFocus",
            self.panel_visible && self.output.filter_focused,
        );
        ctx.set_bool("outputView.scrollLock", self.output.scroll_lock);
        for (key, level) in LEVEL_KEYS {
            ctx.set_bool(key, self.output.levels.shows(level));
        }
        let hub = self.output_hub.lock().unwrap();
        let id = shown_id(self.output.active.as_ref(), &hub);
        let is_log = id
            .as_ref()
            .and_then(|id| hub.info(id))
            .is_some_and(|i| i.kind == ChannelKind::Log);
        ctx.set_bool("activeLogOutput.isLog", is_log);
        ctx.set("activeOutputChannel", id.map(|i| i.0).unwrap_or_default());
    }

    /// `showOutputChannels` / `switchBetweenOutputs`: the channel picker. The extension
    /// channels come first, then a separator, then the others, each in registration order.
    pub fn show_output_channels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (infos, active) = {
            let hub = self.output_hub.lock().unwrap();
            (
                hub.registered(),
                shown_id(self.output.active.as_ref(), &hub),
            )
        };
        let (ext, rest): (Vec<ChannelInfo>, Vec<ChannelInfo>) = infos
            .into_iter()
            .partition(|i| i.group == ChannelGroup::Extension);
        let divide = !ext.is_empty() && !rest.is_empty();
        let first_other = ext.len();
        let mut items: Vec<PickItem> = ext
            .into_iter()
            .chain(rest)
            .map(|info| PickItem::new(info.label, PickAction::ShowOutput(info.id.0)))
            .collect();
        if divide {
            items[first_other].separator = Some(String::new());
        }
        let active = active.and_then(|a| {
            items
                .iter()
                .position(|i| i.action == PickAction::ShowOutput(a.0.clone()))
        });
        let pick = ItemsPick::new(items, None, active);
        self.show_quick(strings::SELECT_CHANNEL, QuickKind::Items(pick), window, cx);
    }

    pub fn render_output(&self, cx: &Context<Self>) -> AnyElement {
        let (count, generation) = self.output_sync();
        // Follow the end while unlocked and the channel moved (or the view asked to).
        if !self.output.scroll_lock
            && count > 0
            && (self.output.follow.replace(false)
                || self.output.followed.get() != (generation, count))
        {
            self.output
                .scroll
                .scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
        self.output.followed.set((generation, count));
        let (family, size, line_height) = self.output.font.clone();
        let list = uniform_list(
            "output-lines",
            count,
            cx.processor(
                move |wb: &mut Workbench, range: Range<usize>, _window, cx| {
                    wb.output.rendered.set((range.start, range.end));
                    wb.output
                        .max_rendered
                        .set(wb.output.max_rendered.get().max(range.len()));
                    let fg = color(cx.theme(), "foreground");
                    let hub = wb.output_hub.lock().unwrap();
                    let Some(channel) =
                        shown_id(wb.output.active.as_ref(), &hub).and_then(|id| hub.get(&id))
                    else {
                        return Vec::new();
                    };
                    let cache = wb.output.cache.borrow();
                    range
                        .filter_map(|row| {
                            let text = channel.get(*cache.indexes.get(row)? as usize)?.text.clone();
                            Some(
                                div()
                                    .id(("output-line", row))
                                    .debug_selector(move || format!("output-line-{row}"))
                                    .h(px(line_height))
                                    .px(px(20.))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .font_family(family.clone())
                                    .text_size(px(size))
                                    .line_height(px(line_height))
                                    .text_color(fg)
                                    .on_click(cx.listener(move |wb, _, window, cx| {
                                        wb.output_click_line(row, window, cx)
                                    }))
                                    .child(text),
                            )
                        })
                        .collect()
                },
            ),
        )
        .track_scroll(&self.output.scroll)
        .debug_selector(|| "output-view".into())
        .flex_1()
        .min_h_0();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(list)
            .into_any_element()
    }

    /// The title row's controls: the filter box, the channel dropdown, clear and lock.
    pub(crate) fn render_output_actions(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme();
        let (label, is_log) = {
            let hub = self.output_hub.lock().unwrap();
            shown_id(self.output.active.as_ref(), &hub)
                .and_then(|a| hub.info(&a))
                .map(|i| (i.label.clone(), i.kind == ChannelKind::Log))
                .unwrap_or_default()
        };
        let dropdown_fg = color(t, "dropdown.foreground");
        vec![
            div()
                .debug_selector(|| "output-filter".into())
                .flex_none()
                .w(px(l::OUTPUT_FILTER_WIDTH))
                .h(px(l::TOOLBAR_BUTTON))
                .mr(px(4.))
                .px(px(4.))
                .border_1()
                .border_color(color(t, "input.border"))
                .bg(color(t, "input.background"))
                .child(self.output.input.clone())
                .into_any_element(),
            div()
                .id("output-channel-select")
                .debug_selector(|| "output-channel-select".into())
                .flex_none()
                .h(px(l::TOOLBAR_BUTTON))
                .px(px(6.))
                .mr(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .border_1()
                .border_color(color(t, "dropdown.border"))
                .bg(color(t, "dropdown.background"))
                .text_color(dropdown_fg)
                .child(label)
                .child(icon(Icon::ChevronDown, px(14.), dropdown_fg))
                .on_click(cx.listener(|wb, _, window, cx| wb.show_output_channels(window, cx)))
                .into_any_element(),
            div()
                .id("output-filter-menu")
                .debug_selector(|| "output-filter-menu".into())
                .when(!is_log, |d| d.hidden())
                .relative()
                .flex_none()
                .size(px(l::TOOLBAR_BUTTON))
                .mr(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon(Icon::Filter, px(16.), color(t, "icon.foreground")))
                .child(self.track_bounds("output-filter-menu", 0))
                .on_click(cx.listener(|wb, ev: &gpui::ClickEvent, window, cx| {
                    let anchor = wb.button_anchor("output-filter-menu", 0, ev.position());
                    wb.show_output_filter_menu(anchor, window, cx)
                }))
                .into_any_element(),
            crate::panel::panel_action("output-clear", Icon::ClearAll, Some(CLEAR_OUTPUT), cx)
                .into_any_element(),
            crate::panel::panel_action(
                "output-lock",
                if self.output.scroll_lock {
                    Icon::Lock
                } else {
                    Icon::Unlock
                },
                Some(TOGGLE_AUTO_SCROLL),
                cx,
            )
            .into_any_element(),
        ]
    }

    /// The filter dropdown: the log level toggles.
    pub(crate) fn show_output_filter_menu(
        &mut self,
        anchor: nv_widgets::context_menu::Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut keys = self.overflow_keys();
        self.write_output_context(&mut keys);
        self.show_context_menu(
            MenuRequest {
                menu: OUTPUT_FILTER_MENU,
                keys,
                args: nv_command::Args::none(),
                anchor,
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Panel,
            },
            window,
            cx,
        );
    }

    /// `workbench.action.openActiveLogOutputFile`: a read-only document of the channel as it is
    /// now (VS Code opens the channel's live `output:` resource; this is a snapshot, opened
    /// afresh each time).
    fn open_active_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, text) = {
            let hub = self.output_hub.lock().unwrap();
            let Some(id) = shown_id(self.output.active.as_ref(), &hub) else {
                return;
            };
            let Some(channel) = hub.get(&id) else { return };
            let name = hub.info(&id).map_or(id.0.clone(), |i| i.label.clone());
            let mut text = String::with_capacity(channel.byte_len());
            for line in channel.lines() {
                text.push_str(&line.text);
                text.push('\n');
            }
            (name, text)
        };
        if let Some(old) = self
            .documents
            .iter()
            .find(|d| d.virtual_name.as_deref() == Some(name.as_str()))
            .map(|d| d.id)
        {
            self.forget_document(old);
        }
        self.open_virtual_document(&name, text, nv_editor::PLAIN_TEXT.id, window, cx);
    }
}

pub fn register_output_commands(reg: &mut Registry<AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    // `qe.View`: the palette says "View: Clear Output".
    register_on_workbench(
        reg,
        CLEAR_OUTPUT,
        "Clear Output",
        Some("View"),
        |wb, _, cx| wb.clear_output(cx),
    );
    let mut add = |id: &'static str, title: &'static str, f: Run| {
        register_on_workbench(reg, id, title, Some("Output"), f);
    };
    add(TOGGLE_AUTO_SCROLL, "Toggle Auto Scrolling", |wb, _, cx| {
        let lock = !wb.output.scroll_lock;
        wb.set_output_scroll_lock(lock, cx);
    });
    add(OPEN_ACTIVE, "Open Output in Editor", |wb, window, cx| {
        wb.open_active_output(window, cx)
    });
    add(
        SHOW_CHANNELS,
        "Show Output Channels...",
        |wb, window, cx| wb.show_output_channels(window, cx),
    );
    add(SWITCH_OUTPUT, "Switch Output", |wb, window, cx| {
        wb.show_output_channels(window, cx)
    });
    add(CLEAR_FILTER_TEXT, strings::CLEAR_FILTER, |wb, _, cx| {
        wb.set_output_filter("", cx)
    });
    for (id, title, level) in LEVEL_TOGGLES {
        register_on_workbench(reg, id, title, Some("Output"), move |wb, _, cx| {
            wb.output.levels.toggle(level);
            cx.notify();
        });
    }
}
