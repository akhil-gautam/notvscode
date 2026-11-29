//! The "Focus on {0} View" commands. VS Code's `registerFocusViewAction` (1.143.0 WB 7651325,
//! called from `onViewDescriptorsAdded`, WB 7644138) gives every view added to a container the
//! command `view.focusCommand?.id ?? view.id + ".focus"`, titled "Focus on {name} View"
//! (nls 28683), filed under the container's title, listed in the palette while the view's `when`
//! holds, and running `openView(view.id, true)`: the container shows, the view opens expanded
//! and takes the focus. One row per view the app implements; the palette rows are the
//! generator's HAND_READ rows (`scripts/gen_palette_fixture.py`).
//!
//! Not here: the Debug Console (`workbench.panel.repl.view`, listed while `debuggersAvailable`)
//! and Ports (`~remote.forwardedPorts`), whose panel tabs are placeholders; the Source Control
//! Repositories and Graph views and the Run and Debug, Extensions and Test views, which the app
//! does not have.
use crate::{
    commands::register_on_workbench,
    globals::AppHandler,
    panel::PanelView,
    panes::{FOLDERS, OUTLINE, TIMELINE},
    workbench::Workbench,
};
use gpui::{Context, Window};
use nv_command::Registry;
use nv_keymap::{ContextKeys, WhenExpr};
use std::sync::OnceLock;

type Run = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);

/// A view's focus command: id, the container's title (the category), the title, and what opens
/// and focuses the view.
pub struct FocusView {
    pub command: &'static str,
    pub container: &'static str,
    pub title: &'static str,
    run: Run,
}

const fn row(
    command: &'static str,
    container: &'static str,
    title: &'static str,
    run: Run,
) -> FocusView {
    FocusView {
        command,
        container,
        title,
        run,
    }
}

/// The Folders view's focus command while no folder is open. The Explorer then shows the empty
/// view instead (`createEmptyViewDescriptor`, 1.143.0 WB 16663333), which keeps the focus command
/// `workbench.explorer.fileView.focus` but is named `DO.NAME` = H(20658,"No Folder Opened")
/// (WB 16661100), so the command reads "Focus on No Folder Opened View".
pub const NO_FOLDER_FOCUS_TITLE: &str = "Explorer: Focus on No Folder Opened View";

/// The palette label of `id` where it differs from its registered title under `ctx`: the Folders
/// view's focus command in a window with no folder open ([`NO_FOLDER_FOCUS_TITLE`]).
pub fn palette_label(id: &str, ctx: &ContextKeys) -> Option<&'static str> {
    static EMPTY: OnceLock<Option<WhenExpr>> = OnceLock::new();
    let empty = EMPTY.get_or_init(|| WhenExpr::parse("workbenchState == 'empty'").ok());
    (id == "workbench.explorer.fileView.focus" && empty.as_ref().is_some_and(|e| e.eval(ctx)))
        .then_some(NO_FOLDER_FOCUS_TITLE)
}

/// The views, from their 1.143.0 descriptors: the Explorer's (container `JOe`, "Explorer",
/// WB 16664913: Open Editors and Folders WB 16662950, Outline WB 19141502, Timeline WB 19364594),
/// Search (`fks`, WB 16804284), Source Control's Changes (`workbench.scm`, name "Changes", in
/// "Source Control", WB 16987469), the panel's Problems, Output and Terminal (WB 17332240,
/// 17493306, 17811399, each in a container of its own name) and the References extension's
/// view (`references-view.tree`, "Reference Search Results", container "References", `when:
/// reference-list.isActive`).
pub const FOCUS_VIEWS: &[FocusView] = &[
    row(
        "workbench.files.action.focusOpenEditorsView",
        "Explorer",
        "Focus on Open Editors View",
        Workbench::focus_open_editors,
    ),
    row(
        "workbench.explorer.fileView.focus",
        "Explorer",
        "Focus on Folders View",
        Workbench::focus_folders,
    ),
    row(
        "outline.focus",
        "Explorer",
        "Focus on Outline View",
        Workbench::focus_outline,
    ),
    row(
        "timeline.focus",
        "Explorer",
        "Focus on Timeline View",
        Workbench::focus_timeline,
    ),
    row(
        "workbench.view.search.focus",
        "Search",
        "Focus on Search View",
        Workbench::show_search,
    ),
    row(
        "workbench.scm.focus",
        "Source Control",
        "Focus on Changes View",
        Workbench::show_scm,
    ),
    row(
        "workbench.panel.markers.view.focus",
        "Problems",
        "Focus on Problems View",
        Workbench::focus_problems_view,
    ),
    row(
        "workbench.panel.output.focus",
        "Output",
        "Focus on Output View",
        |wb, window, cx| wb.focus_panel_view(PanelView::Output, window, cx),
    ),
    row(
        "terminal.focus",
        "Terminal",
        "Focus on Terminal View",
        Workbench::focus_terminal,
    ),
    row(
        "references-view.tree.focus",
        "References",
        "Focus on Reference Search Results View",
        Workbench::show_references_view,
    ),
];

pub(crate) fn register_focus_view_commands(reg: &mut Registry<AppHandler>) {
    for v in FOCUS_VIEWS {
        register_on_workbench(reg, v.command, v.title, Some(v.container), v.run);
    }
}

impl Workbench {
    /// `workbench.explorer.fileView.focus`: show the Explorer, expand the Folders pane and
    /// focus the tree.
    pub fn focus_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.set_visible(FOLDERS, true);
        self.panes.set_collapsed(FOLDERS, false);
        self.focus_explorer(window, cx);
    }

    /// `openView(id, true)` of a panel view: the panel shows that view and has the focus (the
    /// Terminal view takes it itself, creating a terminal when there is none).
    pub fn focus_panel_view(
        &mut self,
        view: PanelView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel_view = view;
        self.show_panel(window, cx);
    }

    /// Whether an Explorer pane (Folders, Outline, Timeline) shows only its header.
    #[doc(hidden)]
    pub fn explorer_pane_collapsed(&self, id: &str) -> bool {
        debug_assert!([FOLDERS, OUTLINE, TIMELINE].contains(&id));
        self.panes.is_collapsed(id)
    }

    /// Collapse or expand an Explorer pane, as a click on its header does.
    #[doc(hidden)]
    pub fn set_explorer_pane_collapsed(&mut self, id: &str, collapsed: bool) {
        self.panes.set_collapsed(id, collapsed);
    }
}
