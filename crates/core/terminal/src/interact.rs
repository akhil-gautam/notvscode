//! Selection, scrolling, the mouse wheel, mouse reporting and focus reporting: what
//! xterm.js's `SelectionService`, `Viewport` and `CoreMouseService` do with pointer input.
use crate::Terminal;
use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, cell::Cell},
};

/// How a drag selects: a click, a double click (words), a triple click (lines), or an
/// option-drag (a rectangle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Simple,
    Word,
    Line,
    Column,
}

/// A position under the pointer: a viewport cell and which half of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPoint {
    pub row: usize,
    pub col: usize,
    /// The pointer is in the cell's right half.
    pub right_half: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    /// Motion, with the button held (`None`: no button, for any-motion tracking).
    Move,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseModifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// One mouse event for a program that turned on mouse tracking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseReport {
    pub button: Option<MouseButton>,
    pub action: MouseAction,
    pub row: usize,
    pub col: usize,
    pub mods: MouseModifiers,
}

/// The bytes a program in `mode` gets for `report` (`None`: it did not ask for this event).
/// SGR (`CSI < b ; x ; y M/m`) when mode 1006 is on, else the X10 encoding, which cannot
/// address beyond column/row 223.
pub fn encode_mouse(mode: TermMode, report: MouseReport) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    if report.action == MouseAction::Move {
        let wanted = mode.contains(TermMode::MOUSE_MOTION)
            || (mode.contains(TermMode::MOUSE_DRAG) && report.button.is_some());
        if !wanted {
            return None;
        }
    }
    let wheel = matches!(
        report.button,
        Some(MouseButton::WheelUp | MouseButton::WheelDown)
    );
    if wheel && report.action == MouseAction::Release {
        return None;
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let mut code: u32 = match report.button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
        None => 3,
    };
    if report.action == MouseAction::Release && !sgr {
        code = 3;
    }
    if report.action == MouseAction::Move {
        code += 32;
    }
    if report.mods.shift {
        code += 4;
    }
    if report.mods.alt {
        code += 8;
    }
    if report.mods.ctrl {
        code += 16;
    }
    let (x, y) = (report.col + 1, report.row + 1);
    if sgr {
        let end = if report.action == MouseAction::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }
    if x > 223 || y > 223 {
        return None;
    }
    Some(vec![
        0x1b,
        b'[',
        b'M',
        (code + 32) as u8,
        (x + 32) as u8,
        (y + 32) as u8,
    ])
}

/// Turns wheel deltas into whole lines, keeping the remainder (xterm.js
/// `Viewport.getLinesScrolled`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelAccumulator {
    partial: f32,
}

impl WheelAccumulator {
    /// Lines for a delta of `pixels` (positive: content moves down, i.e. scroll up into
    /// history) with `cell_height` rows, scaled by `terminal.integrated.
    /// mouseWheelScrollSensitivity` (and `fastScrollSensitivity` when `fast`, option held).
    pub fn lines(
        &mut self,
        pixels: f32,
        cell_height: f32,
        sensitivity: f32,
        fast: Option<f32>,
    ) -> i32 {
        if !pixels.is_finite() || cell_height <= 0.0 {
            return 0;
        }
        self.add(pixels * sensitivity * fast.unwrap_or(1.0) / cell_height)
    }

    /// [`WheelAccumulator::lines`] for a wheel that is reported to the program or sent as
    /// arrows (xterm.js `_consumeWheelEvent`): a delta under 50 pixels counts ×0.3.
    pub fn report_lines(
        &mut self,
        pixels: f32,
        cell_height: f32,
        sensitivity: f32,
        fast: Option<f32>,
    ) -> i32 {
        if !pixels.is_finite() || cell_height <= 0.0 {
            return 0;
        }
        let damping = if pixels.abs() < 50.0 { 0.3 } else { 1.0 };
        self.add(pixels * damping * sensitivity * fast.unwrap_or(1.0) / cell_height)
    }

    fn add(&mut self, amount: f32) -> i32 {
        if !amount.is_finite() {
            return 0;
        }
        self.partial += amount;
        let whole = self.partial.trunc();
        self.partial -= whole;
        whole.clamp(-10_000.0, 10_000.0) as i32
    }

    pub fn reset(&mut self) {
        self.partial = 0.0;
    }
}

impl Terminal {
    fn grid_point(&self, p: CellPoint) -> (Point, Side) {
        self.with_term(|term| {
            let offset = term.grid().display_offset() as i32;
            let rows = term.screen_lines().saturating_sub(1);
            let cols = term.columns().saturating_sub(1);
            let point = Point::new(
                Line(p.row.min(rows) as i32 - offset),
                Column(p.col.min(cols)),
            );
            let side = if p.right_half {
                Side::Right
            } else {
                Side::Left
            };
            (point, side)
        })
    }

    /// Start selecting at `p` (a mouse down).
    pub fn start_selection(&mut self, kind: SelectionKind, p: CellPoint) {
        let (point, side) = self.grid_point(p);
        let ty = match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Word => SelectionType::Semantic,
            SelectionKind::Line => SelectionType::Lines,
            SelectionKind::Column => SelectionType::Block,
        };
        self.with_term_mut(|term| term.selection = Some(Selection::new(ty, point, side)));
    }

    /// Extend the selection to `p` (a drag, or a shift-click).
    pub fn update_selection(&mut self, p: CellPoint) {
        let (point, side) = self.grid_point(p);
        self.with_term_mut(|term| {
            if let Some(s) = &mut term.selection {
                s.update(point, side);
            }
        });
    }

    pub fn clear_selection(&mut self) {
        self.with_term_mut(|term| term.selection = None);
    }

    /// Select the whole buffer, scrollback included (`workbench.action.terminal.selectAll`),
    /// down to the cursor or the last line with text, whichever is lower.
    pub fn select_all(&mut self) {
        self.with_term_mut(|term| {
            let grid = term.grid();
            let top = Point::new(Line(-(grid.history_size() as i32)), Column(0));
            let cols = term.columns();
            let last_text = (0..term.screen_lines() as i32)
                .rev()
                .find(|&l| (0..cols).any(|c| grid[Line(l)][Column(c)].c != ' '))
                .unwrap_or(0);
            let bottom_line = last_text.max(grid.cursor.point.line.0);
            let bottom = Point::new(Line(bottom_line), Column(cols - 1));
            let mut s = Selection::new(SelectionType::Simple, top, Side::Left);
            s.update(bottom, Side::Right);
            term.selection = Some(s);
        });
    }

    /// Something non-empty is selected.
    pub fn has_selection(&self) -> bool {
        self.with_term(|term| term.selection.as_ref().is_some_and(|s| !s.is_empty()))
    }

    /// The selected text (`None` when nothing is selected). A line selection has no
    /// trailing newline, as in xterm.js.
    pub fn selection_text(&self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        self.with_term(|term| {
            let mut text = term.selection_to_string()?;
            let lines = term
                .selection
                .as_ref()
                .is_some_and(|s| s.ty == SelectionType::Lines);
            if lines && text.ends_with('\n') {
                text.pop();
            }
            Some(text)
        })
        .filter(|s| !s.is_empty())
    }

    /// Scroll the view by `lines` (positive: up, into history).
    pub fn scroll_lines(&mut self, lines: i32) {
        self.with_term_mut(|term| term.scroll_display(Scroll::Delta(lines)));
    }

    /// A page up or down: the rows less one, so a line stays in view (xterm.js
    /// `scrollPages`; a one-row terminal does not move).
    pub fn scroll_page(&mut self, up: bool) {
        self.with_term_mut(|term| {
            let page = term.screen_lines() as i32 - 1;
            term.scroll_display(Scroll::Delta(if up { page } else { -page }))
        });
    }

    pub fn scroll_to_top(&mut self) {
        self.with_term_mut(|term| term.scroll_display(Scroll::Top));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.with_term_mut(|term| term.scroll_display(Scroll::Bottom));
    }

    /// `workbench.action.terminal.clear` (xterm.js `clear()`): the scrollback and the screen
    /// go, and the cursor's line (the prompt) becomes the first line. With the cursor on the
    /// first line and no scrollback there is nothing to clear.
    pub fn clear(&mut self) {
        self.with_term_mut(|term| {
            term.selection = None;
            let grid = term.grid_mut();
            let line = grid.cursor.point.line.0.max(0) as usize;
            if line == 0 && grid.history_size() == 0 {
                return;
            }
            let rows = grid.screen_lines();
            if line > 0 {
                grid.scroll_up(&(Line(0)..Line(rows as i32)), line);
                grid.cursor.point.line = Line(0);
            }
            grid.clear_history();
            // Blank with the default attributes (xterm.js `getBlankLine(DEFAULT_ATTR_DATA)`).
            let blank = Cell::default();
            for l in 1..rows {
                grid[Line(l as i32)].reset(&blank);
            }
        });
    }

    /// Lines the view is scrolled up from the bottom.
    pub fn display_offset(&self) -> usize {
        self.with_term(|term| term.grid().display_offset())
    }

    pub fn mode(&self) -> TermMode {
        self.with_term(|term| *term.mode())
    }

    /// Typed or pasted input: scrolls to the bottom and clears the selection first, like
    /// xterm.js's `scrollOnUserInput` and `onUserInput`.
    pub fn user_input(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.scroll_to_bottom();
        self.clear_selection();
        self.write(bytes);
    }

    /// The wheel goes to the program (reported, or as arrows on the alternate screen) rather
    /// than scrolling the view: its deltas are counted with
    /// [`WheelAccumulator::report_lines`].
    pub fn wheel_reports(&self) -> bool {
        self.mode()
            .intersects(TermMode::MOUSE_MODE | TermMode::ALT_SCREEN)
    }

    /// The mouse wheel moved `lines` (positive: up) over `at`: one report to a program that
    /// tracks the mouse, or one arrow key on the alternate screen, per wheel event, and none
    /// with shift held (xterm.js `_consumeWheelEvent`); else the view scrolls.
    pub fn wheel(&mut self, lines: i32, at: CellPoint, mods: MouseModifiers) {
        if lines == 0 {
            return;
        }
        let mode = self.mode();
        if self.wheel_reports() && mods.shift {
            return;
        }
        if mode.intersects(TermMode::MOUSE_MODE) {
            let button = if lines > 0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            self.report_mouse(MouseReport {
                button: Some(button),
                action: MouseAction::Press,
                row: at.row,
                col: at.col,
                mods,
            });
        } else if mode.contains(TermMode::ALT_SCREEN) {
            let app = if mode.contains(TermMode::APP_CURSOR) {
                'O'
            } else {
                '['
            };
            let arrow = if lines > 0 { 'A' } else { 'B' };
            self.user_input(format!("\x1b{app}{arrow}").into_bytes());
        } else {
            self.scroll_lines(lines);
        }
    }

    /// Send a mouse event if the program tracks the mouse; `false` when it does not (the
    /// view selects instead).
    pub fn report_mouse(&mut self, report: MouseReport) -> bool {
        let mode = self.mode();
        if !mode.intersects(TermMode::MOUSE_MODE) {
            return false;
        }
        let (cols, rows) = self.with_term(|term| (term.columns(), term.screen_lines()));
        if report.col >= cols || report.row >= rows {
            return true;
        }
        if let Some(bytes) = encode_mouse(mode, report) {
            self.write(bytes);
        }
        true
    }

    /// The view gained or lost focus: reported with `CSI I` / `CSI O` when the program asked
    /// (mode 1004).
    pub fn set_focused(&mut self, focused: bool) {
        let report = self.with_term_mut(|term| {
            let changed = term.is_focused != focused;
            term.is_focused = focused;
            changed && term.mode().contains(TermMode::FOCUS_IN_OUT)
        });
        if report {
            self.write(if focused {
                &b"\x1b[I"[..]
            } else {
                &b"\x1b[O"[..]
            });
        }
    }
}
