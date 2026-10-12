use crate::{TerminalElement, TerminalStyle};
use futures::StreamExt;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, CursorStyle, EventEmitter, FocusHandle, Focusable,
    MouseButton as GpuiButton, Pixels, Render, Subscription, Window, div, prelude::*,
};
use nv_terminal::{
    RawEvent, Terminal, TerminalEvent, TerminalSize,
    frame::{Frame, FrameOptions},
    interact::WheelAccumulator,
    links::{LinkTarget, TerminalLink},
    metrics::{CellGeometry, FontMetrics, content_size, grid_size},
    search::Match,
};
use nv_widgets::busy::{self, Unavailable};
use std::time::{Duration, Instant};

/// xterm.js's cursor blink interval (`CursorBlinkStateManager`).
pub const BLINK_INTERVAL: Duration = Duration::from_millis(600);
/// How long the scrollbar slider stays after the last wheel scroll (VS Code's scrollable
/// element `HIDE_TIMEOUT`).
pub const SLIDER_HIDE: Duration = Duration::from_millis(500);
/// How often the foreground process name (the tab title) is looked up while output arrives.
const PROCESS_POLL: Duration = Duration::from_millis(200);

/// What the view tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalViewEvent {
    Focused,
    /// The title (the foreground process, or what the program set) changed.
    TitleChanged,
    Bell,
    /// The shell exited, with its code (`None`: killed by a signal).
    Exited(Option<i32>),
    /// cmd+click on a link.
    OpenLink(LinkTarget),
}

/// The measured cell for a style at a scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measured {
    pub(crate) key: (u64, u32),
    pub(crate) geometry: CellGeometry,
    /// The unrounded character box in points.
    pub(crate) font: FontMetrics,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
}

pub struct TerminalView {
    pub(crate) terminal: Terminal,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) style: TerminalStyle,
    style_version: u64,
    pub(crate) focused: bool,
    /// The blink phase: the cursor is drawn (always true when it does not blink).
    pub(crate) blink_on: bool,
    blink_epoch: usize,
    /// The last frame's cursor blinks (the setting, or DECSCUSR).
    pub(crate) cursor_blinks: bool,
    pub(crate) measured: Option<Measured>,
    /// The element's bounds at the last frame.
    pub(crate) bounds: Option<Bounds<Pixels>>,
    pub(crate) hovered_link: Option<TerminalLink>,
    /// The find matches to paint (sorted, shared with the find widget that made them) and
    /// which of them is the current one.
    pub(crate) find_matches: std::rc::Rc<Vec<Match>>,
    pub(crate) find_current: Option<usize>,
    /// The ruler's ticks for `find_matches`.
    pub(crate) ruler_cache: std::cell::RefCell<crate::element::RulerCache>,
    /// What `hovered_link` was looked up for: the pointer's cell, the scroll position and
    /// the output generation.
    pub(crate) link_key: Option<(usize, usize, usize, u64)>,
    /// Bumped by each batch of output.
    pub(crate) content_epoch: u64,
    /// The shell's working directory, read once per output generation.
    pub(crate) link_cwd: Option<(u64, Option<std::path::PathBuf>)>,
    /// Link lookups done (tests check hovering does not repeat them).
    pub(crate) link_lookups: usize,
    /// The IME's composition.
    pub(crate) marked: Option<String>,
    pub(crate) pointer: Option<gpui::Point<Pixels>>,
    pub(crate) hovered: bool,
    pub(crate) cmd_held: bool,
    /// A left-button drag is selecting.
    pub(crate) selecting: bool,
    /// The wheel moved the view (the scrollbar shows).
    pub(crate) scrolled: bool,
    scroll_epoch: usize,
    pub(crate) wheel: WheelAccumulator,
    pub(crate) cwd: Option<std::path::PathBuf>,
    pub(crate) home: Option<std::path::PathBuf>,
    process_name: Option<String>,
    process_polled: Option<Instant>,
    /// A poll is scheduled for the end of the throttle window.
    process_poll_pending: bool,
    window: AnyWindowHandle,
    /// Frames painted (tests check that output repaints).
    pub(crate) frames: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl TerminalView {
    pub fn new(
        mut terminal: Terminal,
        style: TerminalStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        terminal.set_palette(style.palette.clone());
        let focus_handle = cx.focus_handle();
        let subs = vec![
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.focused = true;
                this.terminal.set_focused(true);
                this.restart_blink(cx);
                cx.emit(TerminalViewEvent::Focused);
                cx.notify();
            }),
            // gpui blurs on window deactivation too: an inactive window's cursor is inactive.
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.focused = false;
                this.terminal.set_focused(false);
                cx.notify();
            }),
        ];
        let mut view = Self {
            terminal,
            focus_handle,
            style,
            style_version: 0,
            focused: false,
            blink_on: true,
            blink_epoch: 0,
            cursor_blinks: false,
            measured: None,
            bounds: None,
            hovered_link: None,
            find_matches: Default::default(),
            ruler_cache: Default::default(),
            find_current: None,
            link_key: None,
            content_epoch: 0,
            link_cwd: None,
            link_lookups: 0,
            marked: None,
            pointer: None,
            hovered: false,
            cmd_held: false,
            selecting: false,
            scrolled: false,
            scroll_epoch: 0,
            wheel: WheelAccumulator::default(),
            cwd: None,
            home: None,
            process_name: None,
            process_polled: None,
            process_poll_pending: false,
            window: window.window_handle(),
            frames: 0,
            _subscriptions: subs,
        };
        view.start_pump(cx);
        view
    }

    /// Forward the terminal's events to the view (on the main thread) as they arrive.
    fn start_pump(&mut self, cx: &mut Context<Self>) {
        let Some(mut events) = self.terminal.take_events() else {
            return;
        };
        let window = self.window;
        cx.spawn(async move |this, cx| {
            while let Some(first) = events.next().await {
                let mut batch = vec![first];
                while let Ok(more) = events.try_recv() {
                    batch.push(more);
                }
                let handled = busy::update_when_free(window, &this, cx, move |this, cx| {
                    this.handle_events(batch, cx)
                })
                .await;
                if handled.is_none() {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_events(&mut self, batch: Vec<RawEvent>, cx: &mut Context<Self>) {
        let events = batch
            .into_iter()
            .filter_map(|raw| self.terminal.handle(raw))
            .collect();
        self.on_events(events, cx);
    }

    /// What the view does with the terminal's events, whether they came from a process
    /// ([`TerminalView::handle_events`]) or a test terminal ([`TerminalView::flush_events`]).
    fn on_events(&mut self, events: Vec<TerminalEvent>, cx: &mut Context<Self>) {
        let mut output = false;
        for event in events {
            match event {
                TerminalEvent::Wakeup => output = true,
                TerminalEvent::Title(_) | TerminalEvent::ResetTitle => {
                    cx.emit(TerminalViewEvent::TitleChanged)
                }
                TerminalEvent::Bell => cx.emit(TerminalViewEvent::Bell),
                TerminalEvent::ClipboardStore(text) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text))
                }
                TerminalEvent::CursorBlinkingChange => self.restart_blink(cx),
                TerminalEvent::Exited(code) => {
                    self.process_name = None;
                    cx.emit(TerminalViewEvent::Exited(code));
                }
            }
        }
        if output {
            self.output_changed(cx);
        }
        cx.notify();
    }

    /// New output: the next hover looks links up again, and an underline shown under a
    /// still pointer is checked against the new content.
    fn output_changed(&mut self, cx: &mut Context<Self>) {
        self.content_epoch += 1;
        self.poll_process(cx);
        if self.hovered_link.is_some()
            && let Some(pointer) = self.pointer
        {
            self.hover_link(pointer, cx);
        }
    }

    /// Look up the foreground process (at most every [`PROCESS_POLL`]). Output inside the
    /// window gets one more look at its end, so the title follows the last batch (quitting
    /// vim) rather than waiting for the next output.
    fn poll_process(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(since) = self
            .process_polled
            .map(|t| now.duration_since(t))
            .filter(|&d| d < PROCESS_POLL)
        {
            if !self.process_poll_pending {
                self.process_poll_pending = true;
                let window = self.window;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PROCESS_POLL - since).await;
                    busy::update_when_free(window, &this, cx, |this, cx| {
                        this.process_poll_pending = false;
                        this.process_polled = None;
                        this.poll_process(cx);
                    })
                    .await;
                })
                .detach();
            }
            return;
        }
        self.process_polled = Some(now);
        let name = self.terminal.process_name();
        if name.is_some() && name != self.process_name {
            self.process_name = name;
            cx.emit(TerminalViewEvent::TitleChanged);
        }
    }

    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// The matches the find widget found, sorted, and the index of the current one: they
    /// are painted over the text (the current one in its own colour) and as ticks beside the
    /// scrollbar. The list is shared, not copied.
    pub fn set_find_matches(
        &mut self,
        matches: std::rc::Rc<Vec<Match>>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if !std::rc::Rc::ptr_eq(&matches, &self.find_matches) || self.find_current != current {
            self.find_matches = matches;
            self.find_current = current;
            cx.notify();
        }
    }

    /// Bumped by each batch of output: what the find widget re-searches on.
    pub fn content_epoch(&self) -> u64 {
        self.content_epoch
    }

    /// The text selected in the terminal, if any.
    pub fn selection_text(&self) -> Option<String> {
        self.terminal.selection_text()
    }

    /// The matches being painted and the current one.
    pub fn find_matches(&self) -> (&[Match], Option<usize>) {
        (&self.find_matches, self.find_current)
    }

    /// Give a terminal shown before its process started (a test terminal, which records
    /// what is typed) that process's terminal: what was typed meanwhile is sent to it, as
    /// VS Code queues input until the process is ready.
    pub fn start_process(&mut self, mut terminal: Terminal, cx: &mut Context<Self>) {
        let typed = self.terminal.take_written();
        terminal.set_palette(self.style.palette.clone());
        terminal.set_focused(self.focused);
        terminal.resize(self.terminal.size());
        self.terminal = terminal;
        self.terminal.write(typed);
        self.start_pump(cx);
        self.output_changed(cx);
    }

    /// Change the terminal (tests feed a test terminal through this); repaints.
    pub fn update_terminal<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Terminal) -> R,
    ) -> R {
        let r = f(&mut self.terminal);
        self.output_changed(cx);
        cx.notify();
        r
    }

    /// Handle events the pump has not delivered yet (it delivers a test terminal's too, so
    /// tests go through [`TerminalView::handle_events`] like a process's output does).
    pub fn flush_events(&mut self, cx: &mut Context<Self>) {
        let events = self.terminal.poll_events();
        self.on_events(events, cx);
    }

    /// The title VS Code shows by default (`${process}`): the program's OSC title, else the
    /// foreground process.
    pub fn title(&self) -> Option<String> {
        self.terminal
            .title()
            .map(str::to_string)
            .or_else(|| self.process_name.clone())
    }

    pub fn style(&self) -> &TerminalStyle {
        &self.style
    }

    pub fn set_style(&mut self, style: TerminalStyle, cx: &mut Context<Self>) {
        if style != self.style {
            self.terminal.set_palette(style.palette.clone());
            self.style = style;
            self.style_version += 1;
            self.measured = None;
            self.restart_blink(cx);
            cx.notify();
        }
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// The cell size and grid, measured at the last frame.
    pub fn geometry(&self) -> Option<CellGeometry> {
        self.measured.map(|m| m.geometry)
    }

    pub fn last_bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds
    }

    /// The cursor is in its visible blink phase.
    pub fn blink_on(&self) -> bool {
        self.blink_on
    }

    pub fn frames_painted(&self) -> usize {
        self.frames
    }

    /// The scrollbar slider shows: the pointer is over the terminal, the wheel scrolled it
    /// less than [`SLIDER_HIDE`] ago, or a drag is selecting.
    pub fn slider_shown(&self) -> bool {
        self.hovered || self.scrolled || self.selecting
    }

    /// The wheel scrolled: show the slider until [`SLIDER_HIDE`] after the last scroll.
    pub(crate) fn scrolled_now(&mut self, cx: &mut Context<Self>) {
        self.scrolled = true;
        self.scroll_epoch += 1;
        let (epoch, window) = (self.scroll_epoch, self.window);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLIDER_HIDE).await;
            busy::update_when_free(window, &this, cx, move |this, cx| {
                if this.scroll_epoch == epoch {
                    this.scrolled = false;
                    cx.notify();
                }
            })
            .await;
        })
        .detach();
    }

    pub fn link_lookups(&self) -> usize {
        self.link_lookups
    }

    pub fn hovered_link(&self) -> Option<&TerminalLink> {
        self.hovered_link.as_ref()
    }

    pub(crate) fn frame_options(&self) -> FrameOptions {
        FrameOptions {
            focused: self.focused,
            ..self.style.frame
        }
    }

    /// Measure the font (once per style and scale factor), like xterm.js's
    /// `CharSizeService`: the advance of `W` and ascent + descent.
    pub(crate) fn measure(&mut self, window: &mut Window) -> Measured {
        let scale = window.scale_factor();
        let key = (self.style_version, scale.to_bits());
        if let Some(m) = self.measured.filter(|m| m.key == key) {
            return m;
        }
        let ts = window.text_system();
        let font_id = ts.resolve_font(&crate::element::cell_font(&self.style, false, false));
        let size = self.style.font_size;
        let width = ts
            .advance(font_id, size, 'W')
            .map(|s| s.width.as_f32())
            .unwrap_or(size.as_f32() * 0.6);
        let ascent = ts.ascent(font_id, size).as_f32();
        let descent = ts.descent(font_id, size).as_f32().abs();
        let font = FontMetrics {
            char_width: width,
            char_height: ascent + descent,
        };
        let geometry = CellGeometry::new(
            font,
            scale,
            self.style.line_height,
            self.style.letter_spacing,
        );
        let m = Measured {
            key,
            geometry,
            font,
            ascent,
            descent,
        };
        self.measured = Some(m);
        m
    }

    /// Fit the grid to `bounds` (the pane) and resize the terminal and its PTY if it changed.
    pub(crate) fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Frame {
        let m = self.measure(window);
        let (w, h) = content_size(bounds.size.width.as_f32(), bounds.size.height.as_f32());
        let (cols, rows) = grid_size(
            m.font,
            m.geometry.scale,
            self.style.line_height,
            self.style.letter_spacing,
            w,
            h,
        );
        let size = TerminalSize {
            cols,
            rows,
            cell_width: m.geometry.cell_width_pt(),
            cell_height: m.geometry.cell_height_pt(),
        };
        self.terminal.resize(size);
        self.bounds = Some(bounds);
        let frame = self.terminal.frame(self.frame_options());
        self.cursor_blinks = frame.cursor.is_some_and(|c| c.blinking);
        frame
    }

    // ---- blink ----------------------------------------------------------------------------

    /// Show the cursor and start blinking again (focus, typing, a blink mode change).
    pub(crate) fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_on = true;
        self.blink_epoch += 1;
        if !self.focused {
            return;
        }
        let (epoch, window) = (self.blink_epoch, self.window);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let keep = busy::try_update(window, &this, cx, |this, cx| {
                    if this.blink_epoch != epoch || !this.focused {
                        return false;
                    }
                    if this.cursor_blinks {
                        this.blink_on = !this.blink_on;
                        cx.notify();
                    } else if !this.blink_on {
                        this.blink_on = true;
                        cx.notify();
                    }
                    true
                });
                if matches!(keep, Ok(false) | Err(Unavailable::Gone)) {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // cmd over a link shows the hand, like xterm.js's linkifier.
        let cursor = if self.cmd_held && self.hovered_link.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        div()
            .id("terminal")
            .track_focus(&self.focus_handle)
            .cursor(cursor)
            .size_full()
            .bg(self.style.background())
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(GpuiButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(GpuiButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(GpuiButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_hover(cx.listener(Self::on_hover))
            .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
            .child(TerminalElement::new(cx.entity()))
    }
}
