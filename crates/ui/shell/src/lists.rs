//! The list service (VS Code's `IListService`): which list owns the keyboard, the list keys
//! that list scopes (`listFocus`, `listHasSelectionOrFocus`), and the `list.*` commands, which
//! act on that list alone (`accessor.get(IListService).lastFocusedList`) and do nothing on a
//! list that does not support them.
//!
//! The Changes list of Source Control, the Problems tree and the terminal tabs list are
//! registered here too (they hold the keyboard focus like the Explorer's tree). The other
//! lists of the workbench (search results, references, peek, the breadcrumb picker, quick
//! input) take their keys in their own element's key handler, which only runs while that
//! element has the focus, and never set `listFocus`; the `list.*` commands find no list there
//! and do nothing.
use crate::commands::register_on_workbench as register;
use crate::globals::AppHandler;
use crate::workbench::Workbench;
use gpui::{App, Context, Window};
use nv_command::Registry;
use nv_keymap::ContextKeys;

/// The list that has the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusedList {
    /// The Explorer's folder tree.
    Explorer,
    /// The Explorer's Open Editors list.
    OpenEditors,
    /// The notification center's list.
    NotificationCenter,
    /// A toast: each is a one-row notifications list of its own.
    NotificationToast,
    /// The Keyboard Shortcuts editor's table.
    Keybindings,
    /// The Source Control view's Changes tree (group rows and files).
    Scm,
    /// The Problems panel's tree (files and their markers).
    Problems,
    /// The terminal tabs list.
    TerminalTabs,
    /// The Outline view's tree.
    Outline,
    /// The Timeline view's list.
    Timeline,
}

/// How many rows `list.focusPageDown` and `list.focusPageUp` move.
const PAGE_ROWS: usize = 10;

/// The row a move lands on, with `len` rows and `current` the focused one (none: the first
/// row for a move down, the last for a move up). `None` when there are no rows.
pub(crate) fn move_row(current: Option<usize>, len: usize, mv: ListMove) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    Some(match (mv, current) {
        (ListMove::First, _) => 0,
        (ListMove::Last, _) => last,
        (ListMove::Down, None) | (ListMove::PageDown, None) => 0,
        (ListMove::Up, None) | (ListMove::PageUp, None) => last,
        (ListMove::Down, Some(i)) => (i + 1).min(last),
        (ListMove::Up, Some(i)) => i.saturating_sub(1),
        (ListMove::PageDown, Some(i)) => (i + PAGE_ROWS).min(last),
        (ListMove::PageUp, Some(i)) => i.saturating_sub(PAGE_ROWS),
    })
}

/// A move of the focus within a list (the `list.focus*` commands).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListMove {
    Down,
    Up,
    First,
    Last,
    PageDown,
    PageUp,
}

/// A `list.*` command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListCommand {
    Move(ListMove),
    Expand,
    Collapse,
    CollapseAll,
    ToggleExpand,
    Select,
    Clear,
}

impl Workbench {
    /// The list that owns the keyboard, if any (VS Code's `lastFocusedList` while `listFocus`
    /// holds).
    pub fn focused_list(&self, cx: &App) -> Option<FocusedList> {
        if self.keybindings_table_focused(cx) {
            Some(FocusedList::Keybindings)
        } else if self.notif.focused.is_some() {
            Some(if self.notif.center_visible {
                FocusedList::NotificationCenter
            } else {
                FocusedList::NotificationToast
            })
        } else if self.open_editors.focused && self.open_editors.visible {
            Some(FocusedList::OpenEditors)
        } else if self.outline.focused && !self.panes.is_collapsed(crate::panes::OUTLINE) {
            Some(FocusedList::Outline)
        } else if self.timeline.focused && !self.panes.is_collapsed(crate::panes::TIMELINE) {
            Some(FocusedList::Timeline)
        } else if self.explorer_focused && self.explorer.is_some() {
            Some(FocusedList::Explorer)
        } else if self.scm_list_focused() {
            Some(FocusedList::Scm)
        } else if self.problems_focused && self.panel_visible {
            Some(FocusedList::Problems)
        } else if self.tabs_focused && self.panel_visible {
            Some(FocusedList::TerminalTabs)
        } else {
            None
        }
    }

    /// The keys every list binds in its own scope: they hold only in the focused list.
    pub(crate) fn write_list_context(&self, keys: &mut ContextKeys, cx: &App) {
        let list = self.focused_list(cx);
        keys.set_bool("listFocus", list.is_some());
        let has_selection_or_focus = match list {
            Some(FocusedList::Explorer) => self
                .explorer
                .as_ref()
                .is_some_and(|e| e.tree.selected().is_some()),
            Some(FocusedList::OpenEditors) => crate::open_editors::row_count(self) > 0,
            // A notification row has the focus.
            Some(
                FocusedList::NotificationCenter
                | FocusedList::NotificationToast
                | FocusedList::Keybindings
                | FocusedList::TerminalTabs,
            ) => true,
            Some(FocusedList::Scm) => !self.scm_rows().is_empty(),
            Some(FocusedList::Problems) => !self.problem_rows().is_empty(),
            Some(FocusedList::Outline) => !self.outline_rows().is_empty(),
            Some(FocusedList::Timeline) => !self.timeline.items.is_empty(),
            None => false,
        };
        keys.set_bool("listHasSelectionOrFocus", has_selection_or_focus);
    }

    /// Runs a `list.*` command on the focused list.
    pub(crate) fn run_list_command(
        &mut self,
        command: ListCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.focused_list(cx) {
            Some(FocusedList::Explorer) => self.explorer_list_command(command, window, cx),
            Some(FocusedList::OpenEditors) => self.open_editors_list_command(command, window, cx),
            // A plain list: the moves only. `expand`, `collapse` and `collapseAll` are for
            // trees (the bundle's handlers check `instanceof` the tree classes); `select` and
            // `toggleExpand` set a selection that the notifications list clears at once
            // (`onDidChangeSelection(l=>{l.indexes.length>0&&r.setSelection([])})`); `clear`
            // is shadowed by `notifications.hideList` on escape.
            Some(FocusedList::NotificationCenter) => {
                if let ListCommand::Move(mv) = command {
                    self.notification_list_move(mv, window, cx);
                }
            }
            // A toast's list has a single row: every move stays on it.
            Some(FocusedList::NotificationToast) | None => {}
            // The table moves its selection; Enter (`list.select`) opens the row, which is
            // what the table's `onDidOpen` does with it.
            Some(FocusedList::Keybindings) => self.keybindings_list_command(command, window, cx),
            Some(FocusedList::Scm) => self.scm_list_command(command, window, cx),
            Some(FocusedList::Outline) => self.outline_list_command(command, window, cx),
            Some(FocusedList::Timeline) => self.timeline_list_command(command, window, cx),
            Some(FocusedList::Problems) => self.problems_list_command(command, window, cx),
            Some(FocusedList::TerminalTabs) => self.terminal_tabs_list_command(command, window, cx),
        }
    }
}

pub(crate) fn register_list_commands(reg: &mut Registry<AppHandler>) {
    use ListCommand as C;
    use ListMove as M;
    for (id, title, command) in [
        ("list.focusDown", "Focus Down", C::Move(M::Down)),
        ("list.focusUp", "Focus Up", C::Move(M::Up)),
        ("list.focusFirst", "Focus First", C::Move(M::First)),
        ("list.focusAnyFirst", "Focus First Child", C::Move(M::First)),
        ("list.focusLast", "Focus Last", C::Move(M::Last)),
        ("list.focusAnyLast", "Focus Last Child", C::Move(M::Last)),
        (
            "list.focusPageDown",
            "Focus Page Down",
            C::Move(M::PageDown),
        ),
        ("list.focusPageUp", "Focus Page Up", C::Move(M::PageUp)),
        ("list.expand", "Expand", C::Expand),
        ("list.collapse", "Collapse", C::Collapse),
        ("list.collapseAll", "Collapse All", C::CollapseAll),
        ("list.toggleExpand", "Toggle Expand", C::ToggleExpand),
        ("list.select", "Select", C::Select),
        ("list.clear", "Clear", C::Clear),
    ] {
        register(reg, id, title, None, move |wb, window, cx| {
            wb.run_list_command(command, window, cx)
        });
    }
}
