use crate::filter::{PaletteItem, filter};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, Render,
    ScrollStrategy, Subscription, UniformListScrollHandle, Window, div, prelude::*, px,
    uniform_list,
};
use nucleo_matcher::{Config, Matcher};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};

#[derive(Clone, Copy, Debug)]
pub struct PaletteStyle {
    pub background: Hsla,
    pub border: Hsla,
    pub foreground: Hsla,
    pub selected_background: Hsla,
    pub hover_background: Hsla,
    pub keybinding_foreground: Hsla,
    pub input: TextInputStyle,
}

/// What the palette asks its owner to do. The palette never closes itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    /// Enter or a click on a row: run this command.
    Accepted(&'static str),
    /// Focus left the palette (VS Code's quick input closes on focus loss).
    Dismissed,
}

pub struct CommandPalette {
    input: Entity<TextInput>,
    items: Vec<PaletteItem>,
    filtered: Vec<usize>,
    selected: usize,
    matcher: Matcher,
    style: PaletteStyle,
    scroll: UniformListScrollHandle,
    _subs: [Subscription; 2],
}

const ROW_HEIGHT: f32 = 22.;
const MAX_ROWS: usize = 14;

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    pub fn new(
        items: Vec<PaletteItem>,
        style: PaletteStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| TextInput::new("Type the name of a command to run.", style.input, cx));
        let changed = cx.subscribe(&input, |this: &mut Self, _, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                this.refilter(cx);
            }
        });
        let blurred = cx.on_focus_out(&input.focus_handle(cx), window, |_, _, _, cx| {
            cx.emit(PaletteEvent::Dismissed)
        });
        window.focus(&input.focus_handle(cx), cx);
        let filtered = (0..items.len()).collect();
        Self {
            input,
            items,
            filtered,
            selected: 0,
            matcher: Matcher::new(Config::DEFAULT),
            style,
            scroll: UniformListScrollHandle::new(),
            _subs: [changed, blurred],
        }
    }

    pub fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    pub fn visible_count(&self) -> usize {
        self.filtered.len()
    }

    pub fn selected_item(&self) -> Option<&PaletteItem> {
        self.filtered.get(self.selected).map(|&ix| &self.items[ix])
    }

    /// The list's scroll state.
    pub fn scroll_handle(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        if self.filtered.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.filtered.len();
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Top);
        cx.notify();
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        if self.filtered.is_empty() {
            return;
        }
        self.selected = (self.selected + self.filtered.len() - 1) % self.filtered.len();
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Top);
        cx.notify();
    }

    /// Emit [`PaletteEvent::Accepted`] for the selected row; nothing when no row matches.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_item().map(|i| i.id) {
            cx.emit(PaletteEvent::Accepted(id));
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    /// A new query selects the best match and scrolls back to the top, like VS Code.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        self.filtered = filter(&mut self.matcher, &q, &self.items);
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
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
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.style;
        let rows = self.filtered.len().min(MAX_ROWS);
        let list = uniform_list(
            "palette-list",
            self.filtered.len(),
            cx.processor(
                move |this: &mut Self,
                      range: std::ops::Range<usize>,
                      _window: &mut Window,
                      cx: &mut Context<Self>| {
                    range
                        .map(|row| {
                            let item = &this.items[this.filtered[row]];
                            let selected = row == this.selected;
                            div()
                                .id(row)
                                .debug_selector(move || format!("palette-row-{row}"))
                                .h(px(ROW_HEIGHT))
                                .px_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_color(st.foreground)
                                .when(!selected, |d| d.hover(move |s| s.bg(st.hover_background)))
                                .when(selected, |d| d.bg(st.selected_background))
                                .child(item.label.clone())
                                .children(item.keybinding.clone().map(|kb| {
                                    div()
                                        .text_color(st.keybinding_foreground)
                                        .text_size(px(11.))
                                        .child(kb)
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected = row;
                                    this.accept(cx);
                                }))
                        })
                        .collect::<Vec<_>>()
                },
            ),
        )
        .track_scroll(&self.scroll)
        .h(px(ROW_HEIGHT * rows as f32));

        div()
            .id("command-palette")
            .on_key_down(cx.listener(Self::on_key_down))
            // Clicks inside the palette must not move focus to a focusable ancestor (that
            // would blur the input and dismiss the palette before the click lands).
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .w(px(600.))
            .bg(st.background)
            .border_1()
            .border_color(st.border)
            .rounded_md()
            .shadow_lg()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(div().p_1().child(self.input.clone()))
            .child(list)
    }
}
