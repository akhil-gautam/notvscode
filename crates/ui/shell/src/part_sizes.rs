//! The sizes of the side bar, the secondary side bar and the panel, and the rules for
//! changing them (VS Code's `Layout` sizes and splitview `snap`). Pure: no gpui.
use crate::layout::{AUX_BAR_WIDTH, PANEL_HEIGHT, PanelPosition, SIDEBAR_WIDTH};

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

/// The side bar's and secondary side bar's width and the panel's height (its width when it
/// sits left or right).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartSizes {
    pub sidebar: f32,
    pub aux: f32,
    pub panel: f32,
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
    /// wider) and the panel's height.
    pub fn defaults(window: (f32, f32)) -> PartSizes {
        let quarter = finite_or(window.0, 0.0) / 4.0;
        PartSizes {
            sidebar: SIDEBAR_WIDTH.min(quarter),
            aux: AUX_BAR_WIDTH.min(quarter),
            panel: PANEL_HEIGHT,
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

    /// Shrink sizes so the editor keeps its minimum in a row of `width` shared by the shown
    /// side bar and secondary side bar, hiding the secondary side bar, then the side bar,
    /// when even their minimums do not fit. Never hides the editor or the panel, and never
    /// shows a part.
    pub fn fit_row(&mut self, width: f32, shown: Shown) -> Shown {
        self.sidebar = finite_or(self.sidebar, SIDEBAR_MIN).max(SIDEBAR_MIN);
        self.aux = finite_or(self.aux, AUX_BAR_MIN).max(AUX_BAR_MIN);
        let room = finite_or(width, 0.0) - EDITOR_MIN_WIDTH;
        // The most parts that fit, secondary side bar giving way first.
        let candidates = [
            (shown.sidebar, shown.aux),
            (shown.sidebar, false),
            (false, false),
        ];
        for (sidebar, aux) in candidates {
            let parts: Vec<Part> = [(sidebar, Part::SideBar), (aux, Part::AuxBar)]
                .into_iter()
                .filter(|(on, _)| *on)
                .map(|(_, p)| p)
                .collect();
            let total: f32 = parts.iter().map(|p| self.get(*p)).sum();
            let slack: f32 = parts
                .iter()
                .map(|p| (self.get(*p) - Self::minimums(*p, PanelPosition::Bottom).0).max(0.0))
                .sum();
            let need = total - room;
            if need > slack {
                continue;
            }
            if need > 0.0 {
                for p in parts {
                    let min = Self::minimums(p, PanelPosition::Bottom).0;
                    let give = (self.get(p) - min).max(0.0);
                    self.set(p, self.get(p) - need * give / slack);
                }
            }
            return Shown {
                sidebar,
                aux,
                panel: shown.panel,
            };
        }
        Shown {
            sidebar: false,
            aux: false,
            panel: shown.panel,
        }
    }

    /// Shrink the panel so the editor above (or below) it keeps its minimum height in a column
    /// of `height`. The panel is never hidden, and goes no lower than its own minimum. A panel
    /// to the left or right shares the row instead and is left as it is.
    pub fn fit_column(&mut self, height: f32, shown: Shown, pos: PanelPosition) -> Shown {
        self.panel = finite_or(self.panel, PANEL_MIN_HEIGHT);
        if shown.panel && matches!(pos, PanelPosition::Bottom | PanelPosition::Top) {
            let (min, max) = Self::limits(Part::Panel, pos, height);
            self.panel = self.panel.clamp(min, max);
        }
        shown
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "sidebar": self.sidebar, "aux": self.aux, "panel": self.panel })
    }

    /// `None` on any missing, non-numeric, negative or non-finite size.
    pub fn from_json(v: &serde_json::Value) -> Option<PartSizes> {
        let size = |key: &str| {
            let n = v.get(key)?.as_f64()? as f32;
            (n.is_finite() && n >= 0.0).then_some(n)
        };
        Some(PartSizes {
            sidebar: size("sidebar")?,
            aux: size("aux")?,
            panel: size("panel")?,
        })
    }
}
