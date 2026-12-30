//! The maximized secondary side bar (VS Code's `setAuxiliaryBarMaximized`): the chat takes the
//! room of the side bar, the editor and the panel, and gives it back as it was.
use crate::{globals::AppHandler, workbench::Workbench};
use gpui::{Context, Focusable, Window};
use nv_command::Registry;
use nv_workspace::session::AuxMaximized;

pub const MAXIMIZE_TITLE: &str = "Maximize Secondary Side Bar";
pub const RESTORE_TITLE: &str = "Restore Secondary Side Bar";

impl Workbench {
    pub fn aux_maximized(&self) -> bool {
        self.aux_maximized.is_some()
    }

    /// `setAuxiliaryBarMaximized`: shows the secondary side bar when it is hidden; either way
    /// the chat has the focus after.
    pub fn set_aux_maximized(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on == self.aux_maximized() {
            return;
        }
        if on {
            self.aux_maximized = Some(AuxMaximized {
                sidebar_visible: std::mem::take(&mut self.sidebar_visible),
                panel_visible: std::mem::take(&mut self.panel_visible),
            });
        } else {
            self.leave_aux_maximized(cx);
        }
        self.set_aux_visible(true, window, cx);
    }

    /// The parts hidden by maximizing come back; the focus stays where it is.
    pub(crate) fn leave_aux_maximized(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.aux_maximized.take() else {
            return;
        };
        self.sidebar_visible |= before.sidebar_visible;
        self.panel_visible |= before.panel_visible;
        self.note_session_dirty(cx);
        cx.notify();
    }

    /// Showing the side bar or the panel, by whichever way, ends the maximized state
    /// (`!e && this.setAuxiliaryBarMaximized(!1)` in `setSideBarHidden` and `setPanelHidden`).
    pub(crate) fn sync_aux_maximized(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_visible || self.panel_visible || !self.aux_visible {
            self.leave_aux_maximized(cx);
        }
    }

    /// `layoutService.focus()`: the maximized chat, else the active editor. For what closes
    /// and hands the focus back; opening an editor is [`Self::focus_active_editor`], which
    /// brings the editors back.
    pub(crate) fn focus_main_part(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.aux_maximized() {
            let input = self.agent_panel.read(cx).input().focus_handle(cx);
            window.focus(&input, cx);
        } else {
            self.focus_active_editor(window, cx);
        }
    }
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    use crate::commands::register_on_workbench;
    let view = Some("View");
    register_on_workbench(
        reg,
        "workbench.action.maximizeAuxiliaryBar",
        MAXIMIZE_TITLE,
        view,
        |wb, window, cx| wb.set_aux_maximized(true, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.restoreAuxiliaryBar",
        RESTORE_TITLE,
        view,
        |wb, window, cx| wb.set_aux_maximized(false, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.toggleMaximizedAuxiliaryBar",
        "Toggle Maximized Secondary Side Bar",
        view,
        |wb, window, cx| wb.set_aux_maximized(!wb.aux_maximized(), window, cx),
    );
}
