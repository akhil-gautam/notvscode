//! Where the panel and the primary side bar sit: the panel at the bottom (the default), top,
//! left or right of the editor (`setPanelPosition` in VS Code 1.141.0's `Layout`), and the side
//! bar and the activity bar on the left or right of the window (`workbench.sideBar.location`).
//! The first half is pure (the order of the cards); the second is the `Workbench` glue.
use crate::{
    globals::AppHandler,
    layout::{PanelPosition, SideBarPosition},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::Registry;

/// The four slots across the window, from the left edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The activity bar, the outer half of the left card.
    Activity,
    /// The primary side bar.
    SideBar,
    /// The editor and the panel.
    Middle,
    /// The secondary side bar.
    Aux,
}

/// The slots left to right. The primary side bar's card (its activity bar on the outer edge)
/// takes the side the setting names, and the secondary side bar the opposite one.
pub fn card_order(side: SideBarPosition) -> [Slot; 4] {
    match side {
        SideBarPosition::Left => [Slot::Activity, Slot::SideBar, Slot::Middle, Slot::Aux],
        SideBarPosition::Right => [Slot::Aux, Slot::Middle, Slot::SideBar, Slot::Activity],
    }
}

/// The two cells of the middle section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Editor,
    Panel,
}

/// The cells in reading order: top to bottom for a panel at the top or bottom, left to right
/// for one at the left or right (`moveView(panel, size, editor, direction)`: the panel sits
/// inside the middle section, between the editor and the side bars).
pub fn middle_order(pos: PanelPosition) -> [Cell; 2] {
    match pos {
        PanelPosition::Bottom | PanelPosition::Right => [Cell::Editor, Cell::Panel],
        PanelPosition::Top | PanelPosition::Left => [Cell::Panel, Cell::Editor],
    }
}

/// The Appearance menu's item for the side bar names the move, not the state
/// (`toggleSidebarPosition`'s `getLabel`).
pub fn sidebar_menu_label(side: SideBarPosition) -> &'static str {
    match side {
        SideBarPosition::Left => "Move Primary Side Bar Right",
        SideBarPosition::Right => "Move Primary Side Bar Left",
    }
}

/// Which corners of a card are rounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corners {
    pub tl: bool,
    pub tr: bool,
    pub br: bool,
    pub bl: bool,
}

/// The activity bar always rounds the corners on the window's side; the corners towards the
/// side bar only when there is none beside it.
pub fn activity_bar_corners(side: SideBarPosition, sidebar_visible: bool) -> Corners {
    if !sidebar_visible {
        return Corners {
            tl: true,
            tr: true,
            br: true,
            bl: true,
        };
    }
    match side {
        SideBarPosition::Left => Corners {
            tl: true,
            tr: false,
            br: false,
            bl: true,
        },
        SideBarPosition::Right => Corners {
            tl: false,
            tr: true,
            br: true,
            bl: false,
        },
    }
}

/// The vertical edges of the side bar's card: which carry a border and which are rounded. The
/// edge towards the window carries both; the one towards the activity bar is the seam (it
/// takes room and shows nothing), unless there is no activity bar, when the card has that
/// edge of its own too (`.floating-panels:not(.noactivitybar) .part.sidebar.left`, mirrored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarEdges {
    pub border_left: bool,
    pub border_right: bool,
    pub round_left: bool,
    pub round_right: bool,
}

pub fn sidebar_edges(side: SideBarPosition, activity_shown: bool) -> SidebarEdges {
    let (outer_is_right, inner) = match side {
        SideBarPosition::Left => (true, !activity_shown),
        SideBarPosition::Right => (false, !activity_shown),
    };
    SidebarEdges {
        border_left: if outer_is_right { inner } else { true },
        border_right: if outer_is_right { true } else { inner },
        round_left: if outer_is_right { inner } else { true },
        round_right: if outer_is_right { true } else { inner },
    }
}

const SIDE_BAR_LOCATION: &str = "workbench.sideBar.location";

impl Workbench {
    pub fn panel_position(&self) -> PanelPosition {
        self.panel_position
    }

    /// `setPanelPosition`: the panel is shown when hidden, moves to its new side of the editor
    /// and keeps the focus if it had it. The extents of both orientations are kept in the sizes
    /// (the height of a top or bottom panel, the width of a left or right one), so a position
    /// is left and later entered at the extent it had; the side bars keep theirs.
    pub fn set_panel_position(
        &mut self,
        pos: PanelPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panel_visible {
            self.show_panel(window, cx);
        }
        self.panel_position = pos;
        self.note_session_dirty(cx);
        cx.notify();
    }

    pub fn sidebar_position(&self) -> SideBarPosition {
        self.sidebar_position
    }

    /// Move the side bar and the activity bar to `side` (the commands write the setting; a
    /// hand edit of the file arrives here through [`Workbench::apply_settings`]).
    pub fn set_sidebar_position(&mut self, side: SideBarPosition, cx: &mut Context<Self>) {
        if self.sidebar_position != side {
            self.sidebar_position = side;
            self.note_session_dirty(cx);
        }
        cx.notify();
    }

    /// Follow `workbench.sideBar.location` when it changed. `workbench.panel.defaultLocation` is
    /// not followed: the bundle reads it once, as the default of the stored panel position when
    /// the state loads (here, when the window is made).
    pub(crate) fn sync_position_settings(&mut self) {
        let seen = SideBarPosition::parse(self.settings.value(SIDE_BAR_LOCATION).as_ref());
        if seen != self.sidebar_seen {
            self.sidebar_seen = seen;
            self.sidebar_position = seen;
        }
    }

    /// `moveSideBarLeft`, `moveSideBarRight` and `toggleSidebarPosition`: the window moves at
    /// once and the setting is written (without a settings file the window still follows).
    fn move_sidebar(&mut self, side: SideBarPosition, cx: &mut Context<Self>) {
        self.set_sidebar_position(side, cx);
        let value = serde_json::to_string(side.as_str()).unwrap_or_default();
        if let Err(err) = crate::settings::write_user_setting(cx, SIDE_BAR_LOCATION, &value) {
            tracing::warn!(%err, "side bar location not written");
        }
    }
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    use crate::commands::register_on_workbench;
    register_on_workbench(
        reg,
        "workbench.action.positionPanelLeft",
        "Move Panel Left",
        Some("View"),
        |wb, window, cx| wb.set_panel_position(PanelPosition::Left, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.positionPanelRight",
        "Move Panel Right",
        Some("View"),
        |wb, window, cx| wb.set_panel_position(PanelPosition::Right, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.positionPanelBottom",
        "Move Panel To Bottom",
        Some("View"),
        |wb, window, cx| wb.set_panel_position(PanelPosition::Bottom, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.positionPanelTop",
        "Move Panel To Top",
        Some("View"),
        |wb, window, cx| wb.set_panel_position(PanelPosition::Top, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.moveSideBarRight",
        "Move Primary Side Bar Right",
        None,
        |wb, _, cx| {
            if wb.sidebar_position != SideBarPosition::Right {
                wb.move_sidebar(SideBarPosition::Right, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "workbench.action.moveSideBarLeft",
        "Move Primary Side Bar Left",
        None,
        |wb, _, cx| {
            if wb.sidebar_position != SideBarPosition::Left {
                wb.move_sidebar(SideBarPosition::Left, cx);
            }
        },
    );
    register_on_workbench(
        reg,
        "workbench.action.toggleSidebarPosition",
        "Toggle Primary Side Bar Position",
        Some("View"),
        |wb, _, cx| {
            let side = wb.sidebar_position.flipped();
            wb.move_sidebar(side, cx);
        },
    );
}

/// The geometry of the cards across the window, shared by the layout, the sashes and
/// `editor_extent`.
impl Workbench {
    /// The primary side bar is drawn: exactly when it is shown. VS Code 1.141.0 never hides a
    /// part for want of room (its split view clamps every view to its minimum and clips), so
    /// no command can reach a part that is not on screen.
    pub(crate) fn sidebar_drawn(&self) -> bool {
        self.sidebar_visible
    }

    /// The secondary side bar is drawn: exactly when it is shown.
    pub(crate) fn aux_drawn(&self) -> bool {
        self.aux_visible
    }

    /// The left card (the activity bar and the side bar): its width.
    pub(crate) fn left_card_width(&self) -> f32 {
        self.activity_bar_width()
            + if self.sidebar_drawn() {
                self.eff_sizes.sidebar
            } else {
                0.0
            }
    }

    /// The left card and the gap after it; nothing at all while the card is empty (no activity
    /// bar and no side bar drawn): an empty card is not laid out, so it leaves no gap.
    pub(crate) fn left_card_slot(&self) -> f32 {
        let width = self.left_card_width();
        if width > 0.0 {
            width + crate::layout::CARD_MARGIN
        } else {
            0.0
        }
    }

    /// What a panel beside the editor takes out of the middle section, gap included.
    pub(crate) fn vertical_panel_width(&self) -> f32 {
        if self.panel_visible && self.panel_position.is_vertical() {
            self.eff_sizes.panel_width + crate::layout::CARD_MARGIN
        } else {
            0.0
        }
    }

    /// The secondary side bar's card and its gap.
    fn aux_with_gap(&self) -> f32 {
        if self.aux_drawn() {
            self.eff_sizes.aux + crate::layout::CARD_MARGIN
        } else {
            0.0
        }
    }

    /// Where the middle section starts, from the row's left edge.
    pub(crate) fn middle_left(&self) -> f32 {
        let m = crate::layout::CARD_MARGIN;
        m + match self.sidebar_position {
            SideBarPosition::Left => self.left_card_slot(),
            SideBarPosition::Right => self.aux_with_gap(),
        }
    }

    /// How far the middle section's right edge is from the row's right edge.
    pub(crate) fn middle_right_inset(&self) -> f32 {
        let m = crate::layout::CARD_MARGIN;
        m + match self.sidebar_position {
            SideBarPosition::Left => self.aux_with_gap(),
            SideBarPosition::Right => self.left_card_slot(),
        }
    }
}
