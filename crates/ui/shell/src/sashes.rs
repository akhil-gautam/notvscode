//! The sashes between the parts: dragging them sizes the side bar, the secondary side bar and
//! the panel (`part_sizes` holds the rules), a double click restores a default size, and
//! `increaseViewSize` / `decreaseViewSize` step the focused part.
use crate::{
    globals::ThemeExt,
    layout::{CARD_MARGIN, PanelPosition, SideBarPosition, TITLE_BAR_HEIGHT},
    part_sizes::{DragOutcome, Part, PartSizes, RESIZE_INCREMENT, Shown},
    workbench::Workbench,
};
use gpui::{App, Context, DragMoveEvent, ElementId, Window};
use nv_widgets::sash::SashDrag;
use std::time::Duration;

/// The element id of the sash of `part`; also its test selector.
pub(crate) fn sash_id(part: Part) -> &'static str {
    match part {
        Part::SideBar => "sash-sidebar",
        Part::AuxBar => "sash-aux",
        Part::Panel => "sash-panel",
    }
}

fn part_of(id: &ElementId) -> Option<Part> {
    [Part::SideBar, Part::AuxBar, Part::Panel]
        .into_iter()
        .find(|p| *id == ElementId::from(sash_id(*p)))
}

impl Workbench {
    /// The sizes of the side bar, the secondary side bar and the panel (7C saves these).
    pub fn part_sizes(&self) -> PartSizes {
        self.sizes
    }

    /// Set all three sizes (7C restores them); they stay as set until a sash is double
    /// clicked, whatever the window does.
    pub fn set_part_sizes(&mut self, sizes: PartSizes, cx: &mut Context<Self>) {
        self.sizes = sizes;
        self.panel_width_sized = true;
        self.sized = [Part::SideBar, Part::AuxBar, Part::Panel]
            .into_iter()
            .collect();
        cx.notify();
    }

    /// The strip's thickness and its hover paint's, from `workbench.sash.size`.
    pub(crate) fn sash_sizes(&self) -> (f32, f32) {
        nv_widgets::sash::sizes_from_setting(
            self.settings
                .value("workbench.sash.size")
                .and_then(|v| v.as_f64()),
        )
    }

    pub(crate) fn sash_style(&self, cx: &App) -> nv_widgets::sash::SashStyle {
        nv_widgets::sash::SashStyle {
            hover: crate::theme_ext::color(cx.theme(), "sash.hoverBorder"),
            hover_size: self.sash_sizes().1,
            hover_delay: self.sash_hover_delay(),
        }
    }

    /// `workbench.sash.hoverDelay`, 0 to 2000 ms.
    pub(crate) fn sash_hover_delay(&self) -> Duration {
        let ms = self
            .settings
            .value("workbench.sash.hoverDelay")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .map_or(nv_widgets::sash::SASH_HOVER_DELAY_MS as f64, |v| {
                v.clamp(0.0, 2000.0)
            });
        Duration::from_millis(ms as u64)
    }

    fn shown_parts(&self) -> Shown {
        Shown {
            sidebar: self.sidebar_visible,
            aux: self.aux_visible,
            panel: self.panel_visible,
        }
    }

    /// The extent a part shares with the editor beside it, in a content row of
    /// `(width, height)` (the card area under the title bar, margins included).
    fn available(&self, part: Part, row: (f32, f32)) -> f32 {
        let inner_w = row.0 - 2.0 * CARD_MARGIN;
        let sidebar = if self.sidebar_drawn() {
            self.eff_sizes.sidebar
        } else {
            0.0
        };
        let aux = if self.aux_drawn() {
            self.eff_sizes.aux + CARD_MARGIN
        } else {
            0.0
        };
        let beside = self.vertical_panel_width();
        match part {
            Part::SideBar => inner_w - self.activity_bar_width() - CARD_MARGIN - aux - beside,
            Part::AuxBar => {
                inner_w - self.activity_bar_width() - sidebar - 2.0 * CARD_MARGIN - beside
            }
            Part::Panel if self.panel_position.is_vertical() => {
                inner_w - self.activity_bar_width() - sidebar - 2.0 * CARD_MARGIN - aux
            }
            Part::Panel => row.1 - 2.0 * CARD_MARGIN,
        }
    }

    /// The row the cards sit in, as far as the window size says.
    fn row_extent(&self, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        let status = self.status_bar_height();
        (
            vp.width.as_f32(),
            vp.height.as_f32() - TITLE_BAR_HEIGHT - status,
        )
    }

    /// Run once per render: parts nobody sized follow the window's defaults, and a window
    /// too narrow for the shown parts shrinks them toward their minimums (none is ever hidden
    /// for want of room, as in VS Code's split view, also with a panel at the left or right).
    /// What is drawn is `eff_sizes`; the stored sizes keep what the user chose.
    pub(crate) fn sync_part_sizes(&mut self, window: &Window) {
        let vp = window.viewport_size();
        let defaults = PartSizes::defaults((vp.width.as_f32(), vp.height.as_f32()));
        for part in [Part::SideBar, Part::AuxBar, Part::Panel] {
            if !self.sized.contains(&part) {
                self.sizes.set(part, defaults.get(part));
            }
        }
        if !self.panel_width_sized {
            self.sizes.panel_width = defaults.panel_width;
        }
        let mut eff = self.sizes;
        let shown = self.shown_parts();
        let (w, h) = self.row_extent(window);
        // The left card (and its gap) is there when the activity bar or the side bar is.
        let left_card = if shown.sidebar || self.activity_bar_width() > 0.0 {
            self.activity_bar_width() + CARD_MARGIN
        } else {
            0.0
        };
        let row = w - 2.0 * CARD_MARGIN - left_card - if shown.aux { CARD_MARGIN } else { 0.0 };
        eff.fit_row_pos(row, shown, self.panel_position);
        eff.fit_column(h - 2.0 * CARD_MARGIN, shown, self.panel_position);
        self.eff_sizes = eff;
    }

    /// Tell the chat how wide it is drawn: with room it shows its sessions beside it, at the
    /// window's outer edge.
    pub(crate) fn sync_chat_room(&mut self, window: &Window, cx: &mut Context<Self>) {
        let width = if !self.aux_drawn() {
            0.0
        } else if self.aux_maximized() {
            let left = self.left_card_width();
            let gap = if left > 0.0 { CARD_MARGIN } else { 0.0 };
            self.row_extent(window).0 - 2.0 * CARD_MARGIN - left - gap
        } else {
            self.eff_sizes.aux
        };
        let on_left = self.sidebar_position == SideBarPosition::Right;
        // Without the card's border.
        self.agent_panel
            .update(cx, |p, _| p.set_room(width - 2.0, on_left));
    }

    /// A drag of a part's sash: the pointer is at `ev`'s position inside the card row `ev.bounds`.
    pub(crate) fn sash_drag(
        &mut self,
        ev: &DragMoveEvent<SashDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(part) = part_of(&ev.drag(cx).id) else {
            return;
        };
        let row = ev.bounds;
        let (w, h) = (row.size.width.as_f32(), row.size.height.as_f32());
        let x = (ev.event.position.x - row.origin.x).as_f32();
        let y = (ev.event.position.y - row.origin.y).as_f32();
        let half = CARD_MARGIN / 2.0;
        let (side, pos) = (self.sidebar_position, self.panel_position);
        // The part's size if its edge were under the pointer (the sash is centred in the gap).
        let (target, visible) = match part {
            Part::SideBar => (
                match side {
                    SideBarPosition::Left => x - (CARD_MARGIN + self.activity_bar_width() + half),
                    SideBarPosition::Right => {
                        w - CARD_MARGIN - self.activity_bar_width() - half - x
                    }
                },
                self.sidebar_visible,
            ),
            Part::AuxBar => (
                match side {
                    SideBarPosition::Left => w - CARD_MARGIN - half - x,
                    SideBarPosition::Right => x - CARD_MARGIN - half,
                },
                self.aux_visible,
            ),
            Part::Panel => (
                match pos {
                    PanelPosition::Bottom => h - CARD_MARGIN - half - y,
                    PanelPosition::Top => y - half,
                    PanelPosition::Left => x - self.middle_left() - half,
                    PanelPosition::Right => w - self.middle_right_inset() - half - x,
                },
                self.panel_visible,
            ),
        };
        let start = if visible {
            self.eff_sizes.get_at(part, pos)
        } else {
            0.0
        };
        let outcome = PartSizes::drag(
            part,
            pos,
            self.available(part, (w, h)),
            start,
            target - start,
            visible,
        );
        match outcome {
            DragOutcome::Keep => {}
            // Every pointer move past the snap point repeats the outcome; hide once.
            DragOutcome::Hide if !visible => {}
            DragOutcome::Hide => match part {
                Part::SideBar => self.hide_sidebar(window, cx),
                Part::AuxBar => self.set_aux_visible(false, window, cx),
                Part::Panel => self.hide_panel(window, cx),
            },
            DragOutcome::Size(v) => {
                self.sizes.set_at(part, pos, v);
                self.mark_sized(part);
                self.eff_sizes.set_at(part, pos, v);
                match part {
                    Part::SideBar => self.sidebar_visible = true,
                    Part::AuxBar => self.aux_visible = true,
                    Part::Panel => self.panel_visible = true,
                }
                self.note_session_dirty(cx);
                cx.notify();
            }
        }
    }

    /// The user sized `part` (at the panel's current orientation).
    fn mark_sized(&mut self, part: Part) {
        if part == Part::Panel && self.panel_position.is_vertical() {
            self.panel_width_sized = true;
        } else {
            self.sized.insert(part);
        }
    }

    /// A double click on a sash: the part's default size again.
    pub(crate) fn reset_part_size(&mut self, part: Part, cx: &mut Context<Self>) {
        if part == Part::Panel && self.panel_position.is_vertical() {
            self.panel_width_sized = false;
        } else {
            self.sized.remove(&part);
        }
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// The part the keyboard focus is in, if it is one of the three.
    pub(crate) fn focused_sized_part(&self, window: &Window, cx: &gpui::App) -> Option<Part> {
        let handle = window.focused(cx)?;
        self.part_of_focus(&handle, cx)
    }

    /// `workbench.action.increaseViewSize` and `decreaseViewSize` (`resizePart`): the focused
    /// part grows or shrinks by [`RESIZE_INCREMENT`], within its limits. In the editor the
    /// active group is resized when there are several; when it cannot change along an axis
    /// (or there is one group) the editor part is.
    pub fn resize_focused_part(&mut self, grow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let step = if grow {
            RESIZE_INCREMENT
        } else {
            -RESIZE_INCREMENT
        };
        if let Some(part) = self.focused_sized_part(window, cx) {
            self.resize_part_by(part, step, window);
            self.note_session_dirty(cx);
            cx.notify();
            return;
        }
        if self.focused_part(window, cx) != Some(crate::focus_parts::FocusPart::Editor) {
            return;
        }
        let (mut dw, mut dh) = (step, step);
        if self.groups.len() > 1 {
            let active = self.groups.active_index();
            let (aw, ah) = self.groups.resize_group(active, step, step);
            // `(r && u === m || n && l === p)`: an axis the group could not move goes to the
            // editor part.
            if aw != 0.0 {
                dw = 0.0;
            }
            if ah != 0.0 {
                dh = 0.0;
            }
        }
        self.resize_editor_part(dw, dh, window);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// `part` by `delta` px at the panel's current orientation, within its limits.
    fn resize_part_by(&mut self, part: Part, delta: f32, window: &Window) {
        let pos = self.panel_position;
        let (min, max) =
            PartSizes::limits(part, pos, self.available(part, self.row_extent(window)));
        let current = self.eff_sizes.get_at(part, pos);
        let size = (current + delta).clamp(min, max);
        self.sizes.set_at(part, pos, size);
        self.mark_sized(part);
        self.eff_sizes.set_at(part, pos, size);
    }

    /// `resizeView(editorPartView, ...)`: the editor part fills what the others leave, so it
    /// grows by what its neighbour along the axis gives up: the panel along the height when it
    /// is above or below, along the width the panel at the side, else the side bar or the
    /// secondary side bar beside the editor.
    fn resize_editor_part(&mut self, dw: f32, dh: f32, window: &Window) {
        use crate::layout::SideBarPosition;
        if dw != 0.0 {
            let pos = self.panel_position;
            let neighbour = if self.panel_visible && pos.is_vertical() {
                Some(Part::Panel)
            } else if self.sidebar_drawn() && self.sidebar_position == SideBarPosition::Right {
                Some(Part::SideBar)
            } else if self.aux_drawn() {
                Some(Part::AuxBar)
            } else if self.sidebar_drawn() {
                Some(Part::SideBar)
            } else {
                None
            };
            if let Some(part) = neighbour {
                self.resize_part_by(part, -dw, window);
            }
        }
        if dh != 0.0 && self.panel_visible && !self.panel_position.is_vertical() {
            self.resize_part_by(Part::Panel, -dh, window);
        }
    }
}

pub(crate) fn register_sash_commands(reg: &mut nv_command::Registry<crate::globals::AppHandler>) {
    use crate::commands::register_on_workbench;
    register_on_workbench(
        reg,
        "workbench.action.increaseViewSize",
        "Increase Current View Size",
        None,
        |wb, window, cx| wb.resize_focused_part(true, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.decreaseViewSize",
        "Decrease Current View Size",
        None,
        |wb, window, cx| wb.resize_focused_part(false, window, cx),
    );
}
