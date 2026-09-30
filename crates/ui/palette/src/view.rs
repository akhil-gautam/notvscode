use crate::filter::{PaletteItem, PaletteMatch, filter, separators};
use gpui::{
    AnyElement, App, BoxShadow, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, Hsla, KeyDownEvent, Render, ScrollStrategy, SharedString, StyledText,
    Subscription, UniformListScrollHandle, Window, div, hsla, point, prelude::*, px, uniform_list,
};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};

/// `keybindingLabel.*`: the key caps.
#[derive(Clone, Copy, Debug)]
pub struct KeybindingLabelStyle {
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    pub bottom_border: Hsla,
}

#[derive(Clone, Copy, Debug)]
pub struct PaletteStyle {
    /// `quickInput.background` / `.foreground`, `widget.border`.
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    /// `quickInputList.focusBackground` / `.focusForeground` / `.focusHighlightForeground`.
    pub focus_background: Hsla,
    pub focus_foreground: Hsla,
    pub focus_highlight: Hsla,
    /// `list.hoverBackground` / `.hoverForeground`.
    pub hover_background: Hsla,
    pub hover_foreground: Hsla,
    /// `list.highlightForeground`: matched characters.
    pub highlight: Hsla,
    /// `pickerGroup.foreground` / `.border`: group labels and the line above a group.
    pub group_foreground: Hsla,
    pub group_border: Hsla,
    pub keybinding: KeybindingLabelStyle,
    pub input: TextInputStyle,
}

/// Which Quick Open provider the input's prefix selects (VS Code's quick access registry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteMode {
    /// `>`: commands.
    Commands,
    /// No prefix: files. The files provider comes with the workspace; until then the mode
    /// only switches the placeholder and lists nothing.
    Files,
}

/// `CommandsQuickAccessProvider.PREFIX`.
pub const COMMANDS_PREFIX: &str = ">";

impl PaletteMode {
    pub fn of(value: &str) -> Self {
        if value.starts_with(COMMANDS_PREFIX) {
            Self::Commands
        } else {
            Self::Files
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Commands => "Type the name of a command to run.",
            Self::Files => "Search files by name (append : to go to line or @ to go to symbol)",
        }
    }
}

/// What the palette asks its owner to do. The palette never closes itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    /// Enter or a click on a row: run this command.
    Accepted(&'static str),
    /// Focus left the palette or the window was deactivated (VS Code's quick input closes
    /// on focus loss).
    Dismissed,
    /// Typing or deleting the prefix switched providers.
    ModeChanged(PaletteMode),
}

pub struct CommandPalette {
    input: Entity<TextInput>,
    items: Vec<PaletteItem>,
    /// Recently used command ids, most recent first.
    recent: Vec<&'static str>,
    mode: PaletteMode,
    matches: Vec<PaletteMatch>,
    groups: Vec<Option<&'static str>>,
    selected: usize,
    style: PaletteStyle,
    scroll: UniformListScrollHandle,
    _subs: [Subscription; 2],
}

/// `.quick-input-list{line-height:22px}`.
const ROW_HEIGHT: f32 = 22.;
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
/// Modern `.quick-input-list-separator{margin-left:spacing.size40}`, `bodyFontSize.xSmall`.
const GROUP_MARGIN: f32 = 4.;
const GROUP_FONT: f32 = 11.;
/// Modern `.quick-input-widget{border-radius:cornerRadius.large}`.
const RADIUS: f32 = 8.;
/// `.monaco-keybinding>.monaco-keybinding-key{font-size:11px;padding:3px 5px;margin:0 2px;
/// min-width:12px;border-radius:3px}` in a `line-height:10px` row; chords 6px apart.
const KEY_FONT: f32 = 11.;
const KEY_LINE: f32 = 10.;
const KEY_PADDING: (f32, f32) = (5., 3.);
const KEY_MARGIN: f32 = 2.;
const KEY_MIN_WIDTH: f32 = 12.;
const KEY_RADIUS: f32 = 3.;
const CHORD_GAP: f32 = 6.;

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

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    /// A palette showing `value` in its input: `>` for Show All Commands, empty for Quick
    /// Open (files).
    pub fn new(
        items: Vec<PaletteItem>,
        recent: Vec<&'static str>,
        value: &str,
        style: PaletteStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mode = PaletteMode::of(value);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(mode.placeholder(), style.input, cx);
            input.set_text(value.to_string(), cx);
            input
        });
        let changed = cx.subscribe(&input, |this: &mut Self, _, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                this.refilter(cx);
            }
        });
        // gpui reports focus out when the window deactivates too (VS Code closes the quick
        // input on window blur).
        let blurred = cx.on_focus_out(&input.focus_handle(cx), window, |_, _, _, cx| {
            cx.emit(PaletteEvent::Dismissed)
        });
        window.focus(&input.focus_handle(cx), cx);
        let mut this = Self {
            input,
            items,
            recent,
            mode,
            matches: Vec::new(),
            groups: Vec::new(),
            selected: 0,
            style,
            scroll: UniformListScrollHandle::new(),
            _subs: [changed, blurred],
        };
        this.refilter(cx);
        this
    }

    /// The input's text, prefix included.
    pub fn value(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    /// What the provider filters by: the text after the prefix, trimmed (VS Code
    /// `picker.value.substr(prefix.length).trim()`).
    pub fn filter_text(&self, cx: &App) -> String {
        let value = self.value(cx);
        let rest = match self.mode {
            PaletteMode::Commands => &value[COMMANDS_PREFIX.len()..],
            PaletteMode::Files => &value[..],
        };
        rest.trim().to_string()
    }

    pub fn mode(&self) -> PaletteMode {
        self.mode
    }

    pub fn visible_count(&self) -> usize {
        self.matches.len()
    }

    pub fn selected_item(&self) -> Option<&PaletteItem> {
        self.matches.get(self.selected).map(|m| &self.items[m.ix])
    }

    /// Row `row`'s match: its item, highlighted label ranges and group label.
    pub fn row(&self, row: usize) -> Option<(&PaletteItem, &PaletteMatch, Option<&'static str>)> {
        let m = self.matches.get(row)?;
        Some((&self.items[m.ix], m, self.groups[row]))
    }

    /// The list's scroll state.
    pub fn scroll_handle(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    /// Down: the next row, wrapping; the list scrolls only as far as needed.
    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.matches.len();
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        self.selected = (self.selected + self.matches.len() - 1) % self.matches.len();
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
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

    /// A new query selects the first row and scrolls back to the top, like VS Code.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let mode = PaletteMode::of(&self.value(cx));
        if mode != self.mode {
            self.mode = mode;
            self.input.update(cx, |input, cx| {
                input.set_placeholder(mode.placeholder(), cx)
            });
            cx.emit(PaletteEvent::ModeChanged(mode));
        }
        self.matches = match mode {
            PaletteMode::Commands => filter(&self.filter_text(cx), &self.items, &self.recent),
            PaletteMode::Files => Vec::new(),
        };
        self.groups = separators(&self.matches);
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

    fn render_row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let st = self.style;
        let (item, m, group) = self.row(row).expect("row in range");
        let focused = row == self.selected;
        let fg = if focused {
            st.focus_foreground
        } else {
            st.foreground
        };
        let highlight = HighlightStyle {
            color: Some(if focused {
                st.focus_highlight
            } else {
                st.highlight
            }),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let label = StyledText::new(item.label.clone())
            .with_highlights(m.highlights.iter().map(|r| (r.clone(), highlight)));
        let group_id = SharedString::from(format!("palette-row-{row}-group"));
        // `.quick-input-list-entry.quick-input-list-separator-border`: a line above every
        // group but the first row's.
        let entry =
            div()
                .size_full()
                .px(px(ENTRY_PADDING_X))
                .flex()
                .items_center()
                .when(group.is_some() && row > 0, |d| {
                    d.border_t_1().border_color(st.group_border)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(LABEL_MARGIN))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .child(label)
                        .when(m.show_id, |d| {
                            // `.label-description{opacity:.7;margin-left:.5em;font-size:.9em}`.
                            d.child(
                                div()
                                    .ml(px(13. * 0.5))
                                    .text_size(px(13. * 0.9))
                                    .opacity(0.7)
                                    .child(item.id),
                            )
                        })
                        .child(div().flex_1())
                        .children(item.keybinding.as_deref().map(|kb| {
                            render_keycaps(row, kb, st.keybinding, focused.then_some(fg))
                        })),
                )
                .children(group.map(|g| {
                    div()
                        .debug_selector(move || group_id.to_string())
                        .ml(px(GROUP_MARGIN))
                        .text_size(px(GROUP_FONT))
                        .text_color(if focused { fg } else { st.group_foreground })
                        .child(g)
                }));
        div()
            .id(row)
            .debug_selector(move || format!("palette-row-{row}"))
            .h(px(ROW_HEIGHT))
            .rounded(px(ROW_RADIUS))
            .overflow_hidden()
            .text_color(fg)
            .when(focused, |d| d.bg(st.focus_background))
            .when(!focused, |d| {
                d.hover(move |s| s.bg(st.hover_background).text_color(st.hover_foreground))
            })
            .child(entry)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = row;
                this.accept(cx);
            }))
            .into_any_element()
    }
}

/// VS Code `KeybindingLabel`: one cap per modifier and key. In the focused row (`focused`
/// holds its text colour) the caps take that colour with no fill and a 30% `currentColor`
/// border (`:is(.vs,.vs-dark) .quick-input-list .monaco-list-row.focused
/// .monaco-keybinding-key`).
fn render_keycaps(
    row: usize,
    label: &str,
    st: KeybindingLabelStyle,
    focused: Option<Hsla>,
) -> AnyElement {
    let chords = keycaps(label);
    let count: usize = chords.iter().map(Vec::len).sum();
    let mut n = 0;
    let caps = chords.into_iter().enumerate().flat_map(|(ci, chord)| {
        let caps: Vec<AnyElement> = chord
            .into_iter()
            .map(|cap| {
                let (first, last) = (n == 0, n + 1 == count);
                n += 1;
                let colors = match focused {
                    Some(fg) => {
                        let border = Hsla {
                            a: fg.a * 0.3,
                            ..fg
                        };
                        (None, border, border, None)
                    }
                    None => (
                        Some(st.background),
                        st.border,
                        st.bottom_border,
                        Some(st.foreground),
                    ),
                };
                keycap(cap, colors)
                    .when(!first, |d| d.ml(px(KEY_MARGIN)))
                    .when(!last, |d| d.mr(px(KEY_MARGIN)))
                    .into_any_element()
            })
            .collect();
        let gap = (ci > 0).then(|| div().w(px(CHORD_GAP)).into_any_element());
        gap.into_iter().chain(caps)
    });
    div()
        .debug_selector(move || format!("palette-row-{row}-keys"))
        .flex()
        .items_center()
        .children(caps.collect::<Vec<_>>())
        .into_any_element()
}

/// One cap: (fill, border, bottom border, text colour; `None` inherits the row's).
fn keycap(
    text: String,
    (background, border, bottom, foreground): (Option<Hsla>, Hsla, Hsla, Option<Hsla>),
) -> gpui::Div {
    // gpui borders have one colour: the top/left/right border is the cap's, and an overlay
    // draws the bottom border in `keybindingLabel.bottomBorder`.
    div()
        .relative()
        .min_w(px(KEY_MIN_WIDTH + 2. * KEY_PADDING.0 + 2.))
        .px(px(KEY_PADDING.0))
        .pt(px(KEY_PADDING.1))
        .pb(px(KEY_PADDING.1 + 1.))
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_color(border)
        .rounded(px(KEY_RADIUS))
        .when_some(background, |d, bg| d.bg(bg))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(KEY_FONT))
        .line_height(px(KEY_LINE))
        .when_some(foreground, |d, fg| d.text_color(fg))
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
                .border_color(bottom),
        )
}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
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

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.style;
        let viewport = window.viewport_size();
        let (_, width) = widget_frame(viewport.width.as_f32());
        let rows = self.matches.len();
        let list_height = (ROW_HEIGHT * rows as f32).min(list_max_height(viewport.height.as_f32()));
        // `noResultsPick`: a label row that accepts nothing.
        let no_results =
            rows == 0 && self.mode == PaletteMode::Commands && !self.filter_text(cx).is_empty();
        let list = uniform_list(
            "palette-list",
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
        .h(px(list_height));

        div()
            .id("command-palette")
            .debug_selector(|| "command-palette".into())
            .on_key_down(cx.listener(Self::on_key_down))
            // Clicks inside the palette must not move focus to a focusable ancestor (that
            // would blur the input and dismiss the palette before the click lands).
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
            .child(
                div()
                    .px(px(HEADER_PADDING.0))
                    .pt(px(HEADER_PADDING.0))
                    .pb(px(HEADER_PADDING.1))
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .px(px(LIST_PADDING_X))
                    .pb(px(LIST_PADDING_BOTTOM))
                    .child(list)
                    .when(no_results, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "palette-no-results".into())
                                .h(px(ROW_HEIGHT))
                                .px(px(ENTRY_PADDING_X))
                                .flex()
                                .items_center()
                                .child(div().ml(px(LABEL_MARGIN)).child("No matching commands")),
                        )
                    }),
            )
    }
}
