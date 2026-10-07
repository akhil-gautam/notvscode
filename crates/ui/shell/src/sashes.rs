//! The sashes between the parts: dragging them sizes the side bar, the secondary side bar and
//! the panel (`part_sizes` holds the rules), a double click restores a default size, and
//! `increaseViewSize` / `decreaseViewSize` step the focused part.
use crate::{
    globals::ThemeExt,
    layout::{ACTIVITY_BAR_WIDTH, CARD_MARGIN, PanelPosition, STATUS_BAR_HEIGHT, TITLE_BAR_HEIGHT},
    part_sizes::{DragOutcome, Part, PartSizes, RESIZE_INCREMENT, Shown},
    workbench::Workbench,
};
use gpui::{App, Context, DragMoveEvent, ElementId, Window};
use nv_widgets::sash::SashDrag;
use std::time::Duration;

/// Where the panel is. Only the bottom is drawn today.
const PANEL_POSITION: PanelPosition = PanelPosition::Bottom;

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
        let sidebar = if self.sidebar_visible {
            self.eff_sizes.sidebar
        } else {
            0.0
        };
        let aux = if self.aux_visible {
            self.eff_sizes.aux + CARD_MARGIN
        } else {
            0.0
        };
        match part {
            Part::SideBar => inner_w - ACTIVITY_BAR_WIDTH - CARD_MARGIN - aux,
            Part::AuxBar => inner_w - ACTIVITY_BAR_WIDTH - sidebar - 2.0 * CARD_MARGIN,
            Part::Panel => row.1 - 2.0 * CARD_MARGIN,
        }
    }

    /// The row the cards sit in, as far as the window size says.
    fn row_extent(&self, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        let status = if self.status.visible {
            STATUS_BAR_HEIGHT
        } else {
            0.
        };
        (
            vp.width.as_f32(),
            vp.height.as_f32() - TITLE_BAR_HEIGHT - status,
        )
    }

    /// Run once per render: parts nobody sized follow the window's defaults, and a window
    /// too narrow for the shown parts shrinks them toward their minimums (none is hidden, as
    /// in VS Code's split view). What is drawn is `eff_sizes`; the stored sizes keep what the
    /// user chose.
    pub(crate) fn sync_part_sizes(&mut self, window: &Window) {
        let vp = window.viewport_size();
        let defaults = PartSizes::defaults((vp.width.as_f32(), vp.height.as_f32()));
        for part in [Part::SideBar, Part::AuxBar, Part::Panel] {
            if !self.sized.contains(&part) {
                self.sizes.set(part, defaults.get(part));
            }
        }
        let mut eff = self.sizes;
        let shown = self.shown_parts();
        let (w, h) = self.row_extent(window);
        let row = w
            - 2.0 * CARD_MARGIN
            - ACTIVITY_BAR_WIDTH
            - CARD_MARGIN
            - if shown.aux { CARD_MARGIN } else { 0.0 };
        eff.fit_row(row, shown);
        eff.fit_column(h - 2.0 * CARD_MARGIN, shown, PANEL_POSITION);
        self.eff_sizes = eff;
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
        // The part's size if its edge were under the pointer (the sash is centred in the gap).
        let (target, visible) = match part {
            Part::SideBar => (
                x - (CARD_MARGIN + ACTIVITY_BAR_WIDTH + half),
                self.sidebar_visible,
            ),
            Part::AuxBar => (w - CARD_MARGIN - half - x, self.aux_visible),
            Part::Panel => (h - CARD_MARGIN - half - y, self.panel_visible),
        };
        let start = if visible {
            self.eff_sizes.get(part)
        } else {
            0.0
        };
        let outcome = PartSizes::drag(
            part,
            PANEL_POSITION,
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
                self.sizes.set(part, v);
                self.sized.insert(part);
                self.eff_sizes.set(part, v);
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

    /// A double click on a sash: the part's default size again.
    pub(crate) fn reset_part_size(&mut self, part: Part, cx: &mut Context<Self>) {
        self.sized.remove(&part);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// The part the keyboard focus is in, if it is one of the three.
    pub(crate) fn focused_part(&self, window: &Window, cx: &gpui::App) -> Option<Part> {
        let handle = window.focused(cx)?;
        self.part_of_focus(&handle, cx)
    }

    /// `workbench.action.increaseViewSize` and `decreaseViewSize`: the focused part grows or
    /// shrinks by [`RESIZE_INCREMENT`], within its limits.
    pub fn resize_focused_part(&mut self, grow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = self.focused_part(window, cx) else {
            return;
        };
        let (min, max) = PartSizes::limits(
            part,
            PANEL_POSITION,
            self.available(part, self.row_extent(window)),
        );
        let current = self.eff_sizes.get(part);
        let step = if grow {
            RESIZE_INCREMENT
        } else {
            -RESIZE_INCREMENT
        };
        let size = (current + step).clamp(min, max);
        self.sizes.set(part, size);
        self.sized.insert(part);
        self.eff_sizes.set(part, size);
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// `workbench.action.focusSideBar`: the side bar's view takes the focus, showing the
    /// side bar first if it was hidden.
    pub fn focus_side_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::search_view::SidebarView;
        match self.sidebar_view {
            SidebarView::Search => self.show_search(window, cx),
            SidebarView::Scm => self.show_scm(window, cx),
            view @ (SidebarView::RunAndDebug
            | SidebarView::Extensions
            | SidebarView::References) => self.show_sidebar_view(view, window, cx),
            SidebarView::Explorer => self.focus_explorer(window, cx),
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
    register_on_workbench(
        reg,
        "workbench.action.focusSideBar",
        "Focus into Primary Side Bar",
        Some("View"),
        |wb, window, cx| wb.focus_side_bar(window, cx),
    );
}
