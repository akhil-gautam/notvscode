//! Centered Layout: the editor grid between two margins (VS Code 1.141.0's `CenteredViewLayout`,
//! minified `cri`). The first half is pure; the second is the `Workbench` glue.
//!
//! Bundle values: the defaults `qIt = { targetWidth: 900, leftMarginRatio: 0.1909,
//! rightMarginRatio: 0.1909 }`, margins with `minimumSize: 60`, `resizeSplitViews()`,
//! `centeredLayoutFixedWidth` / `centeredLayoutAutoResize`, and `centerMainEditorLayout` (the
//! auto-resize rule) in `workbench.desktop.main.js`.
use crate::{globals::AppHandler, workbench::Workbench};
use gpui::{Context, Window};
use nv_command::Registry;

pub const DEFAULT_TARGET_WIDTH: f32 = 900.0;
pub const DEFAULT_MARGIN_RATIO: f32 = 0.1909;
/// A margin is never narrower than this (`minimumSize: 60`).
pub const MARGIN_MIN: f32 = 60.0;

/// How close to a limit counts as at it (the drag clamps and the f32 sums disagree by less).
const SNAP: f32 = 1e-3;

/// The margins' state: what a drag stores and a double click resets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CenteredLayout {
    pub target_width: f32,
    pub left_ratio: f32,
    pub right_ratio: f32,
}

impl Default for CenteredLayout {
    fn default() -> Self {
        CenteredLayout {
            target_width: DEFAULT_TARGET_WIDTH,
            left_ratio: DEFAULT_MARGIN_RATIO,
            right_ratio: DEFAULT_MARGIN_RATIO,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

impl CenteredLayout {
    /// `(left margin, middle, right margin)` for a row of `width`; `editor_min` is the grid's
    /// minimum width.
    pub fn sizes(&self, width: f32, fixed: bool, editor_min: f32) -> (f32, f32, f32) {
        let width = finite(width);
        let editor_min = finite(editor_min).min(width);
        if fixed {
            let middle = width.min(finite(self.target_width));
            let each = (width - middle) / 2.0;
            return (each.floor(), middle, each.ceil());
        }
        let mut left = (finite(self.left_ratio) * width).max(MARGIN_MIN);
        let mut right = (finite(self.right_ratio) * width).max(MARGIN_MIN);
        if left + right > width - editor_min {
            // Both margins give way equally; the editor keeps its minimum (or what there is).
            let each = ((width - editor_min) / 2.0).max(0.0);
            left = each;
            right = each;
        }
        let middle = width - left - right;
        // A drag that stopped at the editor's minimum leaves f32 dust; the editor is at it.
        let middle = if (middle - editor_min).abs() < SNAP {
            editor_min
        } else {
            middle.max(editor_min)
        };
        (left, middle, right)
    }

    /// Drag the sash on `side` by `delta` px (positive = to the right) and store the result;
    /// returns the applied delta. Without `alt` both margins move together (the middle view
    /// changes by twice the delta); with it only the margin beside the sash moves.
    pub fn drag(
        &mut self,
        side: Side,
        delta: f32,
        width: f32,
        fixed: bool,
        editor_min: f32,
        alt: bool,
    ) -> f32 {
        let width = finite(width);
        if !delta.is_finite() || width <= 0.0 {
            return 0.0;
        }
        let editor_min = finite(editor_min).min(width);
        let (left, middle, right) = self.sizes(width, fixed, editor_min);
        let (new_left, new_right, applied) = if alt {
            match side {
                Side::Left => {
                    let hi = (width - right - editor_min).max(MARGIN_MIN);
                    let new = (left + delta).clamp(MARGIN_MIN.min(left), hi.max(left));
                    (new, right, new - left)
                }
                Side::Right => {
                    let hi = (width - left - editor_min).max(MARGIN_MIN);
                    let new = (right - delta).clamp(MARGIN_MIN.min(right), hi.max(right));
                    (left, new, -(new - right))
                }
            }
        } else {
            // The change of both margins: a right drag of the left sash grows them, of the
            // right sash shrinks them.
            let wanted = match side {
                Side::Left => delta,
                Side::Right => -delta,
            };
            let lo = -(left.min(right) - MARGIN_MIN).max(0.0);
            let hi = ((middle - editor_min) / 2.0).max(0.0);
            let change = wanted.clamp(lo, hi);
            let (l, r) = (left + change, right + change);
            let applied = match side {
                Side::Left => change,
                Side::Right => -change,
            };
            (l, r, applied)
        };
        let snap = |v: f32| {
            if (v - MARGIN_MIN).abs() < SNAP {
                MARGIN_MIN
            } else {
                v
            }
        };
        let (new_left, new_right) = (snap(new_left), snap(new_right));
        self.left_ratio = new_left / width;
        self.right_ratio = new_right / width;
        self.target_width = (width - new_left - new_right).max(0.0);
        applied
    }

    /// A double click on a margin sash: `state = { ...qIt }`.
    pub fn reset(&mut self) {
        *self = CenteredLayout::default();
    }

    /// `isDefault(state)`: the ratios (or the target width in fixed-width mode) equal the
    /// defaults.
    pub fn is_default(&self, fixed: bool) -> bool {
        let d = CenteredLayout::default();
        if fixed {
            (self.target_width - d.target_width).abs() < 1e-6
        } else {
            (self.left_ratio - d.left_ratio).abs() < 1e-6
                && (self.right_ratio - d.right_ratio).abs() < 1e-6
        }
    }
}

/// The effective state after the auto-resize rule (`centerMainEditorLayout`): with
/// `workbench.editor.centeredLayoutAutoResize` a row of several groups (unless one is
/// maximized) or a side-by-side diff turns centering off.
pub fn is_effective(
    flag: bool,
    auto_resize: bool,
    multiple_in_a_row: bool,
    maximized: bool,
    side_by_side_diff: bool,
) -> bool {
    flag && !(auto_resize && ((multiple_in_a_row && !maximized) || side_by_side_diff))
}

impl Workbench {
    /// The flag as asked for (`MAIN_EDITOR_CENTERED`), whether or not it is in effect.
    pub fn centered_flag(&self) -> bool {
        self.centered
    }

    /// Whether the margins are drawn: the flag after the auto-resize rule.
    pub fn is_centered(&self) -> bool {
        if !self.centered {
            return false;
        }
        let auto_resize = self
            .settings
            .value("workbench.editor.centeredLayoutAutoResize")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        is_effective(
            true,
            auto_resize,
            self.groups.grid().has_side_by_side(),
            self.groups.is_maximized(),
            self.side_by_side_diff_shown(),
        )
    }

    /// Some group's active editor is a diff drawn side by side (`diffEditor.renderSideBySide`).
    fn side_by_side_diff_shown(&self) -> bool {
        self.diff_side_by_side()
            && self
                .groups
                .groups()
                .iter()
                .filter_map(|g| g.active_doc())
                .any(|id| self.doc(id).is_some_and(|d| d.diff.is_some()))
    }

    fn centered_fixed_width(&self) -> bool {
        self.settings
            .value("workbench.editor.centeredLayoutFixedWidth")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// `centerMainEditorLayout(on)`: the flag is stored as asked.
    pub fn set_centered(&mut self, on: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if self.centered != on {
            self.centered = on;
            self.note_session_dirty(cx);
        }
        cx.notify();
    }

    /// The margins (left, right) of a row of `width` px: `(0, 0)` unless centering is in effect.
    pub(crate) fn centered_margins_for(&self, width: f32) -> (f32, f32) {
        if !self.is_centered() {
            return (0.0, 0.0);
        }
        let (left, _, right) = self.centered_layout.sizes(
            width,
            self.centered_fixed_width(),
            self.groups.grid().min_width(),
        );
        (left, right)
    }

    /// The margins around the editor grid, inside the editor card.
    pub fn centered_margins(&self, window: &Window) -> (f32, f32) {
        self.centered_margins_for(self.editor_extent(window).0)
    }

    /// A drag of a margin sash inside the row of `width` px: the margins follow the pointer.
    pub(crate) fn drag_margin(
        &mut self,
        side: Side,
        pointer: f32,
        width: f32,
        alt: bool,
        cx: &mut Context<Self>,
    ) {
        let fixed = self.centered_fixed_width();
        let min = self.groups.grid().min_width();
        let (left, middle, _) = self.centered_layout.sizes(width, fixed, min);
        let line = match side {
            Side::Left => left,
            Side::Right => left + middle,
        };
        if self
            .centered_layout
            .drag(side, pointer - line, width, fixed, min, alt)
            != 0.0
        {
            cx.notify();
        }
    }

    /// A double click on a margin sash.
    pub(crate) fn reset_margins(&mut self, cx: &mut Context<Self>) {
        self.centered_layout.reset();
        cx.notify();
    }
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.toggleCenteredLayout",
        "Toggle Centered Layout",
        Some("View"),
        |wb, window, cx| {
            let on = !wb.centered_flag();
            wb.set_centered(on, window, cx);
            wb.focus_active_editor(window, cx);
        },
    );
}
