//! VS Code's find widget (`findWidget.ts`, `findWidget.css`): an overlay at the editor's
//! top right with the find input (Match Case, Match Whole Word, Use Regular Expression),
//! the match count, Previous Match, Next Match, Find in Selection and Close, and under the
//! chevron the replace input (Preserve Case) with Replace and Replace All. The editor's
//! [`nv_editor::FindState`] is the model; the inputs mirror it.
use crate::{EditorView, style::FindStyle};
use gpui::{
    AnyElement, BoxShadow, ClickEvent, Context, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent,
    Subscription, Window, div, point, prelude::*, px,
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
pub const PADDING_LEFT: f32 = 9.;
pub const PADDING_RIGHT: f32 = 4.;
pub const PART_MARGIN_LEFT: f32 = 17.;
pub const PART_MARGIN_RIGHT: f32 = 25.;
pub const PART_MARGIN_TOP: f32 = 3.;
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
/// `qut`: the width of the match count, which the narrow tiers measure against.
const MATCHES_COUNT_WIDTH_TIER: f32 = 69.;
/// `.narrow-find-widget { max-width: 257px }` and `.collapsed-find-widget { max-width: 170px }`.
const NARROW_WIDGET_WIDTH: f32 = 257.;
const COLLAPSED_WIDGET_WIDTH: f32 = 170.;
/// `max-width: ${editor width - 28 - minimap width - 15}px` outside the narrow tiers.
const WIDGET_MARGIN_LEFT_OF_EDITOR: f32 = 28. + 15.;
const FIND_INPUT_MIN_WIDTH: f32 = 40.;

/// How much of the widget fits (`_tryUpdateWidgetWidth`): `i` is the editor's width, `n`
/// its minimap's.
///   - reduced, `419 + 28 + n >= i`: the match count is hidden;
///   - narrow, `419 + 28 + n - 69 >= i`: the widget is 257px wide at most;
///   - collapsed, `419 + 28 + n - 69 >= i + 50`: 170px at most, Previous, Next, Replace,
///     Replace All and the find input's toggles are hidden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindTier {
    pub reduced: bool,
    pub narrow: bool,
    pub collapsed: bool,
}

impl FindTier {
    pub fn of(editor_width: f32, minimap_width: f32) -> Self {
        let full = FIND_WIDGET_WIDTH + 28. + minimap_width;
        FindTier {
            reduced: full >= editor_width,
            narrow: full - MATCHES_COUNT_WIDTH_TIER >= editor_width,
            collapsed: full - MATCHES_COUNT_WIDTH_TIER >= editor_width + 50.,
        }
    }

    /// The widget's width in an editor `editor_width` wide.
    pub fn width(self, editor_width: f32, minimap_width: f32) -> f32 {
        if self.collapsed {
            COLLAPSED_WIDGET_WIDTH
        } else if self.narrow {
            NARROW_WIDGET_WIDTH
        } else {
            (editor_width - WIDGET_MARGIN_LEFT_OF_EDITOR - minimap_width).min(FIND_WIDGET_WIDTH)
        }
    }
}
/// `.matchesCount { margin-left: 3px; padding: 2px 0 0 2px }`, `MAX_MATCHES_COUNT_WIDTH`.
pub const COUNT_MARGIN: f32 = 3.;
pub const COUNT_MIN_WIDTH: f32 = 69.;
/// `.button { width: 16px; height: 16px; padding: 3px; margin-left: 3px; border-radius: 5px }`.
pub const BUTTON_SIZE: f32 = 22.;
pub const BUTTON_MARGIN: f32 = 3.;
pub const BUTTON_RADIUS: f32 = 5.;
/// `.button.toggle { width: 18px }`.
pub const TOGGLE_REPLACE_WIDTH: f32 = 18.;
/// `.monaco-custom-toggle`: 20 × 20, 2px apart, 3px radius.
pub const OPTION_SIZE: f32 = 20.;
pub const OPTION_GAP: f32 = 2.;
pub const OPTION_RADIUS: f32 = 3.;
pub const CORNER_RADIUS_LARGE: f32 = 8.;
pub const CORNER_RADIUS_SMALL: f32 = 4.;

pub const FIND_PLACEHOLDER: &str = "Find";
pub const REPLACE_PLACEHOLDER: &str = "Replace";

/// How long typing in the find input must pause before a search on the backtracking
/// engine runs (VS Code's `SEARCH_START_DELAY`): each such search may cost up to its
/// budget on the UI thread, so it should not run per keystroke. Other searches run as you
/// type.
pub const FIND_ON_TYPE_DELAY: std::time::Duration = std::time::Duration::from_millis(240);

/// The widget's toggles and buttons with focus handles, in the bundle's DOM order (the
/// chevron first, then the find input, its toggles and actions, Close, and the replace
/// row): id, the command Enter or Space runs, and whether it belongs to the replace row.
/// The chevron and Close run their own code.
const CONTROLS: [(&str, &str, bool); 11] = [
    ("find-toggle-replace", "", false),
    ("find-match-case", "toggleFindCaseSensitive", false),
    ("find-whole-word", "toggleFindWholeWord", false),
    ("find-regex", "toggleFindRegex", false),
    (
        "find-previous",
        "editor.action.previousMatchFindAction",
        false,
    ),
    ("find-next", "editor.action.nextMatchFindAction", false),
    ("find-in-selection", "toggleFindInSelection", false),
    ("find-close", "", false),
    ("find-preserve-case", "togglePreserveCase", true),
    ("find-replace", "editor.action.replaceOne", true),
    ("find-replace-all", "editor.action.replaceAll", true),
];

pub(crate) struct FindWidget {
    pub find: Entity<TextInput>,
    /// A focus handle for each of [`CONTROLS`]: Tab reaches them.
    controls: Vec<(&'static str, FocusHandle)>,
    /// One of the controls has the focus (not an input).
    control_focused: bool,
    /// The tier of the last frame (see [`FindTier`]): what is hidden is out of the Tab order.
    tier: FindTier,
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
        let controls: Vec<(&'static str, FocusHandle)> = CONTROLS
            .iter()
            .map(|(id, ..)| (*id, cx.focus_handle()))
            .collect();
        let mut subs = Vec::new();
        for (_, handle) in &controls {
            subs.push(cx.on_focus(handle, window, |view, window, cx| {
                view.control_focus_moved(window, cx)
            }));
            subs.push(cx.on_blur(handle, window, |view, window, cx| {
                view.control_focus_moved(window, cx)
            }));
        }
        subs.extend([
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
        ]);
        Self {
            find,
            controls,
            control_focused: false,
            tier: FindTier::default(),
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
    pub(crate) fn controls(&self) -> &[(&'static str, FocusHandle)] {
        &self.controls
    }

    /// The inputs take the find style's colours (a theme switch).
    pub fn set_style(&self, style: &FindStyle, cx: &mut gpui::App) {
        let st = input_style(style);
        for input in [&self.find, &self.replace] {
            input.update(cx, |i, cx| i.set_style(st, cx));
        }
    }
}

/// Where in an [`EditorView`] the focus is: its text, the find input, the replace input or
/// a toggle or button of the find widget.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FocusParts {
    pub text: bool,
    pub find: bool,
    pub replace: bool,
    pub control: bool,
}

impl FocusParts {
    pub fn any(self) -> bool {
        self.text || self.find || self.replace || self.control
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
        cx.emit(crate::EditorEvent::WidgetFocusMoved);
        cx.notify();
    }

    /// A toggle or button of the widget took or lost the focus.
    fn control_focus_moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.find_widget.control_focused = self
            .find_widget
            .controls
            .iter()
            .any(|(_, h)| h.is_focused(window));
        self.track_widget_focus(window, cx);
        cx.emit(crate::EditorEvent::WidgetFocusMoved);
        cx.notify();
    }

    /// The id of the toggle or button of the find widget that has the focus. For tests.
    #[doc(hidden)]
    pub fn focused_find_control(&self, window: &Window) -> Option<&'static str> {
        self.find_widget
            .controls
            .iter()
            .find(|(_, h)| h.is_focused(window))
            .map(|(id, _)| *id)
    }

    /// Tab and Shift+Tab follow the bundle's key handlers of the two inputs and the DOM
    /// order elsewhere, without wrapping; Cmd+Down in an input returns to the text; Enter and
    /// Space press a control.
    fn on_find_widget_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        let focused = self
            .find_widget
            .controls
            .iter()
            .find(|(_, h)| h.is_focused(window))
            .map(|(id, _)| *id);
        if let (Some(id), "enter" | "space", false) = (focused, key, m.modified()) {
            match id {
                "find-toggle-replace" => self.toggle_replace_row(window, cx),
                "find-close" => self.close_find_widget(window, cx),
                _ => {
                    if let Some((_, command, _)) = CONTROLS.iter().find(|(i, ..)| *i == id) {
                        self.find_command(command, window, cx);
                    }
                }
            }
            cx.stop_propagation();
            return;
        }
        // Both inputs: `if(e.equals(2066)){this._codeEditor.focus(),e.preventDefault();return}`,
        // 2066 being CtrlCmd + DownArrow.
        let in_input = self.find_widget.find.focus_handle(cx).is_focused(window)
            || self.find_widget.replace.focus_handle(cx).is_focused(window);
        if key == "down" && in_input && m.platform && !m.shift && !m.alt && !m.control {
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
            return;
        }
        if key != "tab" || m.control || m.alt || m.platform {
            return;
        }
        let replace_row = self.editor.find_state().replace_revealed;
        let has_matches = self.editor.find_match_info().count > 0;
        let tier = self.find_widget.tier;
        let handle = |id: &str| {
            self.find_widget
                .controls
                .iter()
                .find(|(i, _)| *i == id)
                .map(|(_, h)| h.clone())
        };
        // The bundle's DOM order; what the width hides, and a disabled button, is skipped.
        let mut order: Vec<FocusHandle> = Vec::new();
        order.extend(handle("find-toggle-replace"));
        order.push(self.find_widget.find.focus_handle(cx));
        if !tier.collapsed {
            for id in ["find-match-case", "find-whole-word", "find-regex"] {
                order.extend(handle(id));
            }
        }
        if !tier.collapsed && has_matches {
            for id in ["find-previous", "find-next"] {
                order.extend(handle(id));
            }
        }
        order.extend(handle("find-in-selection"));
        order.extend(handle("find-close"));
        if replace_row {
            order.push(self.find_widget.replace.focus_handle(cx));
            order.extend(handle("find-preserve-case"));
            if !tier.collapsed && has_matches {
                for id in ["find-replace", "find-replace-all"] {
                    order.extend(handle(id));
                }
            }
        }
        let find = self.find_widget.find.focus_handle(cx);
        let replace = self.find_widget.replace.focus_handle(cx);
        let case = handle("find-match-case").filter(|_| !tier.collapsed);
        let at = order.iter().position(|h| h.is_focused(window));
        // The bundle's handlers for the two inputs; everything else is the browser's Tab
        // order, which is the DOM order and does not wrap:
        //   _onFindInputKeyDown:    Tab -> this._isReplaceVisible ? this._replaceInput.focus()
        //                                  : this._findInput.focusOnCaseSensitive()
        //   _onReplaceInputKeyDown: Tab -> this._findInput.focusOnCaseSensitive()
        //                           Shift+Tab -> this._findInput.focus()
        // (focusing a toggle the width hides does nothing, so the focus stays).
        let target = if find.is_focused(window) && !m.shift {
            Some(if replace_row { Some(replace) } else { case })
        } else if replace.is_focused(window) {
            Some(if m.shift { Some(find) } else { case })
        } else {
            None
        };
        match target {
            Some(Some(h)) => window.focus(&h, cx),
            Some(None) => {}
            None => match (at, m.shift) {
                (None, _) => window.focus(&order[0], cx),
                (Some(i), false) if i + 1 < order.len() => window.focus(&order[i + 1], cx),
                (Some(i), true) if i > 0 => window.focus(&order[i - 1], cx),
                // Past either end the focus leaves the widget.
                _ => window.focus(&self.focus_handle, cx),
            },
        }
        cx.stop_propagation();
    }

    /// The chevron: show or hide the replace row, focusing its input or the find input.
    fn toggle_replace_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revealed = !self.editor.find_state().replace_revealed;
        self.editor.set_find_replace_revealed(revealed);
        let target = if revealed {
            self.find_widget.replace.focus_handle(cx)
        } else {
            self.find_widget.find.focus_handle(cx)
        };
        window.focus(&target, cx);
        cx.notify();
    }

    /// The close button: hide the widget and give the focus back to the text.
    fn close_find_widget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_command("closeFindWidget", &Args::default(), cx);
        window.focus(&self.focus_handle, cx);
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
        self.focus_parts().any()
    }

    /// [`Self::contains_focus`] read from `window` now, not from the flags the last frame
    /// set: the text, the find and replace inputs, or a control of the widget has the focus.
    /// For what runs before the frame that follows a `window.focus(..)` (a mouse handler, a
    /// deferred command). False while the window is inactive, as the flags are.
    pub fn contains_focus_in(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus_parts_in(window, cx).any()
    }

    /// Which part of the view has the focus, by the flags the last frame's focus events set.
    pub(crate) fn focus_parts(&self) -> FocusParts {
        let w = &self.find_widget;
        FocusParts {
            text: self.focused,
            find: w.find_focused,
            replace: w.replace_focused,
            control: w.control_focused,
        }
    }

    /// [`Self::focus_parts`] read from `window` now.
    pub(crate) fn focus_parts_in(&self, window: &Window, cx: &gpui::App) -> FocusParts {
        // gpui blurs every view of a window that loses activation (an empty focus path), but
        // `window.focus` still names the view: the cached flags say "not focused" then.
        if !window.is_window_active() {
            return FocusParts::default();
        }
        self.window_focus_parts(window, cx)
    }

    /// Which part of the view `window.focus` names, whether or not the window is active yet.
    pub(crate) fn window_focus_parts(&self, window: &Window, cx: &gpui::App) -> FocusParts {
        let w = &self.find_widget;
        let has = |input: &Entity<TextInput>| {
            gpui::Focusable::focus_handle(input.read(cx), cx).contains_focused(window, cx)
        };
        FocusParts {
            text: self.focus_handle.contains_focused(window, cx),
            find: has(&w.find),
            replace: has(&w.replace),
            control: w.controls.iter().any(|(_, h)| h.is_focused(window)),
        }
    }

    /// The find box, for a test that looks at its caret.
    #[doc(hidden)]
    pub fn find_input_for_test(&self) -> gpui::Entity<nv_widgets::TextInput> {
        self.find_widget.find.clone()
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
        // The boxes are one line: a text with line breaks shows folded, and that is "in sync".
        if find.read(cx).text() != nv_widgets::text_input::fold_line_breaks(&state.search) {
            find.update(cx, |i, cx| i.set_text(state.search.clone(), cx));
        }
        if replace.read(cx).text() != nv_widgets::text_input::fold_line_breaks(&state.replace) {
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
        let in_widget = self.find_widget.find_focused
            || self.find_widget.replace_focused
            || self.find_widget.control_focused;
        if !state.revealed && in_widget {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// Find as you type; a pattern for the backtracking engine waits for typing to pause.
    fn find_input_changed(&mut self, text: String, cx: &mut Context<Self>) {
        // The box is one line, so a search with line breaks (a multi-line selection seeded it)
        // shows folded, and the fold is what `set_text` reports back: that is no edit, and the
        // search keeps its line breaks.
        let search = &self.editor.find_state().search;
        if *search != text && nv_widgets::text_input::fold_line_breaks(search) == text {
            return;
        }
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
        let minimap = self.minimap_width();
        let (tier, widget_width) = match self.last_bounds() {
            Some(b) => {
                let i = b.size.width.as_f32();
                let tier = FindTier::of(i, minimap);
                (tier, tier.width(i, minimap))
            }
            None => (FindTier::default(), FIND_WIDGET_WIDTH),
        };
        self.find_widget.tier = tier;
        let show_count = !tier.reduced;
        let show_steps = !tier.collapsed;
        let mut freed = 0.;
        if !show_count {
            freed += COUNT_MARGIN + COUNT_MIN_WIDTH;
        }
        if !show_steps {
            freed += 2. * (BUTTON_MARGIN + BUTTON_SIZE);
        }
        let input_width = (widget_width - (FIND_WIDGET_WIDTH - FIND_INPUT_WIDTH) + freed)
            .max(FIND_INPUT_MIN_WIDTH);
        let s = self.style.find.clone();
        let has_matches = info.count > 0;
        let handles = self.find_widget.controls.clone();
        let handle_of = move |id: &str| handles.iter().find(|(i, _)| *i == id).unwrap().1.clone();
        let button = |id: &'static str, i: Icon, enabled: bool, command: &'static str| {
            div()
                .id(id)
                .track_focus(&handle_of(id))
                // A click presses it; focus stays where it was (Tab reaches it).
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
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
                .track_focus(&handle_of(id))
                // A click presses it; focus stays where it was (Tab reaches it).
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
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
                .w(px(input_width))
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
                    .w(px(input_width))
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
                // Collapsed: `.find-part .monaco-findInput .controls { display: none }`.
                if tier.collapsed {
                    Vec::new()
                } else {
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
                    ]
                },
            ))
            .children(show_count.then(|| {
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
                    .child(info.label())
            }))
            .children(show_steps.then(|| {
                button(
                    "find-previous",
                    Icon::ArrowUp,
                    has_matches,
                    "editor.action.previousMatchFindAction",
                )
            }))
            .children(show_steps.then(|| {
                button(
                    "find-next",
                    Icon::ArrowDown,
                    has_matches,
                    "editor.action.nextMatchFindAction",
                )
            }))
            .child({
                option(
                    "find-in-selection",
                    Icon::Selection,
                    state.scope.is_some(),
                    "toggleFindInSelection",
                )
                .size(px(BUTTON_SIZE))
                .ml(px(BUTTON_MARGIN))
                .rounded(px(BUTTON_RADIUS))
            });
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
                .children((!tier.collapsed).then(|| {
                    button(
                        "find-replace",
                        Icon::Replace,
                        has_matches,
                        "editor.action.replaceOne",
                    )
                }))
                .children((!tier.collapsed).then(|| {
                    button(
                        "find-replace-all",
                        Icon::ReplaceAll,
                        has_matches,
                        "editor.action.replaceAll",
                    )
                }))
        });
        let toggle_replace = div()
            .id("find-toggle-replace")
            .track_focus(&handle_of("find-toggle-replace"))
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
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
            .on_click(
                cx.listener(|v, _: &ClickEvent, window, cx| v.toggle_replace_row(window, cx)),
            );
        let close = div()
            .id("find-close")
            .track_focus(&handle_of("find-close"))
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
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
            .on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.close_find_widget(window, cx)));
        Some(
            div()
                .id("find-widget")
                .debug_selector(|| "find-widget".into())
                .occlude()
                .absolute()
                .top(px(FIND_WIDGET_TOP))
                .right(px(right))
                .w(px(widget_width))
                .overflow_hidden()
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
                .on_key_down(cx.listener(|v, ev: &KeyDownEvent, window, cx| {
                    v.on_find_widget_key(ev, window, cx)
                }))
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
