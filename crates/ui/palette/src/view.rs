use crate::filter::{PaletteItem, filter};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Hsla, Render, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use nucleo_matcher::{Config, Matcher};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};

#[derive(Clone, Copy, Debug)]
pub struct PaletteStyle {
    pub background: Hsla,
    pub border: Hsla,
    pub foreground: Hsla,
    pub selected_background: Hsla,
    pub keybinding_foreground: Hsla,
    pub input: TextInputStyle,
}

pub struct CommandPalette {
    input: Entity<TextInput>,
    items: Vec<PaletteItem>,
    filtered: Vec<usize>,
    selected: usize,
    matcher: Matcher,
    style: PaletteStyle,
    scroll: UniformListScrollHandle,
    _sub: Subscription,
}

const ROW_HEIGHT: f32 = 22.;
const MAX_ROWS: usize = 14;

impl CommandPalette {
    pub fn new(
        items: Vec<PaletteItem>,
        style: PaletteStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| TextInput::new("Type the name of a command to run.", style.input, cx));
        let sub = cx.subscribe(&input, |this: &mut Self, _, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                this.refilter(cx);
            }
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
            _sub: sub,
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

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        self.filtered = filter(&mut self.matcher, &q, &self.items);
        self.selected = 0;
        cx.notify();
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
                      _cx: &mut Context<Self>| {
                    range
                        .map(|row| {
                            let item = &this.items[this.filtered[row]];
                            let selected = row == this.selected;
                            div()
                                .id(row)
                                .h(px(ROW_HEIGHT))
                                .px_2()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_color(st.foreground)
                                .when(selected, |d| d.bg(st.selected_background))
                                .child(item.label.clone())
                                .children(item.keybinding.clone().map(|kb| {
                                    div()
                                        .text_color(st.keybinding_foreground)
                                        .text_size(px(11.))
                                        .child(kb)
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
