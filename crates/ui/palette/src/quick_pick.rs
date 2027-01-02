//! VS Code's quick input list (`.quick-input-widget`): a filter box over rows with an icon,
//! a label and description with match highlights, a keybinding, and group separators. The
//! owner supplies (and re-filters) the items on every query change; the widget draws them,
//! moves the active row and reports what happened.
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, HighlightStyle, Hsla, KeyDownEvent, ListAlignment, ListState, Modifiers, Render,
    ScrollStrategy, SharedString, StyledText, Subscription, UniformListScrollHandle, Window, div,
    hsla, point, prelude::*, px, relative, uniform_list,
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use std::{ops::Range, rc::Rc};

/// `.quick-input-list{line-height:22px}`.
pub const QUICK_INPUT_ROW_HEIGHT: f32 = 22.;
/// A row with a detail line (`QuickInputList`'s delegate: `saneDetail ? 44 : 22`).
pub const QUICK_INPUT_DETAIL_ROW_HEIGHT: f32 = 44.;
/// `.codicon{font:16px/1 codicon}` in a detail line.
const DETAIL_ICON_SIZE: f32 = 16.;
/// `QuickInputController.MAX_WIDTH`; the width is `min(62% of the window, 600)`.
const MAX_WIDTH: f32 = 600.;
/// `.quick-input-header{padding:6px 6px 4px}`.
const HEADER_PADDING: (f32, f32) = (6., 4.);
/// `.quick-input-list .monaco-scrollable-element{padding:0 6px}`.
const LIST_PADDING_X: f32 = 6.;
/// `.quick-input-list .monaco-list{padding-bottom:7px}`.
const LIST_PADDING_BOTTOM: f32 = 7.;
/// Modern `.quick-input-list-entry{padding:0 spacing.size40}`.
const ENTRY_PADDING_X: f32 = 4.;
/// `.quick-input-list-rows{margin-left:5px}`.
const LABEL_MARGIN: f32 = 5.;
/// `.quick-input-list .monaco-list-row{border-radius:3px}`.
const ROW_RADIUS: f32 = 3.;
/// Icon slot: 16px wide plus `padding-right: 6px`.
const ICON_WIDTH: f32 = 16.;
const ICON_GAP: f32 = 6.;
/// Modern `.quick-input-list-separator{margin-left:spacing.size40}`, `bodyFontSize.xSmall`.
const GROUP_MARGIN: f32 = 4.;
const GROUP_FONT: f32 = 11.;
/// Modern `.quick-input-widget{border-radius:cornerRadius.large}` and the filter box's
/// `cornerRadius.medium`.
const RADIUS: f32 = 8.;
const INPUT_RADIUS: f32 = 6.;
/// `.monaco-keybinding>.monaco-keybinding-key{font-size:11px;padding:3px 5px;margin:0 2px;
/// min-width:12px;border-radius:3px}` in a `line-height:10px` row; chords 6px apart.
const KEY_FONT: f32 = 11.;
const KEY_LINE: f32 = 10.;
const KEY_PADDING: (f32, f32) = (5., 3.);
const KEY_MARGIN: f32 = 2.;
const KEY_MIN_WIDTH: f32 = 12.;
const KEY_RADIUS: f32 = 3.;
const CHORD_GAP: f32 = 6.;
/// A row button: a 16px codicon in a 18px square (`.quick-input-list .actions-container`).
const BUTTON_SIZE: f32 = 18.;
/// `.quick-input-titlebar` with a button: 22px.
const TITLE_BAR_HEIGHT: f32 = 22.;

/// The widget's left (outer) edge and CSS width, VS Code `updateLayout`: `width = min(62%
/// of the window, 600)` and `left = round(50% of the window - width / 2)`. The width is the
/// content box: the 1px border adds to it.
pub fn widget_frame(window_width: f32) -> (f32, f32) {
    let width = (window_width * 0.62).min(MAX_WIDTH);
    ((window_width * 0.5 - width / 2.).round(), width)
}

/// The list's max height: `QuickInputList.layout(height * .4)` sets
/// `maxHeight = floor(h / 44) * 44 + 6`.
pub fn list_max_height(window_height: f32) -> f32 {
    ((window_height * 0.4) / 44.).floor() * 44. + 6.
}

/// A macOS keybinding label (`⇧⌘P`, chords space-separated) as key caps: VS Code's
/// `KeybindingLabel` draws each modifier (⌃⇧⌥⌘) and the key in its own cap.
pub fn keycaps(label: &str) -> Vec<Vec<String>> {
    label
        .split(' ')
        .filter(|c| !c.is_empty())
        .map(|chord| {
            let mut caps = Vec::new();
            let mut rest = chord;
            while let Some(c) = rest.chars().next().filter(|c| "⌃⇧⌥⌘".contains(*c)) {
                caps.push(c.to_string());
                rest = &rest[c.len_utf8()..];
            }
            if !rest.is_empty() {
                caps.push(rest.to_string());
            }
            caps
        })
        .collect()
}

/// `keybindingLabel.*`: the key caps.
#[derive(Clone, Copy, Debug)]
pub struct KeybindingLabelStyle {
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    pub bottom_border: Hsla,
    /// `widget.shadow` in the high contrast kinds: the border of a cap in a hovered or focused
    /// row. `None` in the light and dark kinds, where it is the row's text colour at 30%.
    pub row_border_hc: Option<Hsla>,
}

/// How one key cap is painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeycapPaint {
    /// `None`: no fill.
    pub background: Option<Hsla>,
    pub border: Hsla,
    pub bottom_border: Hsla,
    /// `None`: the row's text colour.
    pub foreground: Option<Hsla>,
}

/// The caps of a row (`.monaco-keybinding-key`): the label's colours, or, in a hovered or
/// focused row (`row_fg` is its text colour), no fill and the row border.
pub fn keycap_paint(st: &KeybindingLabelStyle, row_fg: Hsla, in_active_row: bool) -> KeycapPaint {
    if !in_active_row {
        return KeycapPaint {
            background: Some(st.background),
            border: st.border,
            bottom_border: st.bottom_border,
            foreground: Some(st.foreground),
        };
    }
    // `color-mix(in srgb, currentColor 30%, transparent)`.
    let border = st.row_border_hc.unwrap_or(Hsla {
        a: row_fg.a * 0.3,
        ..row_fg
    });
    KeycapPaint {
        background: None,
        border,
        bottom_border: border,
        foreground: None,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct QuickPickStyle {
    /// `quickInput.background` / `.foreground`, `widget.border`.
    pub background: Hsla,
    pub border: Hsla,
    pub foreground: Hsla,
    pub description: Hsla,
    /// `quickInputList.focusBackground` / `.focusForeground` / `.focusHighlightForeground` /
    /// `.focusIconForeground` (the icon colour falls back to `focusForeground` when unset).
    pub focus_background: Hsla,
    pub focus_foreground: Hsla,
    pub focus_highlight: Hsla,
    pub focus_icon_foreground: Hsla,
    /// `contrastActiveBorder`: the focused row's outline, in the high contrast themes.
    pub focus_outline: Option<Hsla>,
    /// `list.hoverBackground` / `.hoverForeground`.
    pub hover_background: Hsla,
    pub hover_foreground: Hsla,
    /// `list.highlightForeground`: matched characters.
    pub highlight: Hsla,
    /// `pickerGroup.border` / `.foreground`: the line above a group and its label.
    pub separator_border: Hsla,
    pub separator_foreground: Hsla,
    pub keybinding: KeybindingLabelStyle,
    pub input_border: Hsla,
    pub input: TextInputStyle,
}

impl QuickPickStyle {
    /// The row icon's colour: on a focused row `quickInputList.focusIconForeground` (VS Code
    /// 1.151.1's `.quick-input-list-icon` rule) unless the glyph keeps its own, else the
    /// glyph's own or the row's text colour.
    pub fn icon_color(&self, focused: bool, glyph: &Glyph) -> Hsla {
        if focused && !glyph.keeps_color {
            return self.focus_icon_foreground;
        }
        glyph.color.unwrap_or(if focused {
            self.focus_foreground
        } else {
            self.foreground
        })
    }

    /// The row description's text colour: a focused row inherits its text colour in VS Code
    /// (`.label-description` has no colour of its own).
    pub fn description_color(&self, focused: bool) -> Hsla {
        if focused {
            self.focus_foreground
        } else {
            self.description
        }
    }

    /// `.label-description` is 0.7 normally and `opacity: 1` on a focused row (VS Code 1.151.1).
    pub fn description_opacity(&self, focused: bool) -> f32 {
        if focused { 1.0 } else { 0.7 }
    }
}

/// An icon drawn from a font: a file icon theme glyph or a codicon.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub font_family: SharedString,
    pub character: char,
    /// Font size in points.
    pub size: f32,
    /// `None` uses the row's text color.
    pub color: Option<Hsla>,
    /// Keeps `color` on the focused row: a file icon and a `$(symbol)` in the label are not a
    /// `.quick-input-list-icon`, which alone takes `quickInputList.focusIconForeground`.
    pub keeps_color: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuickPickItem {
    pub label: String,
    /// Byte ranges of `label` to highlight (bold, `list.highlightForeground`).
    pub label_highlights: Vec<Range<usize>>,
    pub description: Option<String>,
    pub description_highlights: Vec<Range<usize>>,
    /// A description with inline codicons (`$(name)`), drawn in place of `description`,
    /// which keeps its text.
    pub description_parts: Option<Vec<DetailPart>>,
    pub icon: Option<Glyph>,
    pub keybinding: Option<String>,
    /// Starts a group: its label shows on the right and, except on the first row, a border
    /// line above (VS Code's `QuickPickSeparator`).
    pub separator: Option<String>,
    /// Italic label (a preview-only entry, e.g. a dirty editor).
    pub italic: bool,
    /// Struck-through label (a deprecated symbol).
    pub strikethrough: bool,
    /// A second line under the label (VS Code's `detail`, `.quick-input-list-label-meta`).
    pub detail: Option<Vec<DetailPart>>,
    /// A button at the row's right edge (`IQuickPickItemButton`): a click on it reports
    /// [`QuickPickEvent::ItemButton`] and does not accept the row.
    pub button: Option<ItemButton>,
    /// Whether it is ticked, in a pick of several ([`QuickPick::set_many`]).
    pub checked: bool,
}

/// A row's button, drawn from a codicon, always visible.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemButton {
    pub glyph: Glyph,
    pub tooltip: String,
}

/// A run of a detail line: text, or an inline codicon (`$(name)`).
#[derive(Clone, Debug, PartialEq)]
pub enum DetailPart {
    Text(String),
    Glyph(Glyph),
}

fn row_height(item: &QuickPickItem) -> f32 {
    if item.detail.is_some() {
        QUICK_INPUT_DETAIL_ROW_HEIGHT
    } else {
        QUICK_INPUT_ROW_HEIGHT
    }
}

impl QuickPickItem {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// The row's accessible name: the label, then the keybinding (the bundle's `"{0}, {1}"`).
    pub fn aria_label(&self) -> String {
        match &self.keybinding {
            Some(k) => format!("{}, {k}", self.label),
            None => self.label.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickPickEvent {
    /// The filter text changed; the owner re-computes the items.
    QueryChanged(String),
    /// The active (focused) row changed (the theme picker previews on this).
    ActiveChanged(Option<usize>),
    /// Enter or a click on row `usize`.
    Accepted(usize),
    /// Row `usize` was clicked in a pick of several ([`QuickPick::set_many`]).
    Toggled(usize),
    /// Enter in a pick of several: the ticked rows are it.
    AcceptedMany,
    /// Enter in an input box ([`QuickPick::set_input_box`]): the text typed.
    Submitted(String),
    /// The button of row `usize` was clicked.
    ItemButton(usize),
    /// Button `usize` in the widget's title bar was clicked ([`QuickPick::set_title`]).
    TitleButton(usize),
    /// Focus left the widget (VS Code's quick input closes on focus loss). The widget never
    /// closes itself.
    Dismissed,
}

/// The modifier whose release accepts the active row (`quickNavigate`: the picker was opened
/// by a chord such as Ctrl+Tab, and lifting the keys picks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseKey {
    Control,
    Alt,
    Command,
    Shift,
}

impl ReleaseKey {
    fn held(self, m: &Modifiers) -> bool {
        match self {
            ReleaseKey::Control => m.control,
            ReleaseKey::Alt => m.alt,
            ReleaseKey::Command => m.platform,
            ReleaseKey::Shift => m.shift,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickNavigate {
    pub release_modifier: ReleaseKey,
}

/// Builds the hover tooltip for a row button from its tooltip text.
pub type TooltipBuilder = Rc<dyn Fn(&str, &mut App) -> AnyView>;

pub struct QuickPick {
    input: Entity<TextInput>,
    /// While `Some`, releasing the key accepts the active row, once.
    quick_navigate: Option<QuickNavigate>,
    /// The modifiers at the last [`QuickPick::modifiers_changed`] (at first: the chord's
    /// own key is down).
    held: Modifiers,
    /// Builds the tooltip of a row's button.
    tooltip: Option<TooltipBuilder>,
    items: Vec<QuickPickItem>,
    active: Option<usize>,
    style: QuickPickStyle,
    scroll: UniformListScrollHandle,
    /// The rows when any has a detail line, so they have two heights.
    list: ListState,
    /// A line under the input (VS Code's `quick-input-message`), e.g. a validation message.
    message: Option<String>,
    /// The title bar above the input, there with a title or a button (`IQuickPick.buttons`).
    title: Option<String>,
    title_buttons: Vec<ItemButton>,
    /// Several rows can be ticked; this is the tick.
    many: Option<Glyph>,
    /// Rows that fit in the list at the last layout (Page Up / Page Down move by this).
    page: usize,
    /// An input box (VS Code's `showInputBox`): no rows, Enter submits the text.
    input_box: bool,
    _subs: [Subscription; 2],
}

impl EventEmitter<QuickPickEvent> for QuickPick {}

impl QuickPick {
    pub fn new(
        placeholder: impl Into<SharedString>,
        style: QuickPickStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input_style = style.input;
        input_style.background = gpui::transparent_black();
        let input = cx.new(|cx| TextInput::new(placeholder, input_style, cx));
        let changed = cx.subscribe(&input, |this: &mut Self, input, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                let q = input.read(cx).text().to_string();
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.emit(QuickPickEvent::QueryChanged(q));
            }
        });
        let blurred = cx.on_focus_out(&input.focus_handle(cx), window, |_, _, _, cx| {
            cx.emit(QuickPickEvent::Dismissed)
        });
        window.focus(&input.focus_handle(cx), cx);
        Self {
            input,
            quick_navigate: None,
            held: Modifiers::default(),
            tooltip: None,
            items: Vec::new(),
            active: None,
            style,
            scroll: UniformListScrollHandle::new(),
            list: ListState::new(0, ListAlignment::Top, px(0.)),
            message: None,
            title: None,
            title_buttons: Vec::new(),
            many: None,
            page: 1,
            input_box: false,
            _subs: [changed, blurred],
        }
    }

    pub fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    /// Replace the filter text (emits [`QuickPickEvent::QueryChanged`]).
    pub fn set_query(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.input.update(cx, |i, cx| i.set_text(text, cx));
    }

    /// Select the query's text from byte `start` (VS Code `valueSelection`).
    pub fn select_query_from(&mut self, start: usize, cx: &mut Context<Self>) {
        let end = self.input.read(cx).text().len();
        self.input
            .update(cx, |i, cx| i.select_range(start.min(end)..end, cx));
    }

    pub fn select_query(&mut self, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.select_all(cx));
    }

    /// Shown while the filter is empty.
    pub fn placeholder(&self, cx: &App) -> SharedString {
        self.input.read(cx).placeholder().clone()
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.input.update(cx, |i, cx| i.set_placeholder(text, cx));
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// A button in a title bar above the input, or none (no title bar). A click reports
    /// [`QuickPickEvent::TitleButton`].
    pub fn set_title_button(&mut self, button: Option<ItemButton>, cx: &mut Context<Self>) {
        self.title_buttons = button.into_iter().collect();
        cx.notify();
    }

    pub fn title_button(&self) -> Option<&ItemButton> {
        self.title_buttons.first()
    }

    /// The title bar: a title, and buttons that report [`QuickPickEvent::TitleButton`].
    pub fn set_title(
        &mut self,
        title: Option<String>,
        buttons: Vec<ItemButton>,
        cx: &mut Context<Self>,
    ) {
        self.title = title;
        self.title_buttons = buttons;
        cx.notify();
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Lets several rows be ticked: a click on a row reports [`QuickPickEvent::Toggled`], and
    /// Enter [`QuickPickEvent::AcceptedMany`]. `None` picks a single row again.
    pub fn set_many(&mut self, tick: Option<Glyph>, cx: &mut Context<Self>) {
        self.many = tick;
        cx.notify();
    }

    /// Makes the input a password's.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_masked(masked, cx));
    }

    pub fn set_message(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        self.message = message;
        cx.notify();
    }

    pub fn items(&self) -> &[QuickPickItem] {
        &self.items
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// New rows with `active` focused (clamped; `None` for no focused row).
    pub fn set_items(
        &mut self,
        items: Vec<QuickPickItem>,
        active: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.items = items;
        self.list.reset(self.items.len());
        let active = active
            .filter(|_| !self.items.is_empty())
            .map(|a| a.min(self.items.len() - 1));
        self.set_active(active, cx);
        cx.notify();
    }

    pub fn set_active(&mut self, active: Option<usize>, cx: &mut Context<Self>) {
        if let Some(a) = active {
            self.scroll.scroll_to_item(a, ScrollStrategy::Nearest);
            self.list.scroll_to_reveal_item(a);
        }
        if self.active != active {
            self.active = active;
            cx.emit(QuickPickEvent::ActiveChanged(active));
        }
        cx.notify();
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n > 0 {
            self.set_active(Some(self.active.map_or(0, |a| (a + 1) % n)), cx);
        }
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n > 0 {
            self.set_active(Some(self.active.map_or(n - 1, |a| (a + n - 1) % n)), cx);
        }
    }

    /// Opened by a chord: releasing `q.release_modifier` accepts the active row (VS Code's
    /// `registerQuickNavigation`). `None` ends it.
    pub fn set_quick_navigate(&mut self, q: Option<QuickNavigate>) {
        self.held = Modifiers::default();
        if let Some(q) = &q {
            match q.release_modifier {
                ReleaseKey::Control => self.held.control = true,
                ReleaseKey::Alt => self.held.alt = true,
                ReleaseKey::Command => self.held.platform = true,
                ReleaseKey::Shift => self.held.shift = true,
            }
        }
        self.quick_navigate = q;
    }

    pub fn quick_navigate(&self) -> Option<&QuickNavigate> {
        self.quick_navigate.as_ref()
    }

    /// The host forwards every modifier change here. A release of the quick-navigate key
    /// (`Shift` only when no other modifier is down) accepts the active row and ends the
    /// quick navigation, so a second release does nothing.
    pub fn modifiers_changed(&mut self, m: &Modifiers, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.held, *m);
        let Some(q) = &self.quick_navigate else {
            return;
        };
        let key = q.release_modifier;
        let released = key.held(&before) && !key.held(m);
        let alone = key != ReleaseKey::Shift || !(m.control || m.alt || m.platform);
        if released && alone {
            self.quick_navigate = None;
            self.accept(cx);
        }
    }

    /// The last row becomes the active one (Ctrl+Shift+Tab: the least recently used).
    pub fn activate_last(&mut self, cx: &mut Context<Self>) {
        if let Some(last) = self.items.len().checked_sub(1) {
            self.set_active(Some(last), cx);
        }
    }

    /// How a row button's tooltip is drawn.
    pub fn set_tooltip(&mut self, build: TooltipBuilder) {
        self.tooltip = Some(build);
    }

    /// Make this an input box: Enter emits [`QuickPickEvent::Submitted`].
    pub fn set_input_box(&mut self, input_box: bool, cx: &mut Context<Self>) {
        self.input_box = input_box;
        cx.notify();
    }

    /// Emit [`QuickPickEvent::Accepted`] for the active row (nothing without one), or in an
    /// input box [`QuickPickEvent::Submitted`] with the text.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if self.input_box {
            let text = self.query(cx);
            cx.emit(QuickPickEvent::Submitted(text));
        } else if self.many.is_some() {
            cx.emit(QuickPickEvent::AcceptedMany);
        } else if let Some(a) = self.active {
            cx.emit(QuickPickEvent::Accepted(a));
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    pub fn scroll_handle(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    /// Enter, Up and Down belong to the quick input widget in VS Code (the default keymap
    /// has no binding for them there); `TextInput` lets them bubble up to here.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        // `quickInputList`: Ctrl+Space ticks the active row.
        if m.control && ev.keystroke.key == "space" && self.many.is_some() {
            if let Some(row) = self.active {
                cx.emit(QuickPickEvent::Toggled(row));
            }
            cx.stop_propagation();
            return;
        }
        if m.control || m.alt || m.platform || m.function || m.shift {
            return;
        }
        match ev.keystroke.key.as_str() {
            "enter" => self.accept(cx),
            "down" => self.select_next(cx),
            "up" => self.select_previous(cx),
            "pagedown" => {
                let n = self.items.len();
                if n > 0 {
                    let a = self.active.unwrap_or(0);
                    self.set_active(Some((a + self.page.max(2) - 1).min(n - 1)), cx);
                }
            }
            "pageup" => {
                if !self.items.is_empty() {
                    let a = self.active.unwrap_or(0);
                    self.set_active(Some(a.saturating_sub(self.page.max(2) - 1)), cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn highlighted(text: &str, ranges: &[Range<usize>], color: Hsla) -> StyledText {
    let highlights = ranges
        .iter()
        .filter(|r| r.start < r.end && r.end <= text.len())
        .filter(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
        .map(|r| {
            (
                r.clone(),
                HighlightStyle {
                    color: Some(color),
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(text.to_string()).with_highlights(highlights)
}

impl QuickPick {
    /// `.quick-input-titlebar`: the title in the middle, the buttons at the right, 22px tall.
    fn render_title_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let st = self.style;
        let buttons = self
            .title_buttons
            .iter()
            .cloned()
            .enumerate()
            .map(|(n, b)| {
                let tip = self.tooltip.clone();
                let (text, g) = (b.tooltip, b.glyph);
                div()
                    .id(("quick-pick-title-button", n))
                    .when(n == 0, |d| {
                        d.debug_selector(|| "palette-title-button".to_string())
                    })
                    .flex_none()
                    .size(px(BUTTON_SIZE))
                    .rounded(px(ROW_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(g.font_family)
                    .text_size(px(g.size))
                    .text_color(g.color.unwrap_or(st.foreground))
                    .hover(move |s| s.bg(st.hover_background))
                    .child(g.character.to_string())
                    .when_some(tip, move |d, tip| d.tooltip(move |_, cx| tip(&text, cx)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(QuickPickEvent::TitleButton(n));
                        cx.stop_propagation();
                    }))
            });
        div()
            .debug_selector(|| "palette-titlebar".to_string())
            .relative()
            .flex()
            .justify_end()
            .items_center()
            .h(px(TITLE_BAR_HEIGHT))
            .px(px(HEADER_PADDING.0))
            .pt(px(4.))
            .children(self.title.clone().map(|t| {
                div()
                    .absolute()
                    .inset_0()
                    .pt(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(t)
            }))
            .children(buttons)
            .into_any_element()
    }

    fn render_row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let st = self.style;
        let item = &self.items[row];
        let focused = self.active == Some(row);
        let fg = if focused {
            st.focus_foreground
        } else {
            st.foreground
        };
        let hl = if focused {
            st.focus_highlight
        } else {
            st.highlight
        };
        // The row's hover group is named once per row index; the test selectors are built only
        // when a test asks for them.
        let hover_group = row_group(row);
        let label_row = div()
            .h(px(QUICK_INPUT_ROW_HEIGHT))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .children(self.many.clone().map(|tick| {
                div()
                    .debug_selector(move || format!("palette-row-{row}-tick"))
                    .flex_none()
                    .size(px(ICON_WIDTH))
                    .mr(px(ICON_GAP))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(fg.opacity(0.45))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(tick.font_family)
                    .text_size(px(tick.size))
                    .when(item.checked, |d| d.child(tick.character.to_string()))
            }))
            .children(item.icon.clone().map(|g| {
                let icon_color = st.icon_color(focused, &g);
                div()
                    .flex_none()
                    .w(px(ICON_WIDTH))
                    .mr(px(ICON_GAP))
                    .flex()
                    .justify_center()
                    .font_family(g.font_family)
                    .text_size(px(g.size))
                    .text_color(icon_color)
                    .child(g.character.to_string())
            }))
            .child(
                div()
                    .flex_none()
                    .when(item.italic, |d| d.italic())
                    .when(item.strikethrough, |d| d.line_through())
                    .child(highlighted(&item.label, &item.label_highlights, hl)),
            )
            .children(item.description.as_ref().map(|d| {
                // `.label-description{opacity:.7;margin-left:.5em;font-size:.9em}`.
                let description = div()
                    .ml(px(13. * 0.5))
                    .text_size(px(13. * 0.9))
                    .text_color(st.description_color(focused))
                    .opacity(st.description_opacity(focused));
                match &item.description_parts {
                    Some(parts) => {
                        description
                            .flex()
                            .items_center()
                            .children(parts.iter().enumerate().map(|(i, part)| {
                                match part {
                                    DetailPart::Text(t) => div().flex_none().child(t.clone()),
                                    // A codicon is `16px/1`, as on the detail line.
                                    DetailPart::Glyph(g) => div()
                                        .debug_selector(move || {
                                            format!("palette-row-{row}-description-glyph-{i}")
                                        })
                                        .flex_none()
                                        .font_family(g.font_family.clone())
                                        .text_size(px(g.size.max(DETAIL_ICON_SIZE)))
                                        .line_height(px(DETAIL_ICON_SIZE))
                                        .text_color(
                                            g.color.unwrap_or(st.description_color(focused)),
                                        )
                                        .child(g.character.to_string()),
                                }
                            }))
                    }
                    None => description.child(highlighted(d, &item.description_highlights, hl)),
                }
            }))
            .child(div().flex_1())
            .children(item.button.clone().map(|b| {
                let tip = self.tooltip.clone();
                let text = b.tooltip.clone();
                let g = b.glyph;
                div()
                    .id(("quick-pick-button", row))
                    .debug_selector(move || format!("palette-row-{row}-button"))
                    .flex_none()
                    .size(px(BUTTON_SIZE))
                    .mr(px(2.))
                    .rounded(px(ROW_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(g.font_family)
                    .text_size(px(g.size))
                    .text_color(g.color.unwrap_or(fg))
                    .hover(move |s| s.bg(st.hover_background))
                    .child(g.character.to_string())
                    .when_some(tip, move |d, tip| d.tooltip(move |_, cx| tip(&text, cx)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(QuickPickEvent::ItemButton(row));
                        cx.stop_propagation();
                    }))
            }))
            .children(item.keybinding.as_deref().map(|kb| {
                render_keycaps(
                    row,
                    kb,
                    st.keybinding,
                    focused.then_some(fg),
                    (!focused).then(|| (hover_group.clone(), st.hover_foreground)),
                )
            }));
        // `.quick-input-list-label-meta{opacity:.7;line-height:normal}`, opaque when focused;
        // its codicons are `16px/1`.
        let detail = item.detail.as_ref().map(|parts| {
            div()
                .debug_selector(move || format!("palette-row-{row}-detail"))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .line_height(relative(1.2))
                .when(!focused, |d| d.opacity(0.7))
                .children(parts.iter().map(|part| {
                    match part {
                        DetailPart::Text(t) => div().flex_none().child(t.clone()),
                        DetailPart::Glyph(g) => div()
                            .flex_none()
                            .font_family(g.font_family.clone())
                            .text_size(px(g.size.max(DETAIL_ICON_SIZE)))
                            .line_height(px(DETAIL_ICON_SIZE))
                            .text_color(g.color.unwrap_or(fg))
                            .child(g.character.to_string()),
                    }
                }))
        });
        // `.quick-input-list-entry.quick-input-list-separator-border`: a line above every
        // group but the first row's. `.quick-input-list-rows` stacks the label row and the
        // detail; the group label sits beside the label row.
        let entry = div()
            .size_full()
            .px(px(ENTRY_PADDING_X))
            .flex()
            .items_start()
            .when(item.separator.is_some() && row > 0, |d| {
                d.border_t_1().border_color(st.separator_border)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(px(LABEL_MARGIN))
                    .flex()
                    .flex_col()
                    .child(label_row)
                    .children(detail),
            )
            .children(item.separator.clone().map(|g| {
                div()
                    .debug_selector(move || format!("palette-row-{row}-group"))
                    .flex_none()
                    .h(px(QUICK_INPUT_ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .ml(px(GROUP_MARGIN))
                    .text_size(px(GROUP_FONT))
                    .text_color(if focused { fg } else { st.separator_foreground })
                    .child(g)
            }));
        div()
            .id(row)
            .group(hover_group)
            .debug_selector(move || format!("palette-row-{row}"))
            .h(px(row_height(item)))
            .rounded(px(ROW_RADIUS))
            .overflow_hidden()
            .text_color(fg)
            .when(focused, |d| d.bg(st.focus_background))
            .when(!focused, |d| {
                d.hover(move |s| s.bg(st.hover_background).text_color(st.hover_foreground))
            })
            .child(entry)
            // `outline: 1px solid; outline-offset: -1px`.
            .when_some(st.focus_outline.filter(|_| focused), |d, c| {
                d.relative().child(
                    div()
                        .debug_selector(move || format!("palette-row-{row}-outline"))
                        .absolute()
                        .inset_0()
                        .rounded(px(ROW_RADIUS))
                        .border_1()
                        .border_color(c),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_active(Some(row), cx);
                if this.many.is_some() {
                    cx.emit(QuickPickEvent::Toggled(row));
                } else {
                    this.accept(cx);
                }
            }))
            .into_any_element()
    }
}

/// VS Code `KeybindingLabel`: one cap per modifier and key. In the focused row (`focused`
/// holds its text colour) and in a hovered one (`:hover` through `hover_group`, whose text is
/// `hover_fg`) the caps have no fill and the row border (`.quick-input-list
/// .monaco-list-row:hover .monaco-keybinding-key` and its `.focused` twin).
fn render_keycaps(
    row: usize,
    label: &str,
    st: KeybindingLabelStyle,
    focused: Option<Hsla>,
    hover: Option<(SharedString, Hsla)>,
) -> AnyElement {
    keycap_row(label, st, focused, hover)
        .debug_selector(move || format!("palette-row-{row}-keys"))
        .into_any_element()
}

/// A keybinding label (`KeybindingLabel`: one cap per modifier and key) for a list or a page
/// outside the quick input, in the plain `keybindingLabel.*` colours.
pub fn keybinding_label(label: &str, st: KeybindingLabelStyle) -> gpui::Div {
    keycap_row(label, st, None, None)
}

fn keycap_row(
    label: &str,
    st: KeybindingLabelStyle,
    focused: Option<Hsla>,
    hover: Option<(SharedString, Hsla)>,
) -> gpui::Div {
    let chords = keycaps(label);
    let count: usize = chords.iter().map(Vec::len).sum();
    let mut n = 0;
    let caps = chords.into_iter().enumerate().flat_map(|(ci, chord)| {
        let caps: Vec<AnyElement> = chord
            .into_iter()
            .map(|cap| {
                let (first, last) = (n == 0, n + 1 == count);
                n += 1;
                let paint = match focused {
                    Some(fg) => keycap_paint(&st, fg, true),
                    None => keycap_paint(&st, st.foreground, false),
                };
                let hovered = hover
                    .as_ref()
                    .map(|(group, fg)| (group.clone(), keycap_paint(&st, *fg, true)));
                keycap(cap, paint, hovered)
                    .when(!first, |d| d.ml(px(KEY_MARGIN)))
                    .when(!last, |d| d.mr(px(KEY_MARGIN)))
                    .into_any_element()
            })
            .collect();
        let gap = (ci > 0).then(|| div().w(px(CHORD_GAP)).into_any_element());
        gap.into_iter().chain(caps)
    });
    div()
        .flex_none()
        .flex()
        .items_center()
        .children(caps.collect::<Vec<_>>())
}

/// One cap; `hovered` is the paint while the group (the row) is hovered.
fn keycap(
    text: String,
    paint: KeycapPaint,
    hovered: Option<(SharedString, KeycapPaint)>,
) -> gpui::Div {
    // gpui borders have one colour: the top/left/right border is the cap's, and an overlay
    // draws the bottom border in `keybindingLabel.bottomBorder`.
    let (group, over) = match hovered {
        Some((g, p)) => (Some(g), Some(p)),
        None => (None, None),
    };
    let bottom_group = group.clone();
    div()
        .relative()
        .min_w(px(KEY_MIN_WIDTH + 2. * KEY_PADDING.0 + 2.))
        .px(px(KEY_PADDING.0))
        .pt(px(KEY_PADDING.1))
        .pb(px(KEY_PADDING.1 + 1.))
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_color(paint.border)
        .rounded(px(KEY_RADIUS))
        .when_some(paint.background, |d, bg| d.bg(bg))
        .when_some(group.zip(over), |d, (g, p)| {
            d.group_hover(g, move |s| {
                s.border_color(p.border)
                    .bg(p.background.unwrap_or(gpui::transparent_black()))
            })
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(KEY_FONT))
        .line_height(px(KEY_LINE))
        .when_some(paint.foreground, |d, fg| d.text_color(fg))
        .child(text)
        .child(
            div()
                .absolute()
                .top(px(-1.))
                .left(px(-1.))
                .right(px(-1.))
                .bottom_0()
                .rounded(px(KEY_RADIUS))
                .border_b_1()
                .border_color(paint.bottom_border)
                .when_some(bottom_group.zip(over), |d, (g, p)| {
                    d.group_hover(g, move |s| s.border_color(p.bottom_border))
                }),
        )
}

/// `--vscode-shadow-xl: 0 0 20px rgba(0, 0, 0, .15)` (`.quick-input-widget{box-shadow}`).
fn shadow_xl() -> BoxShadow {
    BoxShadow {
        color: hsla(0., 0., 0., 0.15),
        offset: point(px(0.), px(0.)),
        blur_radius: px(20.),
        spread_radius: px(0.),
        inset: false,
    }
}

impl Focusable for QuickPick {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for QuickPick {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.style;
        let viewport = window.viewport_size();
        let (_, width) = widget_frame(viewport.width.as_f32());
        let max_height = list_max_height(viewport.height.as_f32());
        let rows = self.items.len();
        let details = self.items.iter().any(|i| i.detail.is_some());
        let row = if details {
            QUICK_INPUT_DETAIL_ROW_HEIGHT
        } else {
            QUICK_INPUT_ROW_HEIGHT
        };
        self.page = (max_height / row).floor() as usize;
        let list_height = self
            .items
            .iter()
            .map(row_height)
            .sum::<f32>()
            .min(max_height);
        let render_row = |this: &mut Self, row: usize, _: &mut Window, cx: &mut Context<Self>| {
            this.render_row(row, cx)
        };
        // Rows of two heights need gpui's measuring `list`; one height keeps `uniform_list`.
        let list = if details {
            gpui::list(self.list.clone(), cx.processor(render_row))
                .h(px(list_height))
                .into_any_element()
        } else {
            uniform_list(
                "quick-pick-list",
                rows,
                cx.processor(
                    move |this: &mut Self,
                          range: std::ops::Range<usize>,
                          _window: &mut Window,
                          cx: &mut Context<Self>| {
                        range
                            .map(|row| this.render_row(row, cx))
                            .collect::<Vec<_>>()
                    },
                ),
            )
            .track_scroll(&self.scroll)
            .h(px(list_height))
            .into_any_element()
        };

        div()
            .id("command-palette")
            .debug_selector(|| "command-palette".into())
            .on_key_down(cx.listener(Self::on_key_down))
            // What is behind gets no mouse: an editor there would take the focus on the press,
            // which closes the widget before the click lands, and scroll with the wheel.
            .occlude()
            // Clicks inside must not move focus to a focusable ancestor (that would blur the
            // input and dismiss the widget before the click lands).
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            // `width` is CSS's content box; the 1px `widget.border` is outside it.
            .w(px(width + 2.))
            .bg(st.background)
            .text_color(st.foreground)
            .border_1()
            .border_color(st.border)
            .rounded(px(RADIUS))
            .overflow_hidden()
            .shadow(vec![shadow_xl()])
            .flex()
            .flex_col()
            .text_size(px(13.))
            .when(
                self.title.is_some() || !self.title_buttons.is_empty(),
                |d| d.child(self.render_title_bar(cx)),
            )
            .child(
                div()
                    .px(px(HEADER_PADDING.0))
                    .pt(px(HEADER_PADDING.0))
                    .pb(px(HEADER_PADDING.1))
                    .child(
                        div()
                            .debug_selector(|| "palette-input".to_string())
                            .rounded(px(INPUT_RADIUS))
                            .border_1()
                            .border_color(st.input_border)
                            .bg(st.input.background)
                            .child(self.input.clone()),
                    ),
            )
            .children(self.message.clone().map(|m| {
                div()
                    .px(px(HEADER_PADDING.0 + LABEL_MARGIN))
                    .py(px(5.))
                    .text_color(st.foreground)
                    .child(m)
            }))
            .when(rows > 0, |d| {
                d.child(
                    div()
                        .px(px(LIST_PADDING_X))
                        .pb(px(LIST_PADDING_BOTTOM))
                        .child(list),
                )
            })
    }
}

/// The hover group name of row `row`, kept so a render allocates none.
fn row_group(row: usize) -> SharedString {
    thread_local! {
        static NAMES: std::cell::RefCell<Vec<SharedString>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    NAMES.with(|names| {
        let mut names = names.borrow_mut();
        while names.len() <= row {
            let n = names.len();
            names.push(format!("palette-row-{n}-group").into());
        }
        names[row].clone()
    })
}
