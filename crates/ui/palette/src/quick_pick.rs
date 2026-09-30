//! VS Code's quick input list (`.quick-input-widget`): a filter box over rows with an icon,
//! a label and description with match highlights, a keybinding, and group separators. The
//! owner supplies (and re-filters) the items on every query change; the widget draws them,
//! moves the active row and reports what happened.
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla,
    KeyDownEvent, Render, ScrollStrategy, SharedString, StyledText, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use std::ops::Range;

/// `.quick-input-widget{width:600px}`.
pub const QUICK_INPUT_WIDTH: f32 = 600.;
/// `.quick-input-list{line-height:22px}`.
pub const QUICK_INPUT_ROW_HEIGHT: f32 = 22.;
/// `.quick-input-list .monaco-list{max-height:440px}`: 20 rows.
pub const QUICK_INPUT_MAX_ROWS: usize = 20;
/// `.quick-input-header{padding:6px 6px 4px}`, title bar `padding-top: 2px` (modern UI).
const HEADER_PADDING: [f32; 3] = [8., 6., 4.];
/// `.quick-input-list .monaco-scrollable-element{padding:0 6px}`, entries `0 4px`.
const LIST_PADDING_X: f32 = 6.;
const ENTRY_PADDING_X: f32 = 4.;
/// `.quick-input-list .monaco-list{padding-bottom:7px}`.
const LIST_PADDING_BOTTOM: f32 = 7.;
/// `.quick-input-list .monaco-list-row{border-radius:3px}`.
const ROW_RADIUS: f32 = 3.;
/// Icon slot: 16px wide plus `padding-right: 6px`.
const ICON_WIDTH: f32 = 16.;
const ICON_GAP: f32 = 6.;
/// `cornerRadius.large` (modern UI) and the filter box's `cornerRadius.medium`.
const WIDGET_RADIUS: f32 = 8.;
const INPUT_RADIUS: f32 = 6.;

#[derive(Clone, Copy, Debug)]
pub struct QuickPickStyle {
    pub background: Hsla,
    pub border: Hsla,
    pub foreground: Hsla,
    pub description: Hsla,
    pub focus_background: Hsla,
    pub focus_foreground: Hsla,
    pub hover_background: Hsla,
    pub highlight: Hsla,
    pub focus_highlight: Hsla,
    pub separator_border: Hsla,
    pub separator_foreground: Hsla,
    pub keybinding: Hsla,
    pub input_border: Hsla,
    pub input: TextInputStyle,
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuickPickItem {
    pub label: String,
    /// Byte ranges of `label` to highlight (bold, `list.highlightForeground`).
    pub label_highlights: Vec<Range<usize>>,
    pub description: Option<String>,
    pub description_highlights: Vec<Range<usize>>,
    pub icon: Option<Glyph>,
    pub keybinding: Option<String>,
    /// Starts a group: its label shows on the right and, except on the first row, a border
    /// line above (VS Code's `QuickPickSeparator`).
    pub separator: Option<String>,
    /// Italic label (a preview-only entry, e.g. a dirty editor).
    pub italic: bool,
}

impl QuickPickItem {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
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
    /// Focus left the widget (VS Code's quick input closes on focus loss). The widget never
    /// closes itself.
    Dismissed,
}

pub struct QuickPick {
    input: Entity<TextInput>,
    items: Vec<QuickPickItem>,
    active: Option<usize>,
    style: QuickPickStyle,
    scroll: UniformListScrollHandle,
    /// A line under the input (VS Code's `quick-input-message`), e.g. a validation message.
    message: Option<String>,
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
            items: Vec::new(),
            active: None,
            style,
            scroll: UniformListScrollHandle::new(),
            message: None,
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

    pub fn select_query(&mut self, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.select_all(cx));
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.input.update(cx, |i, cx| i.set_placeholder(text, cx));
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
        let active = active
            .filter(|_| !self.items.is_empty())
            .map(|a| a.min(self.items.len() - 1));
        self.set_active(active, cx);
        cx.notify();
    }

    pub fn set_active(&mut self, active: Option<usize>, cx: &mut Context<Self>) {
        if let Some(a) = active {
            self.scroll.scroll_to_item(a, ScrollStrategy::Nearest);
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

    /// Emit [`QuickPickEvent::Accepted`] for the active row; nothing without one.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = self.active {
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
                    self.set_active(Some((a + QUICK_INPUT_MAX_ROWS - 1).min(n - 1)), cx);
                }
            }
            "pageup" => {
                if !self.items.is_empty() {
                    let a = self.active.unwrap_or(0);
                    self.set_active(Some(a.saturating_sub(QUICK_INPUT_MAX_ROWS - 1)), cx);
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

impl Focusable for QuickPick {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for QuickPick {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.style;
        let rows = self.items.len().min(QUICK_INPUT_MAX_ROWS);
        let list = uniform_list(
            "quick-pick-list",
            self.items.len(),
            cx.processor(
                move |this: &mut Self,
                      range: std::ops::Range<usize>,
                      _window: &mut Window,
                      cx: &mut Context<Self>| {
                    range
                        .map(|row| {
                            let item = &this.items[row];
                            let focused = this.active == Some(row);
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
                            let separator_line = item.separator.is_some() && row > 0;
                            div()
                                .id(row)
                                .debug_selector(move || format!("quick-pick-row-{row}"))
                                .h(px(QUICK_INPUT_ROW_HEIGHT))
                                .rounded(px(ROW_RADIUS))
                                .text_color(fg)
                                .when(!focused, |d| d.hover(move |s| s.bg(st.hover_background)))
                                .when(focused, |d| d.bg(st.focus_background))
                                .child(
                                    div()
                                        .size_full()
                                        .px(px(ENTRY_PADDING_X))
                                        .flex()
                                        .items_center()
                                        .when(separator_line, |d| {
                                            d.border_t_1().border_color(st.separator_border)
                                        })
                                        .children(item.icon.clone().map(|g| {
                                            div()
                                                .flex_none()
                                                .w(px(ICON_WIDTH))
                                                .mr(px(ICON_GAP))
                                                .flex()
                                                .justify_center()
                                                .font_family(g.font_family)
                                                .text_size(px(g.size))
                                                .text_color(g.color.unwrap_or(fg))
                                                .child(g.character.to_string())
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .when(item.italic, |d| d.italic())
                                                        .child(highlighted(
                                                            &item.label,
                                                            &item.label_highlights,
                                                            hl,
                                                        )),
                                                )
                                                .children(item.description.as_ref().map(|d| {
                                                    div()
                                                        .ml(px(6.5))
                                                        .text_size(px(11.7))
                                                        .text_color(st.description)
                                                        .when(!focused, |d| d.opacity(0.7))
                                                        .child(highlighted(
                                                            d,
                                                            &item.description_highlights,
                                                            hl,
                                                        ))
                                                })),
                                        )
                                        .children(item.separator.clone().map(|s| {
                                            div()
                                                .flex_none()
                                                .ml(px(4.))
                                                .text_size(px(11.))
                                                .text_color(if focused {
                                                    fg
                                                } else {
                                                    st.separator_foreground
                                                })
                                                .child(s)
                                        }))
                                        .children(item.keybinding.clone().map(|kb| {
                                            div()
                                                .flex_none()
                                                .ml(px(4.))
                                                .text_color(if focused {
                                                    fg
                                                } else {
                                                    st.keybinding
                                                })
                                                .text_size(px(11.))
                                                .child(kb)
                                        })),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_active(Some(row), cx);
                                    this.accept(cx);
                                }))
                        })
                        .collect::<Vec<_>>()
                },
            ),
        )
        .track_scroll(&self.scroll)
        .h(px(QUICK_INPUT_ROW_HEIGHT * rows as f32));

        let [top, x, bottom] = HEADER_PADDING;
        div()
            .id("quick-pick")
            .debug_selector(|| "quick-pick".into())
            .on_key_down(cx.listener(Self::on_key_down))
            // Clicks inside must not move focus to a focusable ancestor (that would blur the
            // input and dismiss the widget before the click lands).
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .w(px(QUICK_INPUT_WIDTH))
            .bg(st.background)
            .border_1()
            .border_color(st.border)
            .rounded(px(WIDGET_RADIUS))
            .shadow_lg()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(
                div().pt(px(top)).px(px(x)).pb(px(bottom)).child(
                    div()
                        .rounded(px(INPUT_RADIUS))
                        .border_1()
                        .border_color(st.input_border)
                        .bg(st.input.background)
                        .child(self.input.clone()),
                ),
            )
            .children(self.message.clone().map(|m| {
                div()
                    .px(px(x + 5.))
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
