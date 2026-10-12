//! The "..." buttons: the editor group's (`MenuId.EditorTitle`), the side bar's views menu
//! (`MenuId.ViewContainerTitle`), the panel's (`MenuId.PanelTitle`) and the view "Hide" menus
//! (`MenuId.ViewTitleContext`). VS Code's "..." is its title menu minus the `navigation` group,
//! which is drawn inline as icons; the button is not drawn when nothing is left. The rows are
//! in `context_menus::MENU_ITEMS`; the menus are built when opened, not per frame.
//! Rows and groups are those of VS Code 1.141.0 (`N.EditorTitle` `appendMenuItem` calls and
//! `registerViewsVisibilityActionsForContainer` in `workbench.desktop.main.js`).
use crate::{
    context_menus::{
        EDITOR_TITLE, MENU_ITEMS, MenuRequest, MenuTarget, PANEL_TITLE, Restore,
        VIEW_CONTAINER_TITLE, VIEW_CONTAINER_TITLE_CONTEXT, VIEW_TITLE_CONTEXT, has_rows,
        pointer_anchor,
    },
    editor_picker::Scope,
    globals::{AppHandler, Commands},
    groups::register_targeted,
    search_view::SidebarView,
    workbench::Workbench,
};
use gpui::{Bounds, Context, Pixels, Window};
use nv_command::{Args, CommandId, CommandMeta, Registry};
use nv_keymap::ContextKeys;
use nv_widgets::context_menu::Rect;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// The views of the Explorer container: the id, the name and whether the user may hide it
/// (`canToggleVisibility`). Open Editors is hidden by default; Folders cannot be hidden.
pub const EXPLORER_VIEW_IDS: [(&str, &str, bool); 4] = [
    ("workbench.explorer.openEditorsView", "Open Editors", true),
    ("workbench.explorer.fileView", "Folders", false),
    ("outline", "Outline", true),
    ("timeline", "Timeline", true),
];

/// Whether a view's toggle may be used: it may be hidden at all, and hiding it leaves another
/// view visible (showing a view is always allowed).
pub fn view_toggle_enabled(can_toggle: bool, view_visible: bool, visible_views: usize) -> bool {
    can_toggle && (!view_visible || visible_views > 1)
}

/// Where the "..." buttons were last drawn, by name and group index, so a menu opens under
/// its button.
pub type ChromeBounds = Rc<RefCell<HashMap<(&'static str, usize), Bounds<Pixels>>>>;

// How many times the menu table was scanned for a "..." button's rows, for tests (per thread:
// a test's window lives on its test thread).
thread_local! {
    static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[doc(hidden)]
pub fn overflow_scan_count() -> usize {
    SCANS.with(std::cell::Cell::get)
}

/// The tooltip of every "..." (`toolbar/moreActions`).
pub const MORE_ACTIONS: &str = "More Actions...";

fn view_name(id: &str) -> &'static str {
    EXPLORER_VIEW_IDS
        .iter()
        .find(|(v, _, _)| *v == id)
        .map_or("", |(_, name, _)| name)
}

impl Workbench {
    fn explorer_view_visible(&self, id: &str) -> bool {
        match id {
            "workbench.explorer.openEditorsView" => self.open_editors_visible(),
            "outline" | "timeline" => self.panes.is_visible(id),
            // The Folders view cannot be hidden.
            _ => true,
        }
    }

    fn visible_explorer_views(&self) -> usize {
        EXPLORER_VIEW_IDS
            .iter()
            .filter(|(id, _, _)| self.explorer_view_visible(id))
            .count()
    }

    /// The keys the "..." menus' clauses read beyond the window's: the preview setting and,
    /// for each Explorer view, `{id}.visible`, `{id}.canToggle` and `{id}.enabled`.
    pub(crate) fn overflow_keys(&self) -> ContextKeys {
        let mut keys = ContextKeys::new();
        keys.set_bool(
            "config.workbench.editor.enablePreview",
            self.settings.settings().workbench.enable_preview,
        );
        // The window's own side bar position (not the file's): the move row names the side the
        // bar goes to, also when the setting could not be written.
        keys.set(
            "config.workbench.sideBar.location",
            self.sidebar_position().as_str(),
        );
        keys.set(
            "config.workbench.activityBar.location",
            self.activity_bar_location.as_str(),
        );
        keys.set_bool("sideBarVisible", self.sidebar_visible);
        keys.set_bool("editorPartMultipleEditorGroups", self.groups.len() > 1);
        keys.set_bool("editorPartMaximizedEditorGroup", self.groups.is_maximized());
        let visible_views = self.visible_explorer_views();
        for (id, _, can_toggle) in EXPLORER_VIEW_IDS {
            let visible = self.explorer_view_visible(id);
            keys.set_bool(format!("{id}.visible"), visible);
            keys.set_bool(format!("{id}.canToggle"), can_toggle);
            keys.set_bool(
                format!("{id}.enabled"),
                view_toggle_enabled(can_toggle, visible, visible_views),
            );
        }
        keys
    }

    /// Whether `menu` has no rows. Asked every frame to decide whether the button is drawn,
    /// so it reads no context and builds nothing; the rows are built when the menu opens.
    fn overflow_is_empty(&self, menu: crate::context_menus::MenuId, cx: &gpui::App) -> bool {
        SCANS.with(|n| n.set(n.get() + 1));
        !has_rows(MENU_ITEMS, menu, &cx.global::<Commands>().0)
    }

    /// Whether the side bar's and the panel's "..." have no rows, from the table scanned once
    /// per registry size (a command registered later is the only thing that changes it).
    fn overflow_empty_flags(&self, cx: &gpui::App) -> (bool, bool) {
        let size = cx.global::<Commands>().0.len();
        let (seen, views, panel) = self.overflow_cache.get();
        if seen == size {
            return (views, panel);
        }
        let views = self.overflow_is_empty(VIEW_CONTAINER_TITLE, cx);
        let panel = self.overflow_is_empty(PANEL_TITLE, cx);
        self.overflow_cache.set((size, views, panel));
        (views, panel)
    }

    /// The editor group's "..." always has rows.
    pub fn editor_overflow_is_empty(&self, cx: &gpui::App) -> bool {
        self.overflow_is_empty(EDITOR_TITLE, cx)
    }

    /// The side bar's "..." is drawn for the Explorer, whose container has views to toggle.
    pub fn views_overflow_is_empty(&self, cx: &gpui::App) -> bool {
        self.sidebar_view != SidebarView::Explorer || self.overflow_empty_flags(cx).0
    }

    /// The panel's "..." holds what the active view registers for `PanelTitle`; none does yet.
    pub fn panel_overflow_is_empty(&self, cx: &gpui::App) -> bool {
        self.overflow_empty_flags(cx).1
    }

    /// The window rectangle of the "..." button `key` of group `index`, as last drawn.
    fn chrome_anchor(&self, key: &'static str, index: usize) -> Option<Rect> {
        self.chrome_bounds.borrow().get(&(key, index)).map(|b| {
            Rect::new(
                b.origin.x.as_f32(),
                b.origin.y.as_f32(),
                b.size.width.as_f32(),
                b.size.height.as_f32(),
            )
        })
    }

    /// The anchor of the menu of button `key`: under the button, else at `pointer`.
    pub(crate) fn button_anchor(
        &self,
        key: &'static str,
        index: usize,
        pointer: gpui::Point<Pixels>,
    ) -> Rect {
        self.chrome_anchor(key, index)
            .unwrap_or_else(|| pointer_anchor(pointer))
    }

    /// The "..." of editor group `group`: acts on that group.
    pub fn show_editor_overflow(
        &mut self,
        group: usize,
        anchor: Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.groups.groups().get(group).map(|g| g.id) else {
            return;
        };
        self.groups.focus_group(group);
        self.show_context_menu(
            MenuRequest {
                menu: EDITOR_TITLE,
                keys: self.overflow_keys(),
                args: crate::groups::group_args(id),
                anchor,
                restore: Restore::ActiveEditor,
                label_arg: None,
                target: MenuTarget::Group(id),
            },
            window,
            cx,
        );
    }

    /// The side bar's "...": the Views submenu.
    pub fn show_views_overflow(
        &mut self,
        anchor: Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_context_menu(
            MenuRequest {
                menu: VIEW_CONTAINER_TITLE,
                keys: self.overflow_keys(),
                args: Args::none(),
                anchor,
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Chrome,
            },
            window,
            cx,
        );
    }

    /// A right click on the Explorer's title: the same rows, flat.
    pub(crate) fn show_views_context_menu(
        &mut self,
        pointer: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_view != SidebarView::Explorer {
            return;
        }
        self.show_context_menu(
            MenuRequest {
                menu: VIEW_CONTAINER_TITLE_CONTEXT,
                keys: self.overflow_keys(),
                args: Args::none(),
                anchor: pointer_anchor(pointer),
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Chrome,
            },
            window,
            cx,
        );
    }

    /// A right click on a view's header: "Hide '<name>'" while the view is visible.
    pub fn show_view_header_menu(
        &mut self,
        view_id: &'static str,
        anchor: Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The menu is about this view alone: `view == X` is what its Hide row asks.
        let mut keys = self.overflow_keys();
        keys.set("view", view_id);
        self.show_context_menu(
            MenuRequest {
                menu: VIEW_TITLE_CONTEXT,
                keys,
                args: Args::none(),
                anchor,
                restore: Restore::Previous,
                label_arg: Some(view_name(view_id).to_string()),
                target: MenuTarget::Chrome,
            },
            window,
            cx,
        );
    }

    /// The panel's "...".
    pub fn show_panel_overflow(
        &mut self,
        anchor: Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_context_menu(
            MenuRequest {
                menu: PANEL_TITLE,
                keys: self.overflow_keys(),
                args: Args::none(),
                anchor,
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Panel,
            },
            window,
            cx,
        );
    }

    /// `{view}.toggleVisibility` and `{view}.removeView`: hide or show the view when its row
    /// would be enabled.
    fn toggle_explorer_view(&mut self, view_id: &str, hide_only: bool, cx: &mut Context<Self>) {
        let Some((_, _, can_toggle)) = EXPLORER_VIEW_IDS.iter().find(|(id, _, _)| *id == view_id)
        else {
            return;
        };
        let visible = self.explorer_view_visible(view_id);
        if hide_only && !visible {
            return;
        }
        if !view_toggle_enabled(*can_toggle, visible, self.visible_explorer_views()) {
            return;
        }
        if view_id == "workbench.explorer.openEditorsView" {
            self.set_open_editors_visible(!visible, cx);
        } else if matches!(view_id, "outline" | "timeline") {
            self.panes.set_visible(view_id, !visible);
            self.outline_sync(false, cx);
            self.timeline_sync(cx);
            cx.notify();
        }
    }

    /// A canvas that records where its button is drawn (see [`ChromeBounds`]); the button
    /// must be `relative`.
    pub(crate) fn track_bounds(&self, key: &'static str, index: usize) -> impl gpui::IntoElement {
        use gpui::{Styled, canvas};
        let bounds = self.chrome_bounds.clone();
        canvas(
            move |b, _, _| {
                bounds.borrow_mut().insert((key, index), b);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

pub(crate) fn register(reg: &mut Registry<AppHandler>) {
    // Not in VS Code's palette: the palette lists only the ids its fixture names, and
    // none of these is there.
    register_targeted(
        reg,
        CommandMeta {
            id: CommandId("workbench.action.showEditorsInGroup"),
            title: "Show Opened Editors",
            category: None,
        },
        |wb, target, w, cx| {
            wb.groups.focus_group(target.group);
            wb.show_editor_picker(Scope::ActiveGroupMru, None, false, w, cx);
        },
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.toggleKeepEditors",
        "Enable Preview Editors",
        None,
        |wb, window, cx| {
            // `getValue("workbench.editor.enablePreview") !== true` is what gets written.
            let next = !wb.settings.settings().workbench.enable_preview;
            wb.write_user_setting("workbench.editor.enablePreview", next.into(), window, cx)
                .ok();
        },
    );
    // VS Code opens the Settings UI on `workbench.editor`.
    crate::commands::register_on_workbench(
        reg,
        "workbench.action.configureEditor",
        "Configure Editors",
        Some("View"),
        |wb, w, cx| wb.open_settings_query(Some("workbench.editor"), w, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.explorer.openEditorsView.toggleVisibility",
        "Open Editors",
        None,
        |wb, _, cx| wb.toggle_explorer_view("workbench.explorer.openEditorsView", false, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.explorer.fileView.toggleVisibility",
        "Folders",
        None,
        |wb, _, cx| wb.toggle_explorer_view("workbench.explorer.fileView", false, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.explorer.openEditorsView.removeView",
        "Hide 'Open Editors'",
        None,
        |wb, _, cx| wb.toggle_explorer_view("workbench.explorer.openEditorsView", true, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "workbench.explorer.fileView.removeView",
        "Hide 'Folders'",
        None,
        |wb, _, cx| wb.toggle_explorer_view("workbench.explorer.fileView", true, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "outline.toggleVisibility",
        "Outline",
        None,
        |wb, _, cx| wb.toggle_explorer_view("outline", false, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "outline.removeView",
        "Hide 'Outline'",
        None,
        |wb, _, cx| wb.toggle_explorer_view("outline", true, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "timeline.toggleVisibility",
        "Timeline",
        None,
        |wb, _, cx| wb.toggle_explorer_view("timeline", false, cx),
    );
    crate::commands::register_on_workbench(
        reg,
        "timeline.removeView",
        "Hide 'Timeline'",
        None,
        |wb, _, cx| wb.toggle_explorer_view("timeline", true, cx),
    );
}
