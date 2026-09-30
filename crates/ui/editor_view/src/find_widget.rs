//! VS Code's find widget (`findWidget.ts`, `findWidget.css`): an overlay at the editor's
//! top right with the find input (Match Case, Match Whole Word, Use Regular Expression),
//! the match count, Previous Match, Next Match, Find in Selection and Close, and under the
//! chevron the replace input (Preserve Case) with Replace and Replace All. The editor's
//! [`nv_editor::FindState`] is the model; the inputs mirror it.
use crate::{EditorView, style::FindStyle};
use gpui::{
    AnyElement, BoxShadow, ClickEvent, Context, Entity, Focusable, Hsla, Subscription, Window, div,
    point, prelude::*, px,
};
use nv_command::Args;
use nv_icons::{Icon, icon};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle, busy};

/// `FIND_WIDGET_INITIAL_WIDTH`.
pub const FIND_WIDGET_WIDTH: f32 = 419.;
/// One row: 1px borders, `.find-part { margin-top: 3px }`, a 25px input and 4px below.
pub const FIND_WIDGET_HEIGHT: f32 = 34.;
/// With the replace row (another 3px gap and 25px input).
pub const FIND_WIDGET_REPLACE_HEIGHT: f32 = 62.;
/// `.find-widget { margin-top: 4px }`.
pub const FIND_WIDGET_TOP: f32 = 4.;
/// `TOP_RIGHT_CORNER` overlay widgets sit `2 × verticalScrollbarWidth` (plus the
/// minimap's width) from the right.
pub const FIND_WIDGET_RIGHT: f32 = 2. * crate::plan::SCROLLBAR_WIDTH;
/// `.find-widget { padding: 0 4px 0 9px }` and `.find-part { margin: 3px 25px 0 17px }`.
const PADDING_LEFT: f32 = 9.;
const PADDING_RIGHT: f32 = 4.;
const PART_MARGIN_LEFT: f32 = 17.;
const PART_MARGIN_RIGHT: f32 = 25.;
const PART_MARGIN_TOP: f32 = 3.;
/// `.monaco-inputbox { min-height: 25px }`.
pub const FIND_INPUT_HEIGHT: f32 = 25.;
/// `.monaco-inputbox-message { padding: 0.4em; font-size: 12px; line-height: 17px }`.
const MESSAGE_PADDING: f32 = 4.8;
/// What is left of the find part after the count and the three buttons.
pub const FIND_INPUT_WIDTH: f32 = FIND_WIDGET_WIDTH
    - PADDING_LEFT
    - PADDING_RIGHT
    - PART_MARGIN_LEFT
    - PART_MARGIN_RIGHT
    - (COUNT_MARGIN + COUNT_MIN_WIDTH)
    - 3. * (BUTTON_MARGIN + BUTTON_SIZE);
/// `.matchesCount { margin-left: 3px; padding: 2px 0 0 2px }`, `MAX_MATCHES_COUNT_WIDTH`.
const COUNT_MARGIN: f32 = 3.;
const COUNT_MIN_WIDTH: f32 = 69.;
/// `.button { width: 16px; height: 16px; padding: 3px; margin-left: 3px; border-radius: 5px }`.
pub const BUTTON_SIZE: f32 = 22.;
const BUTTON_MARGIN: f32 = 3.;
const BUTTON_RADIUS: f32 = 5.;
/// `.button.toggle { width: 18px }`.
pub const TOGGLE_REPLACE_WIDTH: f32 = 18.;
/// `.monaco-custom-toggle`: 20 × 20, 2px apart, 3px radius.
pub const OPTION_SIZE: f32 = 20.;
const OPTION_GAP: f32 = 2.;
const OPTION_RADIUS: f32 = 3.;
const CORNER_RADIUS_LARGE: f32 = 8.;
const CORNER_RADIUS_SMALL: f32 = 4.;

pub const FIND_PLACEHOLDER: &str = "Find";
pub const REPLACE_PLACEHOLDER: &str = "Replace";

/// How long typing in the find input must pause before a search on the backtracking
/// engine runs (VS Code's `SEARCH_START_DELAY`): each such search may cost up to its
/// budget on the UI thread, so it should not run per keystroke. Other searches run as you
/// type.
pub const FIND_ON_TYPE_DELAY: std::time::Duration = std::time::Duration::from_millis(240);

pub(crate) struct FindWidget {
    pub find: Entity<TextInput>,
    pub replace: Entity<TextInput>,
    pub find_focused: bool,
    pub replace_focused: bool,
    /// Bumped by each change of the find input; a delayed search runs only if unchanged.
    search_epoch: u64,
    /// The find input's text waiting for typing to pause ([`FIND_ON_TYPE_DELAY`]) before it
    /// is searched; a command searches it first.
    pending_search: Option<String>,
    _subscriptions: Vec<Subscription>,
}

fn input_style(s: &FindStyle) -> TextInputStyle {
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: s.input_foreground,
        placeholder: s.placeholder,
        selection: s.input_selection,
        cursor: s.input_foreground,
    }
}

impl FindWidget {
    pub fn new(style: &FindStyle, window: &mut Window, cx: &mut Context<EditorView>) -> Self {
        let st = input_style(style);
        let find = cx.new(|cx| TextInput::new(FIND_PLACEHOLDER, st, cx));
        let replace = cx.new(|cx| TextInput::new(REPLACE_PLACEHOLDER, st, cx));
        let (fh, rh) = (find.focus_handle(cx), replace.focus_handle(cx));
        let subs = vec![
            cx.subscribe(&find, |view, input, ev: &TextInputEvent, cx| {
                if *ev == TextInputEvent::Changed {
                    let text = input.read(cx).text().to_string();
                    view.find_input_changed(text, cx);
                }
            }),
            cx.subscribe(&replace, |view, input, ev: &TextInputEvent, cx| {
                if *ev == TextInputEvent::Changed {
                    let text = input.read(cx).text().to_string();
                    view.editor.set_find_replace(&text);
                    cx.notify();
                }
            }),
            cx.on_focus(&fh, window, |view, window, cx| {
                view.set_widget_focus(false, true, window, cx)
            }),
            cx.on_blur(&fh, window, |view, window, cx| {
                view.set_widget_focus(false, false, window, cx)
            }),
            cx.on_focus(&rh, window, |view, window, cx| {
                view.set_widget_focus(true, true, window, cx)
            }),
            cx.on_blur(&rh, window, |view, window, cx| {
                view.set_widget_focus(true, false, window, cx)
            }),
        ];
        Self {
            find,
            replace,
            find_focused: false,
            replace_focused: false,
            search_epoch: 0,
            pending_search: None,
            _subscriptions: subs,
        }
    }
}

impl FindWidget {
    /// The inputs take the find style's colours (a theme switch).
    pub fn set_style(&self, style: &FindStyle, cx: &mut gpui::App) {
        let st = input_style(style);
        for input in [&self.find, &self.replace] {
            input.update(cx, |i, cx| i.set_style(st, cx));
        }
    }
}

impl EditorView {
    fn set_widget_focus(
        &mut self,
        replace: bool,
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if replace {
            self.find_widget.replace_focused = focused;
        } else {
            self.find_widget.find_focused = focused;
        }
        self.track_widget_focus(window, cx);
        cx.emit(crate::EditorEvent::Changed);
        cx.notify();
    }

    /// The find and replace inputs' styles. For tests.
    #[doc(hidden)]
    pub fn find_input_styles(&self, cx: &gpui::App) -> [TextInputStyle; 2] {
        [
            self.find_widget.find.read(cx).style(),
            self.find_widget.replace.read(cx).style(),
        ]
    }

    /// Focus is in the text or in the find widget (VS Code's `editorFocus`).
    pub fn contains_focus(&self) -> bool {
        self.focused || self.find_widget.find_focused || self.find_widget.replace_focused
    }

    /// After a command: the inputs show the find state (a seeded search string), a find
    /// command's focus request moves focus into the widget, and closing the widget from
    /// inside it puts focus back in the text.
    pub fn sync_find_widget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.editor.find_state().clone();
        let (find, replace) = (
            self.find_widget.find.clone(),
            self.find_widget.replace.clone(),
        );
        if find.read(cx).text() != state.search {
            find.update(cx, |i, cx| i.set_text(state.search.clone(), cx));
        }
        if replace.read(cx).text() != state.replace {
            replace.update(cx, |i, cx| i.set_text(state.replace.clone(), cx));
        }
        match self.editor.take_find_focus() {
            Some(nv_editor::FindFocus::FindInput) => {
                window.focus(&find.focus_handle(cx), cx);
                find.update(cx, |i, cx| i.select_all(cx));
            }
            Some(nv_editor::FindFocus::ReplaceInput) => {
                window.focus(&replace.focus_handle(cx), cx);
                replace.update(cx, |i, cx| i.select_all(cx));
            }
            None => {}
        }
        let in_widget = self.find_widget.find_focused || self.find_widget.replace_focused;
        if !state.revealed && in_widget {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// Find as you type; a pattern for the backtracking engine waits for typing to pause.
    fn find_input_changed(&mut self, text: String, cx: &mut Context<Self>) {
        self.find_widget.search_epoch += 1;
        if !self.editor.find_uses_backtracking(&text) {
            self.find_widget.pending_search = None;
            self.update_editor(cx, |e| e.set_find_search(&text));
            cx.notify();
            return;
        }
        self.find_widget.pending_search = Some(text);
        let (epoch, window) = (self.find_widget.search_epoch, self.window);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIND_ON_TYPE_DELAY).await;
            busy::update_when_free(window, &this, cx, |view, cx| {
                if view.find_widget.search_epoch == epoch {
                    view.flush_find_search(cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// Search the find input's text now if it is still waiting for typing to pause, so a
    /// command (Enter, Replace All, …) never acts on the pattern before it.
    pub(crate) fn flush_find_search(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.find_widget.pending_search.take() {
            self.update_editor(cx, |e| e.set_find_search(&text));
            cx.notify();
        }
    }

    fn find_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command(id, &Args::default(), cx);
        self.sync_find_widget(window, cx);
    }

    pub(crate) fn render_find_widget(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.editor.find_state().clone();
        if !state.revealed {
            return None;
        }
        let info = self.editor.find_match_info();
        let right = FIND_WIDGET_RIGHT + self.minimap_width();
        let s = self.style.find.clone();
        let has_matches = info.count > 0;
        let button = |id: &'static str, i: Icon, enabled: bool, command: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .size(px(BUTTON_SIZE))
                .ml(px(BUTTON_MARGIN))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(BUTTON_RADIUS))
                .child(icon(i, px(16.), if enabled { s.icon } else { s.disabled }))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(s.hover_background))
                        .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| {
                            v.find_command(command, window, cx)
                        }))
                })
        };
        let option = |id: &'static str, i: Icon, on: bool, command: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .size(px(OPTION_SIZE))
                .ml(px(OPTION_GAP))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(OPTION_RADIUS))
                .border_1()
                .cursor_pointer()
                .map(|d| {
                    if on {
                        d.bg(s.option_active_background)
                            .border_color(s.option_active_border)
                    } else {
                        d.border_color(gpui::transparent_black())
                            .hover(|d| d.bg(s.option_hover_background))
                    }
                })
                .child(icon(
                    i,
                    px(16.),
                    if on {
                        s.option_active_foreground
                    } else {
                        s.icon
                    },
                ))
                .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| {
                    v.find_command(command, window, cx)
                }))
        };
        let input_box = |id: &'static str,
                         input: &Entity<TextInput>,
                         focused: bool,
                         error: bool,
                         options: Vec<AnyElement>| {
            let border: Hsla = if error {
                s.error_border
            } else if focused {
                s.focus_border
            } else {
                s.input_border
            };
            div()
                .debug_selector(move || id.to_string())
                .flex_none()
                .w(px(FIND_INPUT_WIDTH))
                .h(px(FIND_INPUT_HEIGHT))
                .pl(px(4.))
                .pr(px(OPTION_GAP))
                .flex()
                .items_center()
                .rounded(px(CORNER_RADIUS_SMALL))
                .bg(s.input_background)
                .border_1()
                .border_color(border)
                .text_size(px(13.))
                .child(div().flex_1().min_w_0().child(input.clone()))
                .children(options)
        };
        let w = &self.find_widget;
        // VS Code's input validation message: a bad regex, or one that took too long (an
        // error), or lines too long for the backtracking engine (a warning).
        let message = match (&info.error, info.long_lines_skipped) {
            (Some(err), _) => Some((err.clone(), true)),
            (None, 0) => None,
            (None, n) => Some((nv_editor::find::long_lines_message(n), false)),
        };
        let message = message.map(|(text, is_error)| {
            let (bg, border, fg) = if is_error {
                (
                    s.error_background,
                    s.error_border,
                    s.error_message_foreground,
                )
            } else {
                (
                    s.warning_background,
                    s.warning_border,
                    s.warning_message_foreground,
                )
            };
            gpui::deferred(
                div()
                    .debug_selector(|| "find-input-message".into())
                    .absolute()
                    .top(px(FIND_INPUT_HEIGHT - 1.))
                    .left_0()
                    .w(px(FIND_INPUT_WIDTH))
                    .p(px(MESSAGE_PADDING))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_color(fg)
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .child(text),
            )
            .with_priority(1)
        });
        let find_part = div()
            .flex()
            .items_center()
            .relative()
            .children(message)
            .child(input_box(
                "find-input",
                &w.find,
                w.find_focused,
                info.error.is_some(),
                vec![
                    option(
                        "find-match-case",
                        Icon::CaseSensitive,
                        state.match_case,
                        "toggleFindCaseSensitive",
                    )
                    .into_any_element(),
                    option(
                        "find-whole-word",
                        Icon::WholeWord,
                        state.whole_word,
                        "toggleFindWholeWord",
                    )
                    .into_any_element(),
                    option("find-regex", Icon::Regex, state.is_regex, "toggleFindRegex")
                        .into_any_element(),
                ],
            ))
            .child(
                div()
                    .debug_selector(|| "find-matches-count".into())
                    .flex_none()
                    .min_w(px(COUNT_MIN_WIDTH))
                    .h(px(FIND_INPUT_HEIGHT))
                    .ml(px(COUNT_MARGIN))
                    .pl(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .when(!has_matches && !state.search.is_empty(), |d| {
                        d.text_color(s.error_foreground)
                    })
                    .child(info.label()),
            )
            .child(button(
                "find-previous",
                Icon::ArrowUp,
                has_matches,
                "editor.action.previousMatchFindAction",
            ))
            .child(button(
                "find-next",
                Icon::ArrowDown,
                has_matches,
                "editor.action.nextMatchFindAction",
            ))
            .child(
                option(
                    "find-in-selection",
                    Icon::Selection,
                    state.scope.is_some(),
                    "toggleFindInSelection",
                )
                .size(px(BUTTON_SIZE))
                .ml(px(BUTTON_MARGIN))
                .rounded(px(BUTTON_RADIUS)),
            );
        let replace_part = state.replace_revealed.then(|| {
            div()
                .mt(px(PART_MARGIN_TOP))
                .flex()
                .items_center()
                .child(input_box(
                    "replace-input",
                    &w.replace,
                    w.replace_focused,
                    false,
                    vec![
                        option(
                            "find-preserve-case",
                            Icon::PreserveCase,
                            state.preserve_case,
                            "togglePreserveCase",
                        )
                        .into_any_element(),
                    ],
                ))
                .child(button(
                    "find-replace",
                    Icon::Replace,
                    has_matches,
                    "editor.action.replaceOne",
                ))
                .child(button(
                    "find-replace-all",
                    Icon::ReplaceAll,
                    has_matches,
                    "editor.action.replaceAll",
                ))
        });
        let toggle_replace = div()
            .id("find-toggle-replace")
            .debug_selector(|| "find-toggle-replace".into())
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(TOGGLE_REPLACE_WIDTH))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(CORNER_RADIUS_SMALL))
            .cursor_pointer()
            .hover(|d| d.bg(s.hover_background))
            .child(icon(
                if state.replace_revealed {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                px(16.),
                s.icon,
            ))
            .on_click(cx.listener(|v, _: &ClickEvent, window, cx| {
                let revealed = !v.editor.find_state().replace_revealed;
                v.editor.set_find_replace_revealed(revealed);
                let target = if revealed {
                    v.find_widget.replace.focus_handle(cx)
                } else {
                    v.find_widget.find.focus_handle(cx)
                };
                window.focus(&target, cx);
                cx.notify();
            }));
        let close = div()
            .id("find-close")
            .debug_selector(|| "find-close".into())
            .absolute()
            .top(px(5.))
            .right(px(PADDING_RIGHT))
            .size(px(BUTTON_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(BUTTON_RADIUS))
            .cursor_pointer()
            .hover(|d| d.bg(s.hover_background))
            .child(icon(Icon::Close, px(16.), s.icon))
            .on_click(cx.listener(|v, _: &ClickEvent, window, cx| {
                v.run_command("closeFindWidget", &Args::default(), cx);
                window.focus(&v.focus_handle, cx);
                cx.notify();
            }));
        Some(
            div()
                .id("find-widget")
                .debug_selector(|| "find-widget".into())
                .occlude()
                .absolute()
                .top(px(FIND_WIDGET_TOP))
                .right(px(right))
                .w(px(FIND_WIDGET_WIDTH))
                .h(px(if state.replace_revealed {
                    FIND_WIDGET_REPLACE_HEIGHT
                } else {
                    FIND_WIDGET_HEIGHT
                }))
                .pl(px(PADDING_LEFT))
                .pr(px(PADDING_RIGHT))
                .bg(s.background)
                .text_color(s.foreground)
                .border_1()
                .border_color(s.border)
                .rounded(px(CORNER_RADIUS_LARGE))
                .shadow(vec![BoxShadow {
                    color: s.shadow,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(12.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .cursor_default()
                .child(toggle_replace)
                .child(
                    div()
                        .mt(px(PART_MARGIN_TOP))
                        .ml(px(PART_MARGIN_LEFT))
                        .mr(px(PART_MARGIN_RIGHT))
                        .flex()
                        .flex_col()
                        .child(find_part)
                        .children(replace_part),
                )
                .child(close)
                .into_any_element(),
        )
    }
}
