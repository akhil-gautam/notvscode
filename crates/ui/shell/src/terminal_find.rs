//! Find in the terminal (VS Code's `TerminalFindWidget` over xterm.js's search addon): a
//! widget at the top right of a terminal with the find input, Match Case, Match Whole Word,
//! Use Regular Expression, the `{0} of {1}` count, Previous Match, Next Match and Close.
//! Each terminal has its own (text, options, matches, current match).
//!
//! The search itself is `nv_terminal::search`, over the grid, so the scrollback is not
//! copied. The matches (at most [`MAX_MATCHES`]) are one shared list the view paints; typing
//! searches again, and so does new output after a pause of [`REFRESH_DELAY`] (the addon's
//! `_updateMatches`).
use crate::{
    commands::register_on_workbench,
    globals::{AppHandler, ThemeExt},
    terminal_panel::TerminalInstance,
    workbench::Workbench,
};
use gpui::{
    AnyElement, BoxShadow, ClickEvent, Context, Entity, Focusable, Hsla, Subscription, Window, div,
    point, prelude::*, px,
};
use nv_command::Registry;
use nv_editor_view::{find_widget as fw, style::FindStyle};
use nv_icons::{Icon, icon};
use nv_terminal::search::{MAX_MATCHES, Match, SearchQuery};
use nv_widgets::{TextInput, TextInputEvent, TextInputStyle};
use std::{rc::Rc, time::Duration};

/// How long output must pause before the matches are searched again (the addon's 200 ms).
pub const REFRESH_DELAY: Duration = Duration::from_millis(200);

pub mod strings {
    /// nls 16961 / 16964: the input's label and placeholder.
    pub const PLACEHOLDER: &str = "Find";
    /// nls 1168: the count when nothing matches.
    pub const NO_RESULTS: &str = "No results";
    pub const MATCH_CASE: &str = "Match Case";
    pub const MATCH_WHOLE_WORD: &str = "Match Whole Word";
    pub const USE_REGEX: &str = "Use Regular Expression";
    pub const PREVIOUS: &str = "Previous Match";
    pub const NEXT: &str = "Next Match";
    pub const CLOSE: &str = "Close";

    /// nls 1166 `{0} of {1}`, with `+` after a count at the limit and `?` for a current
    /// match that is not among the counted ones.
    pub fn count(index: Option<usize>, count: usize, limit: usize) -> String {
        let total = if count >= limit {
            format!("{count}+")
        } else {
            count.to_string()
        };
        let at = index.map_or("?".to_string(), |i| (i + 1).to_string());
        format!("{at} of {total}")
    }
}

pub const FOCUS_FIND: &str = "workbench.action.terminal.focusFind";
pub const HIDE_FIND: &str = "workbench.action.terminal.hideFind";
pub const FIND_NEXT: &str = "workbench.action.terminal.findNext";
pub const FIND_PREVIOUS: &str = "workbench.action.terminal.findPrevious";
pub const TOGGLE_CASE: &str = "workbench.action.terminal.toggleFindCaseSensitive";
pub const TOGGLE_REGEX: &str = "workbench.action.terminal.toggleFindRegex";
pub const TOGGLE_WHOLE_WORD: &str = "workbench.action.terminal.toggleFindWholeWord";

/// One terminal's find widget.
pub struct TerminalFind {
    pub visible: bool,
    input: Entity<TextInput>,
    pub query: SearchQuery,
    /// The matches the view paints, shared with it.
    matches: Rc<Vec<Match>>,
    /// The match navigation goes on from (xterm.js's selection).
    current: Option<Match>,
    /// The text of the current match's row when it became current: what finds it again after
    /// output moved the rows.
    current_row: Option<String>,
    /// The input has the focus.
    pub(crate) input_focused: bool,
    /// Which output the matches were searched in, and how often the search ran.
    searched_epoch: Option<u64>,
    pub searches: u32,
    /// Bumped by each output; a delayed re-search runs only if nothing came since.
    refresh_epoch: u64,
    _subscriptions: Vec<Subscription>,
}

impl TerminalFind {
    /// The text in the box.
    pub fn text(&self) -> &str {
        &self.query.text
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    /// The current match's place among the matches.
    pub fn current_index(&self) -> Option<usize> {
        let m = self.current?;
        self.matches
            .binary_search_by(|x| x.start.cmp(&m.start))
            .ok()
    }

    pub fn current(&self) -> Option<Match> {
        self.current
    }

    pub fn matches(&self) -> &[Match] {
        &self.matches
    }
}

/// How the matches are searched and which one becomes current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The text or an option changed (or the widget opened): the match the search was at
    /// stays if it still matches, else the one before it, else the last of the buffer.
    Incremental,
    Next,
    Previous,
    /// New output: the matches again, and the current one found from the terminal's
    /// selection as xterm's `findPreviousWithSelection` does (ASAR 25781709): the first match
    /// at or after the selection's start on its row, else the one before it, wrapping; with no
    /// selection the last one. It is selected, nothing scrolled; with none the selection goes.
    Refresh,
}

/// The match `findPreviousWithSelection` takes from `anchor`: the first of `list` at or after
/// its start on its row, else `previous(anchor)` (the one before it, wrapping); with no anchor
/// `previous(None)`, the last one.
fn from_anchor(
    list: &[nv_terminal::search::Match],
    anchor: Option<nv_terminal::search::Match>,
    previous: impl FnOnce(Option<nv_terminal::search::Match>) -> Option<nv_terminal::search::Match>,
) -> Option<nv_terminal::search::Match> {
    match anchor {
        None => previous(None),
        Some(a) => list
            .iter()
            .find(|m| m.start >= a.start && m.start.line == a.start.line)
            .copied()
            .or_else(|| previous(Some(a))),
    }
}

fn input_style(cx: &gpui::App, s: &FindStyle) -> TextInputStyle {
    let _ = cx;
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: s.input_foreground,
        placeholder: s.placeholder,
        selection: s.input_selection,
        cursor: s.input_foreground,
    }
}

impl Workbench {
    fn find_style(&self, cx: &gpui::App) -> FindStyle {
        FindStyle::from_theme(cx.theme())
    }

    /// The instance's find widget, made when it is first needed.
    fn ensure_terminal_find(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.get(id).is_none_or(|t| t.find.is_some()) {
            return;
        }
        let style = |cx: &gpui::App| input_style(cx, &FindStyle::from_theme(cx.theme()));
        let input = crate::theme_ext::themed_input(strings::PLACEHOLDER, style, cx);
        let changed = cx.subscribe(&input, move |wb, input, ev: &TextInputEvent, cx| {
            if *ev == TextInputEvent::Changed {
                let text = input.read(cx).text().to_string();
                wb.terminal_find_text_changed(id, text, cx);
            }
        });
        let handle = input.focus_handle(cx);
        let focus_in = cx.on_focus_in(&handle, window, move |wb: &mut Workbench, _, cx| {
            wb.set_terminal_find_focus(id, true, cx)
        });
        let focus_out = cx.on_focus_out(&handle, window, move |wb: &mut Workbench, _, _, cx| {
            wb.set_terminal_find_focus(id, false, cx)
        });
        // New output re-searches (after a pause).
        let view = self.terminals.get(id).map(|t| t.view.clone());
        let output = view.map(|view| {
            let mut seen = 0;
            cx.observe(&view, move |wb, view, cx| {
                let epoch = view.read(cx).content_epoch();
                if epoch != seen {
                    seen = epoch;
                    wb.terminal_output_changed(id, cx);
                }
            })
        });
        let mut subscriptions = vec![changed, focus_in, focus_out];
        subscriptions.extend(output);
        if let Some(t) = self.terminals.get_mut(id) {
            t.find = Some(TerminalFind {
                visible: false,
                input,
                query: SearchQuery::default(),
                matches: Rc::default(),
                current: None,
                current_row: None,
                input_focused: false,
                searched_epoch: None,
                searches: 0,
                refresh_epoch: 0,
                _subscriptions: subscriptions,
            });
        }
    }

    fn find_of_mut(&mut self, id: u32) -> Option<&mut TerminalFind> {
        self.terminals.get_mut(id)?.find.as_mut()
    }

    /// What the widget's count says for terminal `id`.
    #[doc(hidden)]
    pub fn terminal_find_label(&self, id: u32) -> Option<String> {
        let f = self.terminals.get(id)?.find.as_ref()?;
        Some(if f.matches.is_empty() {
            strings::NO_RESULTS.to_string()
        } else {
            strings::count(f.current_index(), f.matches.len(), MAX_MATCHES)
        })
    }

    /// The find widget of terminal `id` (for tests and the keys).
    pub fn terminal_find(&self, id: u32) -> Option<&TerminalFind> {
        self.terminals.get(id)?.find.as_ref()
    }

    fn set_terminal_find_focus(&mut self, id: u32, focused: bool, cx: &mut Context<Self>) {
        if let Some(f) = self.find_of_mut(id) {
            f.input_focused = focused;
            cx.notify();
        }
    }

    /// The id of the terminal the find commands act on: the active one.
    fn find_target(&self) -> Option<u32> {
        self.terminals.active().map(|t| t.id)
    }

    /// `workbench.action.terminal.focusFind` (Cmd+F): the widget shows over the active
    /// terminal with the focus in its input, holding the terminal's selected text (one line)
    /// or what it held before, and searches it.
    pub fn terminal_focus_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.find_target() else { return };
        self.ensure_terminal_find(id, window, cx);
        let selected = self
            .terminals
            .get(id)
            .and_then(|t| t.view.read(cx).selection_text())
            .filter(|s| !s.is_empty() && !s.contains('\n'));
        let Some(input) = self.find_of_mut(id).map(|f| {
            f.visible = true;
            f.input.clone()
        }) else {
            return;
        };
        if let Some(text) = selected {
            input.update(cx, |i, cx| i.set_text(text.clone(), cx));
            if let Some(f) = self.find_of_mut(id) {
                f.query.text = text;
            }
        }
        self.run_terminal_find(id, Mode::Incremental, cx);
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        input.update(cx, |i, cx| i.select_all(cx));
        cx.notify();
    }

    /// `hideFind` (Escape): the widget goes, the highlights with it, and the terminal has
    /// the focus.
    pub fn terminal_hide_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.find_target() else { return };
        let Some(f) = self.find_of_mut(id) else {
            return;
        };
        if !f.visible {
            return;
        }
        f.visible = false;
        f.matches = Rc::default();
        f.current = None;
        f.current_row = None;
        f.searched_epoch = None;
        if let Some(view) = self.terminals.get(id).map(|t| t.view.clone()) {
            view.update(cx, |v, cx| v.set_find_matches(Rc::default(), None, cx));
            window.focus(&view.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// `findNext` / `findPrevious`: the widget shows (without taking the focus) and the
    /// next or previous match becomes current and is scrolled to.
    pub fn terminal_find_step(
        &mut self,
        previous: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.find_target() else { return };
        self.ensure_terminal_find(id, window, cx);
        let was_visible = self.find_of_mut(id).is_some_and(|f| f.visible);
        if let Some(f) = self.find_of_mut(id) {
            f.visible = true;
        }
        let mode = if previous { Mode::Previous } else { Mode::Next };
        if was_visible {
            self.run_terminal_find(id, mode, cx);
        } else {
            // Shown by this command: its first search is the incremental one, then it steps.
            self.run_terminal_find(id, Mode::Incremental, cx);
            self.run_terminal_find(id, mode, cx);
        }
        cx.notify();
    }

    fn toggle_terminal_find(
        &mut self,
        option: fn(&mut SearchQuery),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.find_target() else { return };
        self.ensure_terminal_find(id, window, cx);
        if let Some(f) = self.find_of_mut(id) {
            option(&mut f.query);
        }
        self.run_terminal_find(id, Mode::Incremental, cx);
        cx.notify();
    }

    fn terminal_find_text_changed(&mut self, id: u32, text: String, cx: &mut Context<Self>) {
        let Some(f) = self.find_of_mut(id) else {
            return;
        };
        if f.query.text == text {
            return;
        }
        f.query.text = text;
        self.run_terminal_find(id, Mode::Incremental, cx);
        cx.notify();
    }

    fn terminal_output_changed(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(f) = self.find_of_mut(id) else {
            return;
        };
        if !f.visible || f.query.text.is_empty() {
            return;
        }
        f.refresh_epoch += 1;
        let epoch = f.refresh_epoch;
        let window = self.window;
        cx.spawn(async move |wb, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            crate::documents::update_workbench_app(&wb, window, cx, |wb, cx| {
                if wb
                    .terminal_find(id)
                    .is_some_and(|f| f.visible && f.refresh_epoch == epoch)
                {
                    wb.run_terminal_find(id, Mode::Refresh, cx);
                }
            })
            .await;
        })
        .detach();
    }

    /// Search terminal `id`'s buffer for its widget's query and make the match the mode asks
    /// for current; the view is told the matches and the current one.
    fn run_terminal_find(&mut self, id: u32, mode: Mode, cx: &mut Context<Self>) {
        let Some(view) = self.terminals.get(id).map(|t| t.view.clone()) else {
            return;
        };
        let epoch = view.read(cx).content_epoch();
        let Some(f) = self.terminals.get_mut(id).and_then(|t| t.find.as_mut()) else {
            return;
        };
        let query = f.query.clone();
        // The matches are searched again unless this is a step in output already searched.
        let stale = f.searched_epoch != Some(epoch) || mode != Mode::Next && mode != Mode::Previous;
        let (matches, current, row) = view.update(cx, |v, cx| {
            let terminal = v.terminal();
            // The matches and the reanchoring read the buffer under one lock: output parsed
            // in between would shift the rows against the matches' line numbers.
            let (matches, reanchored) = if stale {
                let (found, held) = terminal.find_all_with(&query, |list, rows, length| {
                    // New output may have pushed rows out of a full scrollback: the current
                    // match moved up with its text.
                    f.current.and_then(|m| {
                        nv_terminal::search::reanchor(
                            rows,
                            f.current_row.as_deref()?,
                            &f.matches,
                            m,
                            list,
                            length as i32,
                        )
                    })
                });
                (Some(Rc::new(found)), held)
            } else {
                (None, None)
            };
            let list = matches.clone().unwrap_or_else(|| f.matches.clone());
            let held = reanchored.or(f.current.filter(|_| !stale));
            let current = match mode {
                Mode::Next => terminal.find_next(&query, held),
                Mode::Previous => terminal.find_previous(&query, held),
                // xterm 1.143.0's `_updateMatches` (ASAR 25789396) clears the cached term
                // and runs `findPrevious(term, {incremental}, {noScroll: true})`, so
                // `findPreviousWithSelection` starts from the selection, not the match it held
                // (G2F1 fix 2, m-2): a match whose text is gone gives way to the one before it,
                // and with the selection gone (a click) the search starts from the bottom.
                Mode::Refresh => {
                    let anchor = terminal.selection_cells();
                    from_anchor(&list, anchor, |a| terminal.find_previous(&query, a))
                }
                Mode::Incremental => {
                    from_anchor(&list, f.current, |a| terminal.find_previous(&query, a))
                }
            };
            let row = current.and_then(|m| terminal.buffer_row_text(m.start.line));
            // C4 ruling 11 (FW-5): the current match is the selection (xterm's
            // `_selectResult`); with none the selection goes. A refresh after output does the
            // same without scrolling: xterm 1.143.0's `_updateMatches` (ASAR 25789396) runs
            // `findPrevious(term, {incremental}, {noScroll: true})` (G2F1 M-1).
            v.update_terminal(cx, |t| match current {
                Some(m) => {
                    if mode != Mode::Refresh {
                        t.scroll_to(m);
                    }
                    t.select_match(m);
                }
                None => t.clear_selection(),
            });
            (matches, current, row)
        });
        let f = self
            .terminals
            .get_mut(id)
            .and_then(|t| t.find.as_mut())
            .expect("found above");
        if let Some(m) = matches {
            f.matches = m;
            f.searches += 1;
        }
        f.searched_epoch = Some(epoch);
        f.current = current;
        f.current_row = row;
        let index = f.current_index();
        let list = f.matches.clone();
        view.update(cx, |v, cx| v.set_find_matches(list, index, cx));
    }

    /// The find widget over terminal `instance`, when it is shown.
    pub(crate) fn render_terminal_find(
        &self,
        instance: &TerminalInstance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let find = instance.find.as_ref().filter(|f| f.visible)?;
        let id = instance.id;
        let s = self.find_style(cx);
        let has_matches = !find.matches.is_empty();
        let label = if has_matches {
            strings::count(find.current_index(), find.matches.len(), MAX_MATCHES)
        } else {
            strings::NO_RESULTS.to_string()
        };
        let option = |key: &'static str, i: Icon, on: bool, run: &'static str| {
            div()
                .id(key)
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .debug_selector(move || key.to_string())
                .flex_none()
                .size(px(fw::OPTION_SIZE))
                .ml(px(fw::OPTION_GAP))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(fw::OPTION_RADIUS))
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
                .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                    wb.run_command(run, window, cx)
                }))
        };
        let button = |key: &'static str, i: Icon, enabled: bool, run: &'static str| {
            div()
                .id(key)
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .debug_selector(move || key.to_string())
                .flex_none()
                .size(px(fw::BUTTON_SIZE))
                .ml(px(fw::BUTTON_MARGIN))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(fw::BUTTON_RADIUS))
                .child(icon(i, px(16.), if enabled { s.icon } else { s.disabled }))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(s.hover_background))
                        .on_click(cx.listener(move |wb, _: &ClickEvent, window, cx| {
                            wb.run_command(run, window, cx)
                        }))
                })
        };
        let border: Hsla = if find.input_focused {
            s.focus_border
        } else {
            s.input_border
        };
        let input_width = fw::FIND_INPUT_WIDTH;
        Some(
            div()
                .id(("terminal-find", id))
                .debug_selector(|| "terminal-find".into())
                .occlude()
                .absolute()
                .top(px(fw::FIND_WIDGET_TOP))
                .right(px(fw::FIND_WIDGET_RIGHT))
                .w(px(fw::FIND_WIDGET_WIDTH))
                .h(px(fw::FIND_WIDGET_HEIGHT))
                .pl(px(fw::PADDING_LEFT))
                .pr(px(fw::PADDING_RIGHT))
                .bg(s.background)
                .text_color(s.foreground)
                .border_1()
                .border_color(s.border)
                .rounded(px(fw::CORNER_RADIUS_LARGE))
                .shadow(vec![BoxShadow {
                    color: s.shadow,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(12.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .cursor_default()
                .flex()
                .items_center()
                .child(
                    div()
                        .debug_selector(|| "terminal-find-input".into())
                        .flex_none()
                        .w(px(input_width))
                        .h(px(fw::FIND_INPUT_HEIGHT))
                        .pl(px(4.))
                        .pr(px(fw::OPTION_GAP))
                        .flex()
                        .items_center()
                        .rounded(px(fw::CORNER_RADIUS_SMALL))
                        .bg(s.input_background)
                        .border_1()
                        .border_color(border)
                        .text_size(px(13.))
                        .child(div().flex_1().min_w_0().child(find.input.clone()))
                        .child(option(
                            "terminal-find-match-case",
                            Icon::CaseSensitive,
                            find.query.case_sensitive,
                            TOGGLE_CASE,
                        ))
                        .child(option(
                            "terminal-find-whole-word",
                            Icon::WholeWord,
                            find.query.whole_word,
                            TOGGLE_WHOLE_WORD,
                        ))
                        .child(option(
                            "terminal-find-regex",
                            Icon::Regex,
                            find.query.regex,
                            TOGGLE_REGEX,
                        )),
                )
                .child(
                    div()
                        .debug_selector(|| "terminal-find-count".into())
                        .flex_none()
                        .min_w(px(fw::COUNT_MIN_WIDTH))
                        .h(px(fw::FIND_INPUT_HEIGHT))
                        .ml(px(fw::COUNT_MARGIN))
                        .pl(px(2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .when(!has_matches && !find.query.text.is_empty(), |d| {
                            d.text_color(s.error_foreground)
                        })
                        .child(label),
                )
                .child(button(
                    "terminal-find-previous",
                    Icon::ArrowUp,
                    has_matches,
                    FIND_PREVIOUS,
                ))
                .child(button(
                    "terminal-find-next",
                    Icon::ArrowDown,
                    has_matches,
                    FIND_NEXT,
                ))
                .child(button("terminal-find-close", Icon::Close, true, HIDE_FIND))
                .into_any_element(),
        )
    }

    /// The find keys: the widget is shown over the active terminal, and the focus is in it.
    pub(crate) fn write_terminal_find_context(&self, ctx: &mut nv_keymap::ContextKeys) {
        let active = self.terminals.active().and_then(|t| t.find.as_ref());
        ctx.set_bool("terminalFindVisible", active.is_some_and(|f| f.visible));
        let input_focused = self.terminals.all().any(|t| {
            t.find
                .as_ref()
                .is_some_and(|f| f.visible && f.input_focused)
        });
        ctx.set_bool("terminalFindInputFocused", input_focused);
        ctx.set_bool("terminalFindFocused", input_focused);
    }

    /// Whether a find input has the focus (the terminal counts it as focus within it).
    pub(crate) fn terminal_find_has_focus(&self) -> bool {
        self.terminals.all().any(|t| {
            t.find
                .as_ref()
                .is_some_and(|f| f.visible && f.input_focused)
        })
    }
}

pub fn register_terminal_find_commands(reg: &mut Registry<AppHandler>) {
    type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);
    let mut add = |id: &'static str, title: &'static str, f: Run| {
        register_on_workbench(reg, id, title, Some("Terminal"), f);
    };
    add(FOCUS_FIND, "Focus Find", |wb, window, cx| {
        wb.terminal_focus_find(window, cx)
    });
    add(HIDE_FIND, "Hide Find", |wb, window, cx| {
        wb.terminal_hide_find(window, cx)
    });
    add(FIND_NEXT, "Find Next", |wb, window, cx| {
        wb.terminal_find_step(false, window, cx)
    });
    add(FIND_PREVIOUS, "Find Previous", |wb, window, cx| {
        wb.terminal_find_step(true, window, cx)
    });
    add(
        TOGGLE_CASE,
        "Toggle Find Using Case Sensitive",
        |wb, window, cx| {
            wb.toggle_terminal_find(|q| q.case_sensitive = !q.case_sensitive, window, cx)
        },
    );
    add(TOGGLE_REGEX, "Toggle Find Using Regex", |wb, window, cx| {
        wb.toggle_terminal_find(|q| q.regex = !q.regex, window, cx)
    });
    add(
        TOGGLE_WHOLE_WORD,
        "Toggle Find Using Whole Word",
        |wb, window, cx| wb.toggle_terminal_find(|q| q.whole_word = !q.whole_word, window, cx),
    );
}
