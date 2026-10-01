//! The pointer: selection (xterm.js `SelectionService`), mouse reporting to programs that
//! track it, the wheel, and links (hover underline, cmd+click opens).
use crate::{TerminalView, TerminalViewEvent, element::content_origin};
use gpui::{
    Context, Modifiers, ModifiersChangedEvent, MouseButton as GpuiButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollWheelEvent, Window, px,
};
use nv_terminal::interact::{
    CellPoint, MouseAction, MouseButton, MouseModifiers, MouseReport, SelectionKind,
};

fn mods(m: &Modifiers) -> MouseModifiers {
    MouseModifiers {
        shift: m.shift,
        alt: m.alt,
        ctrl: m.control,
    }
}

fn button(b: GpuiButton) -> Option<MouseButton> {
    match b {
        GpuiButton::Left => Some(MouseButton::Left),
        GpuiButton::Middle => Some(MouseButton::Middle),
        GpuiButton::Right => Some(MouseButton::Right),
        _ => None,
    }
}

impl TerminalView {
    /// The cell under a window position (clamped to the grid).
    pub fn cell_at(&self, position: Point<Pixels>) -> Option<CellPoint> {
        let bounds = self.bounds?;
        let g = self.measured?.geometry;
        let origin = content_origin(bounds);
        let size = self.terminal.size();
        let x = (position.x - origin.x).as_f32().max(0.0) / g.cell_width_pt();
        let y = (position.y - origin.y).as_f32().max(0.0) / g.cell_height_pt();
        let col = (x.floor() as usize).min(size.cols.saturating_sub(1) as usize);
        let row = (y.floor() as usize).min(size.rows.saturating_sub(1) as usize);
        Some(CellPoint {
            row,
            col,
            right_half: x.fract() >= 0.5 || x.floor() as usize > col,
        })
    }

    /// The program gets the mouse when it tracks it (on macOS nothing forces a selection:
    /// `macOptionClickForcesSelection` is off).
    fn mouse_reported(&self) -> bool {
        self.terminal
            .mode()
            .intersects(nv_terminal::alacritty_terminal::term::TermMode::MOUSE_MODE)
    }

    pub(crate) fn on_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some(at) = self.cell_at(ev.position) else {
            return;
        };
        if self.mouse_reported() {
            if let Some(b) = button(ev.button) {
                self.terminal.report_mouse(MouseReport {
                    button: Some(b),
                    action: MouseAction::Press,
                    row: at.row,
                    col: at.col,
                    mods: mods(&ev.modifiers),
                });
            }
            return;
        }
        if ev.button != GpuiButton::Left {
            return;
        }
        if ev.modifiers.platform
            && let Some(link) = self.link_under(ev.position)
        {
            cx.emit(TerminalViewEvent::OpenLink(link.target));
            return;
        }
        if ev.modifiers.shift && self.terminal.has_selection() {
            self.terminal.update_selection(at);
        } else {
            let kind = match (ev.click_count, ev.modifiers.alt) {
                (_, true) => SelectionKind::Column,
                (2, _) => SelectionKind::Word,
                (n, _) if n >= 3 => SelectionKind::Line,
                _ => SelectionKind::Simple,
            };
            self.terminal.start_selection(kind, at);
        }
        self.selecting = true;
        cx.notify();
    }

    pub(crate) fn on_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer = Some(ev.position);
        self.cmd_held = ev.modifiers.platform;
        if self.selecting && ev.pressed_button == Some(GpuiButton::Left) {
            self.drag_to(ev.position, cx);
            return;
        }
        if self.mouse_reported()
            && let Some(at) = self.cell_at(ev.position)
        {
            self.terminal.report_mouse(MouseReport {
                button: ev.pressed_button.and_then(button),
                action: MouseAction::Move,
                row: at.row,
                col: at.col,
                mods: mods(&ev.modifiers),
            });
        }
        self.hover_link(ev.position, cx);
    }

    /// Underline the link under `position`, looked up again only when the pointer's cell,
    /// the scroll position or the content changed.
    pub(crate) fn hover_link(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let key = self.cell_at(position).map(|at| {
            let offset = self.terminal.display_offset();
            (at.row, at.col, offset, self.content_epoch)
        });
        if key.is_some() && key == self.link_key {
            return;
        }
        self.link_key = key;
        let link = self.link_under(position);
        if link != self.hovered_link {
            self.hovered_link = link;
            cx.notify();
        }
    }

    /// A drag, which may be outside the view: extend the selection.
    pub(crate) fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        // Above or below the grid, the view scrolls (xterm.js `_dragScrollAmount`).
        if let Some(bounds) = self.bounds {
            if position.y < bounds.origin.y {
                self.terminal.scroll_lines(1);
            } else if position.y > bounds.bottom() {
                self.terminal.scroll_lines(-1);
            }
        }
        if let Some(at) = self.cell_at(position) {
            self.terminal.update_selection(at);
            cx.notify();
        }
    }

    pub(crate) fn on_mouse_up(
        &mut self,
        ev: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mouse_reported() && !self.selecting {
            // Window-wide: only releases over the terminal are the program's.
            let inside = self.bounds.is_some_and(|b| b.contains(&ev.position));
            if let (true, Some(at), Some(b)) =
                (inside, self.cell_at(ev.position), button(ev.button))
            {
                self.terminal.report_mouse(MouseReport {
                    button: Some(b),
                    action: MouseAction::Release,
                    row: at.row,
                    col: at.col,
                    mods: mods(&ev.modifiers),
                });
            }
            return;
        }
        self.end_drag(cx);
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.selecting) {
            return;
        }
        if !self.terminal.has_selection() {
            self.terminal.clear_selection();
        } else if self.style.behavior.copy_on_selection {
            self.copy_selection(cx);
        }
        cx.notify();
    }

    pub(crate) fn on_scroll(
        &mut self,
        ev: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.measured.map(|m| m.geometry) else {
            return;
        };
        let ch = px(g.cell_height_pt());
        let delta = ev.delta.pixel_delta(ch).y.as_f32();
        let b = self.style.behavior;
        let fast = |on: bool| on.then_some(b.fast_wheel_sensitivity);
        // xterm.js speeds up a wheel sent to the program with alt or ctrl; VS Code's
        // scrollbar, which scrolls the history, only with alt.
        let held = ev.modifiers;
        let lines = if self.terminal.wheel_reports() {
            self.wheel.report_lines(
                delta,
                ch.as_f32(),
                b.wheel_sensitivity,
                fast(held.alt || held.control),
            )
        } else {
            self.wheel
                .lines(delta, ch.as_f32(), b.wheel_sensitivity, fast(held.alt))
        };
        if lines == 0 {
            return;
        }
        let at = self
            .cell_at(ev.position)
            .unwrap_or(nv_terminal::interact::CellPoint {
                row: 0,
                col: 0,
                right_half: false,
            });
        self.terminal.wheel(lines, at, mods(&ev.modifiers));
        self.scrolled_now(cx);
        cx.notify();
    }

    pub(crate) fn on_modifiers_changed(
        &mut self,
        ev: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cmd_held != ev.modifiers.platform {
            self.cmd_held = ev.modifiers.platform;
            cx.notify();
        }
    }

    /// The link under a window position, resolved against the shell's working directory
    /// (else the one it started in).
    pub fn link_under(
        &mut self,
        position: Point<Pixels>,
    ) -> Option<nv_terminal::links::TerminalLink> {
        let at = self.cell_at(position)?;
        self.link_lookups += 1;
        // The shell's folder changes only with output: read it once per output generation.
        let cwd = match &self.link_cwd {
            Some((epoch, cwd)) if *epoch == self.content_epoch => cwd.clone(),
            _ => {
                let cwd = self.terminal.process_cwd().or_else(|| self.cwd.clone());
                self.link_cwd = Some((self.content_epoch, cwd.clone()));
                cwd
            }
        };
        self.terminal
            .link_at(at, cwd.as_deref(), self.home.as_deref())
    }

    /// The folder relative links resolve against when the shell's cannot be read, and the
    /// home directory for `~`.
    pub fn set_link_roots(
        &mut self,
        cwd: Option<std::path::PathBuf>,
        home: Option<std::path::PathBuf>,
    ) {
        self.cwd = cwd;
        self.home = home;
        self.link_cwd = None;
        self.link_key = None;
    }

    pub(crate) fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        self.hovered = *hovered;
        if !*hovered {
            self.hovered_link = None;
            self.link_key = None;
        }
        cx.notify();
    }
}
