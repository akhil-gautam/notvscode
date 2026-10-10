//! The sizes of the side bar, the secondary side bar and the panel, and the rules for
//! changing them (VS Code's `Layout` sizes and splitview `snap`). Pure: no gpui.
use crate::layout::{AUX_BAR_WIDTH, CARD_MARGIN, PanelPosition, SIDEBAR_WIDTH};

/// `SidebarPart.minimumWidth`.
pub const SIDEBAR_MIN: f32 = 170.0;
/// `AuxiliaryBarPart.minimumWidth`.
pub const AUX_BAR_MIN: f32 = 170.0;
/// `PanelPart.minimumHeight` and `minimumWidth`.
pub const PANEL_MIN_HEIGHT: f32 = 77.0;
pub const PANEL_MIN_WIDTH: f32 = 300.0;
/// `EditorPart.minimumWidth` and `minimumHeight` (`new Dimension(220, 70)`).
pub const EDITOR_MIN_WIDTH: f32 = 220.0;
pub const EDITOR_MIN_HEIGHT: f32 = 70.0;
/// `ResizeViewActions.RESIZE_INCREMENT`.
pub const RESIZE_INCREMENT: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    SideBar,
    AuxBar,
    Panel,
}

/// Which of the parts are shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub sidebar: bool,
    pub aux: bool,
    pub panel: bool,
}

/// The side bar's and secondary side bar's width, the panel's height (at the top or bottom)
/// and its width (at the left or right). Leaving a position keeps its extent for the next
/// visit (`PANEL_LAST_NON_MAXIMIZED_HEIGHT` and `..._WIDTH`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartSizes {
    pub sidebar: f32,
    pub aux: f32,
    pub panel: f32,
    pub panel_width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragOutcome {
    Size(f32),
    Hide,
    Keep,
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        fallback
    }
}

impl PartSizes {
    /// `min(300, W/4)` for the side bars (our constants where a quarter of the window is
    /// wider) and `H/3` for the bottom panel's height. The bundle's `Layout.load` sets
    /// `PANEL_SIZE.defaultValue = isBottom ? mainContainerDimension.height / 3 : width / 4`
    /// (workbench.desktop.main.js offset 18579190, next to `Math.min(300, r.width/4)` for the
    /// side bars); `mainContainerDimension` is the whole window, so H includes the title bar
    /// and status bar. The panel sits at the bottom here, so only the `H/3` branch applies.
    pub fn defaults(window: (f32, f32)) -> PartSizes {
        let quarter = finite_or(window.0, 0.0) / 4.0;
        PartSizes {
            sidebar: SIDEBAR_WIDTH.min(quarter),
            aux: AUX_BAR_WIDTH.min(quarter),
            panel: finite_or(window.1, 0.0) / 3.0,
            // `PANEL_SIZE.defaultValue = width / 4` for a panel at the left or right.
            panel_width: quarter,
        }
    }

    /// The default of one part.
    pub fn default_of(part: Part, window: (f32, f32)) -> f32 {
        PartSizes::defaults(window).get(part)
    }

    pub fn get(&self, p: Part) -> f32 {
        match p {
            Part::SideBar => self.sidebar,
            Part::AuxBar => self.aux,
            Part::Panel => self.panel,
        }
    }

    pub fn set(&mut self, p: Part, v: f32) {
        match p {
            Part::SideBar => self.sidebar = v,
            Part::AuxBar => self.aux = v,
            Part::Panel => self.panel = v,
        }
    }

    /// The size of a part along the axis it resizes: the panel's width when it is beside the
    /// editor, its height otherwise.
    pub fn get_at(&self, p: Part, pos: PanelPosition) -> f32 {
        if p == Part::Panel && pos.is_vertical() {
            self.panel_width
        } else {
            self.get(p)
        }
    }

    pub fn set_at(&mut self, p: Part, pos: PanelPosition, v: f32) {
        if p == Part::Panel && pos.is_vertical() {
            self.panel_width = v;
        } else {
            self.set(p, v);
        }
    }

    /// The minimum of a part and the minimum of the editor beside it, along the axis the
    /// part resizes.
    fn minimums(part: Part, pos: PanelPosition) -> (f32, f32) {
        match part {
            Part::SideBar => (SIDEBAR_MIN, EDITOR_MIN_WIDTH),
            Part::AuxBar => (AUX_BAR_MIN, EDITOR_MIN_WIDTH),
            Part::Panel => match pos {
                PanelPosition::Bottom | PanelPosition::Top => (PANEL_MIN_HEIGHT, EDITOR_MIN_HEIGHT),
                PanelPosition::Left | PanelPosition::Right => (PANEL_MIN_WIDTH, EDITOR_MIN_WIDTH),
            },
        }
    }

    /// `(min, max)` a part may have when `available` is the extent (width, or height for a
    /// bottom or top panel) shared by the part and the editor beside it.
    pub fn limits(part: Part, pos: PanelPosition, available: f32) -> (f32, f32) {
        let (min, editor) = Self::minimums(part, pos);
        let available = finite_or(available, 0.0);
        (min, (available - editor).max(min))
    }

    /// The outcome of dragging a part's sash so its target size is `start + delta`.
    pub fn drag(
        part: Part,
        pos: PanelPosition,
        available: f32,
        start: f32,
        delta: f32,
        visible: bool,
    ) -> DragOutcome {
        let target = start + delta;
        if !target.is_finite() || !available.is_finite() {
            return DragOutcome::Keep;
        }
        let (min, max) = Self::limits(part, pos, available);
        let half = (min / 2.0).floor();
        if visible {
            if target < min - half {
                DragOutcome::Hide
            } else {
                DragOutcome::Size(target.clamp(min, max))
            }
        } else if target < half {
            DragOutcome::Keep
        } else {
            DragOutcome::Size(target.clamp(min, max))
        }
    }

    /// Shrink the shown side bar and secondary side bar toward their minimums, in proportion
    /// to how much each can give, so the editor keeps its minimum in a row of `width`. A
    /// part is never hidden: VS Code's split view only clamps each view to its minimum
    /// (`distributeEmptySpace`), so a row too narrow for the minimums overflows, and the
    /// editor is squeezed. Parts that are not shown keep their sizes.
    pub fn fit_row(&mut self, width: f32, shown: Shown) {
        self.fit_row_pos(width, shown, PanelPosition::Bottom);
    }

    /// [`PartSizes::fit_row`] with the panel at `pos`. A panel at the left or right shares the
    /// row (its width, at least [`PANEL_MIN_WIDTH`], and a card gap), so the row must give it
    /// room too: the parts shrink toward their minimums first, and when even those do not fit
    /// the secondary side bar, then the side bar, stop being drawn. The panel and the editor
    /// are never hidden. `width` is the row after the activity bar, the gap before the middle
    /// section and the secondary side bar's gap when it is shown. The result says which of the
    /// parts are drawn; the shown flags themselves are the user's.
    pub fn fit_row_pos(&mut self, width: f32, shown: Shown, pos: PanelPosition) -> Shown {
        if !(shown.panel && pos.is_vertical()) {
            self.fit_side_bars(width, shown, 0.0);
            return shown;
        }
        self.panel_width = finite_or(self.panel_width, PANEL_MIN_WIDTH).max(PANEL_MIN_WIDTH);
        let gap = CARD_MARGIN;
        let mut drawn = shown;
        let mut row = finite_or(width, 0.0);
        loop {
            let mins = [(drawn.sidebar, SIDEBAR_MIN), (drawn.aux, AUX_BAR_MIN)]
                .into_iter()
                .filter(|(on, _)| *on)
                .map(|(_, min)| min)
                .sum::<f32>();
            if mins + PANEL_MIN_WIDTH + gap + EDITOR_MIN_WIDTH <= row {
                break;
            }
            if drawn.aux {
                drawn.aux = false;
                row += CARD_MARGIN;
            } else if drawn.sidebar {
                drawn.sidebar = false;
            } else {
                break;
            }
        }
        self.fit_side_bars(row, drawn, self.panel_width + gap);
        // The panel itself gives way last, down to its own minimum, when the editor would
        // otherwise be squeezed.
        let sides: f32 = [(drawn.sidebar, self.sidebar), (drawn.aux, self.aux)]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, v)| v)
            .sum();
        let room = row - sides - gap - EDITOR_MIN_WIDTH;
        self.panel_width = self.panel_width.min(room.max(PANEL_MIN_WIDTH));
        drawn
    }

    /// Shrink the side bars (and the panel's `reserved` width) as [`PartSizes::fit_row`] says.
    fn fit_side_bars(&mut self, width: f32, shown: Shown, reserved: f32) {
        self.sidebar = finite_or(self.sidebar, SIDEBAR_MIN).max(SIDEBAR_MIN);
        self.aux = finite_or(self.aux, AUX_BAR_MIN).max(AUX_BAR_MIN);
        let room = finite_or(width, 0.0) - EDITOR_MIN_WIDTH - reserved;
        let parts: Vec<Part> = [(shown.sidebar, Part::SideBar), (shown.aux, Part::AuxBar)]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, p)| p)
            .collect();
        let total: f32 = parts.iter().map(|p| self.get(*p)).sum();
        let slack: f32 = parts
            .iter()
            .map(|p| (self.get(*p) - Self::minimums(*p, PanelPosition::Bottom).0).max(0.0))
            .sum();
        let need = (total - room).min(slack);
        if need > 0.0 {
            for p in parts {
                let min = Self::minimums(p, PanelPosition::Bottom).0;
                let give = (self.get(p) - min).max(0.0);
                self.set(p, self.get(p) - need * give / slack);
            }
        }
    }

    /// Shrink the panel so the editor above (or below) it keeps its minimum height in a column
    /// of `height`. The panel is never hidden, and goes no lower than its own minimum. A panel
    /// to the left or right shares the row instead and is left as it is.
    pub fn fit_column(&mut self, height: f32, shown: Shown, pos: PanelPosition) {
        self.panel = finite_or(self.panel, PANEL_MIN_HEIGHT);
        if shown.panel && matches!(pos, PanelPosition::Bottom | PanelPosition::Top) {
            let (min, max) = Self::limits(Part::Panel, pos, height);
            self.panel = self.panel.clamp(min, max);
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "sidebar": self.sidebar,
            "aux": self.aux,
            "panel": self.panel,
            "panel_width": self.panel_width,
        })
    }

    /// `None` on any missing, non-numeric, negative or non-finite size.
    pub fn from_json(v: &serde_json::Value) -> Option<PartSizes> {
        let size = |key: &str| {
            let n = v.get(key)?.as_f64()? as f32;
            (n.is_finite() && n >= 0.0).then_some(n)
        };
        let mut sizes = PartSizes {
            sidebar: size("sidebar")?,
            aux: size("aux")?,
            panel: size("panel")?,
            panel_width: 0.0,
        };
        // A file from before the panel could sit beside the editor has no width: the default
        // of a 1440 pt window (a quarter) until the window's own is known.
        sizes.panel_width = match v.get("panel_width") {
            None => PartSizes::defaults(crate::layout::REFERENCE_WINDOW).panel_width,
            Some(_) => size("panel_width")?,
        };
        Some(sizes)
    }
}
