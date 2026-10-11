//! Full screen and the focus-part commands: Focus into Primary Side Bar / Panel / Secondary
//! Side Bar, and Focus Next / Previous Part (F6, Shift+F6). VS Code 1.141.0's
//! `focusNextOrPreviousPart` and `findVisibleNeighbour` (`workbench.desktop.main.js`).
use crate::{globals::AppHandler, search_view::SidebarView, workbench::Workbench};
use gpui::{App, Context, Window};
use nv_command::Registry;

/// The parts that can take the keyboard focus. The activity bar and the status bar belong to
/// the keyboard-focus work of the bars, which is not built; they are not in this enum and F6
/// skips them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusPart {
    Editor,
    SideBar,
    Panel,
    AuxiliaryBar,
}

/// The ring `findVisibleNeighbour` walks, forward: editor, panel, auxiliary bar, status bar,
/// activity bar, side bar. `None` is a part that cannot take focus here.
const RING: [Option<FocusPart>; 6] = [
    Some(FocusPart::Editor),
    Some(FocusPart::Panel),
    Some(FocusPart::AuxiliaryBar),
    None,
    None,
    Some(FocusPart::SideBar),
];

/// The part F6 (`forward`) or Shift+F6 moves the focus to: the first visible one after
/// `current` in the ring, or the editor. No current part means the editor
/// (`e.focusPart(n ? findVisibleNeighbour(...) : "workbench.parts.editor")`).
pub fn next_part(
    current: Option<FocusPart>,
    forward: bool,
    visible: impl Fn(FocusPart) -> bool,
) -> FocusPart {
    let Some(current) = current else {
        return FocusPart::Editor;
    };
    let Some(mut at) = RING.iter().position(|p| *p == Some(current)) else {
        return FocusPart::Editor;
    };
    for _ in 0..RING.len() {
        at = if forward {
            (at + 1) % RING.len()
        } else {
            (at + RING.len() - 1) % RING.len()
        };
        match RING[at] {
            Some(FocusPart::Editor) => return FocusPart::Editor,
            Some(part) if visible(part) => return part,
            _ => {}
        }
    }
    FocusPart::Editor
}

impl Workbench {
    pub(crate) fn part_visible(&self, part: FocusPart) -> bool {
        match part {
            FocusPart::Editor => true,
            FocusPart::SideBar => self.sidebar_visible,
            FocusPart::Panel => self.panel_visible,
            FocusPart::AuxiliaryBar => self.aux_visible,
        }
    }

    /// The part the keyboard focus is in: the panel, the side bar (its views), the secondary
    /// side bar (the chat), else the editor part. `None` while nothing in the window has focus.
    pub fn focused_part(&self, window: &Window, cx: &App) -> Option<FocusPart> {
        let handle = window.focused(cx)?;
        if self.panel_visible && self.panel_focused {
            return Some(FocusPart::Panel);
        }
        match self.part_of_focus(&handle, cx) {
            Some(crate::part_sizes::Part::Panel) => return Some(FocusPart::Panel),
            Some(crate::part_sizes::Part::AuxBar) => return Some(FocusPart::AuxiliaryBar),
            Some(crate::part_sizes::Part::SideBar) => return Some(FocusPart::SideBar),
            None => {}
        }
        if self.sidebar_visible {
            let in_side_bar = self.explorer_focus.contains_focused(window, cx)
                || self.open_editors.focus.contains_focused(window, cx)
                || self
                    .references
                    .as_ref()
                    .is_some_and(|v| v.focus.contains_focused(window, cx))
                || self
                    .search
                    .as_ref()
                    .is_some_and(|s| s.focus.contains_focused(window, cx));
            if in_side_bar {
                return Some(FocusPart::SideBar);
            }
        }
        Some(FocusPart::Editor)
    }

    /// `isCenteredLayout`, `isFullscreen`, `sideBarFocus` and `auxiliaryBarFocus`. `in_chat` is
    /// the chat view's own `inChat` key.
    pub(crate) fn write_layout_context(&self, keys: &mut nv_keymap::ContextKeys, in_chat: bool) {
        keys.set_bool("isCenteredLayout", self.is_centered());
        keys.set_bool("isFullscreen", self.fullscreen);
        keys.set_bool("inZenMode", self.zen_mode_active());
        let in_side_bar = self.explorer_focused
            || self.open_editors.focused
            || self.references.as_ref().is_some_and(|v| v.focused)
            || self.search.as_ref().is_some_and(|s| s.focused)
            || self
                .scm
                .view
                .as_ref()
                .is_some_and(|v| v.list_focused || v.input_focused);
        keys.set_bool("sideBarFocus", self.sidebar_visible && in_side_bar);
        keys.set_bool("auxiliaryBarFocus", self.aux_visible && in_chat);
    }

    /// Show `part` when it is hidden, then focus it.
    pub fn focus_part(&mut self, part: FocusPart, window: &mut Window, cx: &mut Context<Self>) {
        match part {
            FocusPart::Editor => self.focus_active_editor(window, cx),
            FocusPart::SideBar => {
                self.sidebar_visible = true;
                match self.sidebar_view {
                    SidebarView::Explorer => self.focus_explorer(window, cx),
                    SidebarView::Search => self.show_search(window, cx),
                    SidebarView::Scm => self.show_scm(window, cx),
                    SidebarView::References if self.references.is_some() => {
                        self.show_references_view(window, cx)
                    }
                    view => self.show_sidebar_view(view, window, cx),
                }
                self.note_session_dirty(cx);
            }
            FocusPart::Panel => self.show_panel(window, cx),
            FocusPart::AuxiliaryBar => self.set_aux_visible(true, window, cx),
        }
        cx.notify();
    }

    /// `focusNextOrPreviousPart`.
    fn focus_next_or_previous_part(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.focused_part(window, cx);
        let target = next_part(current, forward, |p| self.part_visible(p));
        self.focus_part(target, window, cx);
    }

    /// `workbench.action.toggleFullScreen`.
    pub fn toggle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        self.note_full_screen(window, cx);
        cx.notify();
    }

    /// The window's full-screen state, taken when it may have changed (a resize, or the
    /// command): leaving full screen while Zen Mode is what entered it leaves Zen Mode
    /// (bundle `onFullscreenChanged`: `transitionedToFullScreen && isZenModeActive() &&
    /// toggleZenMode()`). Nothing polls it per frame.
    pub(crate) fn note_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = window.is_fullscreen();
        if now == self.fullscreen {
            return;
        }
        self.fullscreen = now;
        cx.notify();
        if !now && self.zen.as_ref().is_some_and(|zen| zen.exit.to_full_screen) {
            self.leave_zen_mode(window, cx);
        }
    }
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    use crate::commands::register_on_workbench;
    register_on_workbench(
        reg,
        "workbench.action.toggleFullScreen",
        "Toggle Full Screen",
        Some("View"),
        |wb, window, cx| wb.toggle_full_screen(window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.focusSideBar",
        "Focus into Primary Side Bar",
        Some("View"),
        |wb, window, cx| wb.focus_part(FocusPart::SideBar, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.focusPanel",
        "Focus into Panel",
        Some("View"),
        |wb, window, cx| wb.focus_part(FocusPart::Panel, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.focusAuxiliaryBar",
        "Focus into Secondary Side Bar",
        Some("View"),
        |wb, window, cx| wb.focus_part(FocusPart::AuxiliaryBar, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.focusNextPart",
        "Focus Next Part",
        Some("View"),
        |wb, window, cx| wb.focus_next_or_previous_part(true, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.action.focusPreviousPart",
        "Focus Previous Part",
        Some("View"),
        |wb, window, cx| wb.focus_next_or_previous_part(false, window, cx),
    );
}
