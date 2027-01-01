//! The sticky scroll widget in the view (VS Code's `pk` controller): hit-testing, clicks, the
//! four focus commands, the pointer and shift, and the 50 ms refresh after a change.
use crate::{EditorView, sticky::StickyPlan};
use gpui::{Context, Modifiers, Pixels, Point};
use nv_text::{Bias, SelRange, Selections};
use std::time::Duration;

/// `wHe._updateSoon`: the scope tree is rebuilt this long after the last change.
pub(crate) const STICKY_DELAY: Duration = Duration::from_millis(50);

/// The commands of the focused widget, and the one that focuses it.
pub const STICKY_COMMANDS: [(&str, &str); 5] = [
    (
        "editor.action.focusStickyScroll",
        "Focus Editor Sticky Scroll",
    ),
    (
        "editor.action.selectNextStickyScrollLine",
        "Select next sticky scroll line",
    ),
    (
        "editor.action.selectPreviousStickyScrollLine",
        "Select previous sticky scroll line",
    ),
    (
        "editor.action.goToFocusedStickyScrollLine",
        "Go to focused sticky scroll line",
    ),
    ("editor.action.selectEditor", "Select Editor"),
];

/// What a point of the widget is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StickyHit {
    /// The fold icon of line `index`.
    Fold(usize),
    /// Line `index`, `x` pixels from the text's left edge (negative over the numbers).
    Line { index: usize, x: f32 },
}

impl StickyHit {
    fn index(self) -> usize {
        match self {
            StickyHit::Fold(i) | StickyHit::Line { index: i, .. } => i,
        }
    }
}

impl StickyPlan {
    /// The line at `y` pixels from the widget's top: the lines above the last one paint over
    /// it, so they get the point first.
    fn line_at(&self, y: f32, line_height: f32) -> Option<usize> {
        if !(0.0..self.height).contains(&y) {
            return None;
        }
        let over = |l: &&crate::sticky::StickyLinePlan| !l.under;
        let under = |l: &&crate::sticky::StickyLinePlan| l.under;
        let covers = |l: &&crate::sticky::StickyLinePlan| (l.top..l.top + line_height).contains(&y);
        self.lines
            .iter()
            .filter(over)
            .find(covers)
            .or_else(|| self.lines.iter().filter(under).find(covers))
            .map(|l| l.index)
    }
}

impl EditorView {
    /// The widget's height in pixels (0 when it is not shown), as of the last frame.
    pub fn sticky_height(&self) -> f32 {
        self.layout
            .as_ref()
            .and_then(|l| l.plan.sticky.as_ref())
            .map_or(0.0, |s| s.height)
    }

    /// The sticky line under a window position, if the widget is.
    pub fn sticky_line_at(&self, position: Point<Pixels>) -> Option<usize> {
        self.sticky_hit(position).map(StickyHit::index)
    }

    /// The line the focus commands act on.
    pub fn sticky_focused(&self) -> Option<usize> {
        self.sticky.focused
    }

    pub(crate) fn sticky_hit(&self, position: Point<Pixels>) -> Option<StickyHit> {
        // `.minimap{z-index:5}` is above `.sticky-widget{z-index:4}`: the minimap takes its points.
        if self.minimap_at(position).is_some() {
            return None;
        }
        let l = self.layout.as_ref()?;
        let s = l.plan.sticky.as_ref()?;
        let x = (position.x - l.bounds.origin.x).as_f32();
        let y = (position.y - l.bounds.origin.y).as_f32();
        if !(0.0..s.width).contains(&x) {
            return None;
        }
        let index = s.line_at(y, l.metrics.line_height)?;
        let line = &s.lines[index];
        if line.fold.is_some() && (s.number_right..s.number_right + s.fold_width).contains(&x) {
            return Some(StickyHit::Fold(index));
        }
        Some(StickyHit::Line {
            index,
            x: x - s.text_left,
        })
    }

    /// The pointer moved (`None`: it left the editor): over the numbers panel the fold icons
    /// expand, and with shift down the line under it shows its closing row. True when the
    /// widget needs a repaint.
    pub(crate) fn sticky_pointer_moved(
        &mut self,
        position: Option<Point<Pixels>>,
        shift: bool,
    ) -> bool {
        let before = self.sticky;
        let hit = position.and_then(|p| self.sticky_hit(p));
        let over_numbers = position.is_some_and(|p| {
            self.layout.as_ref().is_some_and(|l| {
                let x = (p.x - l.bounds.origin.x).as_f32();
                l.plan
                    .sticky
                    .as_ref()
                    .is_some_and(|s| x >= 0.0 && x < s.numbers_width)
            }) && hit.is_some()
        });
        self.sticky.hover_numbers = over_numbers;
        if shift {
            if let Some(h) = hit {
                self.sticky.show_end_for = Some(h.index());
            }
        } else {
            self.sticky.show_end_for = None;
        }
        self.sticky != before
    }

    /// Shift went down or up: `showEndForLine` follows it while the pointer is over a line.
    pub(crate) fn sticky_modifiers_changed(&mut self, modifiers: Modifiers) -> bool {
        let pointer = self.pointer;
        self.sticky_pointer_moved(pointer, modifiers.shift)
    }

    /// A press on the widget. True when it is used up (the editor's own press is skipped).
    pub(crate) fn sticky_mouse_down(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hit) = self.sticky_hit(position) else {
            return false;
        };
        let Some(plan) = self.layout.as_ref().and_then(|l| l.plan.sticky.clone()) else {
            return false;
        };
        // Ctrl, alt and cmd clicks are other features' (go to definition on cmd-click is 7D's).
        if modifiers.control || modifiers.alt || modifiers.platform {
            return true;
        }
        let index = hit.index();
        let line = &plan.lines[index];
        self.sticky.focused = None;
        if modifiers.shift {
            let at = self.row_start(line.end_row);
            self.update_editor(cx, |ed| {
                ed.set_selections(Selections::single(SelRange::cursor(at)));
                ed.reveal_offset_center_if_outside(at);
            });
            return true;
        }
        if let StickyHit::Fold(_) = hit {
            let (start, lh) = (line.buffer_row, self.font_at(self.zoom_applied).1.as_f32());
            self.update_editor(cx, |ed| {
                ed.sticky_fold_click(start, index, lh);
            });
            self.sticky_refresh_now(cx);
            return true;
        }
        let StickyHit::Line { x, .. } = hit else {
            return true;
        };
        let column = self.sticky_column(line, x);
        let at = self.row_start(line.buffer_row) + column;
        self.update_editor(cx, |ed| {
            let at = ed.rope().clip(at, Bias::Left);
            ed.set_selections(Selections::single(SelRange::cursor(at)));
            ed.reveal_primary();
        });
        true
    }

    /// The byte where a buffer row starts.
    fn row_start(&self, row: u32) -> usize {
        let rope = self.editor.rope();
        let row = (row as usize).min(rope.len_lines().saturating_sub(1));
        rope.line_to_byte(row)
    }

    /// The column a click at `x` (from the text's left) puts the cursor in: the start of the
    /// token under it (the reference takes the position of the clicked span), column 1 where
    /// no token is.
    fn sticky_column(&self, line: &crate::sticky::StickyLinePlan, x: f32) -> usize {
        let Some(shaped) = self
            .layout
            .as_ref()
            .and_then(|l| l.sticky_shaped.as_ref())
            .and_then(|s| s.lines.get(line.index))
        else {
            return 0;
        };
        if x < 0.0 || x >= shaped.width().as_f32() {
            return 0;
        }
        let index = shaped.index_for_x(gpui::px(x)).unwrap_or(0);
        let mut start = 0;
        for run in &line.runs {
            if index < start + run.len {
                return start;
            }
            start += run.len;
        }
        0
    }

    /// Run a widget command. `None` when `id` is not one.
    pub(crate) fn sticky_command(&mut self, id: &str, cx: &mut Context<Self>) -> Option<bool> {
        let count = self
            .layout
            .as_ref()
            .and_then(|l| l.plan.sticky.as_ref())
            .map_or(0, |s| s.lines.len());
        match id {
            "editor.action.focusStickyScroll" => {
                if count > 0 && self.sticky.focused.is_none() {
                    self.sticky.focused = Some(count - 1);
                    cx.notify();
                }
            }
            "editor.action.selectNextStickyScrollLine" => {
                if let Some(i) = self.sticky.focused.filter(|&i| i + 1 < count) {
                    self.sticky.focused = Some(i + 1);
                    cx.notify();
                }
            }
            "editor.action.selectPreviousStickyScrollLine" => {
                if let Some(i) = self.sticky.focused.filter(|&i| i > 0) {
                    self.sticky.focused = Some(i - 1);
                    cx.notify();
                }
            }
            "editor.action.goToFocusedStickyScrollLine" => {
                let row = self.sticky.focused.and_then(|i| {
                    self.layout
                        .as_ref()?
                        .plan
                        .sticky
                        .as_ref()?
                        .lines
                        .get(i)
                        .map(|l| l.buffer_row)
                });
                self.sticky.focused = None;
                if let Some(row) = row {
                    let at = self.row_start(row);
                    self.update_editor(cx, |ed| {
                        ed.set_selections(Selections::single(SelRange::cursor(at)));
                        ed.reveal_primary();
                    });
                }
                cx.notify();
            }
            "editor.action.selectEditor" => {
                if self.sticky.focused.take().is_some() {
                    cx.notify();
                }
            }
            _ => return None,
        }
        Some(true)
    }

    /// Rebuild the scope tree 50 ms after the last change; until then the widget keeps the
    /// old one, and the minimap the old colours of the rows whose text did not change.
    pub(crate) fn schedule_sticky_refresh(&mut self, cx: &mut Context<Self>) {
        let recolours = self.minimap_visible() && self.editor.syntax().is_some();
        if !self.style.display.sticky_scroll.enabled && !recolours {
            return;
        }
        self.sticky.stale = true;
        self.sticky_epoch += 1;
        let (epoch, window) = (self.sticky_epoch, self.window);
        self.sticky_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STICKY_DELAY).await;
            nv_widgets::busy::update_when_free(window, &this, cx, |this, cx| {
                if this.sticky_epoch == epoch {
                    this.sticky_refresh_now(cx);
                }
            })
            .await;
        }));
    }

    /// Drop the delay: the next frame builds the widget from the current text.
    fn sticky_refresh_now(&mut self, cx: &mut Context<Self>) {
        self.sticky_task = None;
        self.sticky_epoch += 1;
        self.sticky.stale = false;
        if self.editor.syntax().is_some() {
            self.recolour_minimap_rows();
        }
        cx.notify();
    }

    /// `stickyScrollVisible`: the widget has lines.
    pub fn sticky_visible(&self) -> bool {
        self.sticky_height() > 0.0
    }
}
