//! The activity bar's items: what each one does, the Manage menu behind the gear, and the
//! side bar views for the containers notvscode has no feature behind (Run and Debug,
//! Extensions), which say so instead of staying inert.
use crate::{
    context_menus::{MenuTarget, Restore, pointer_anchor},
    globals::{Commands, KeymapGlobal, ThemeExt},
    search_view::SidebarView,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{Context, IntoElement, Pixels, Point, Window, div, prelude::*, px};
use nv_command::Args;
use nv_icons::Icon;
use nv_keymap::{ContextKeys, mac_label};
use nv_widgets::context_menu::Entry;

/// What clicking an activity bar item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityAction {
    /// Show this view in the primary side bar, or hide the side bar when it already shows.
    View(SidebarView),
    /// Show or hide the secondary side bar, whose only content is the chat panel.
    ToggleAuxBar,
}

/// The activity bar's view containers, top to bottom: VS Code's five in VS Code's order,
/// then Agents after Extensions. Search is `search-view-icon`, which VS Code registers as
/// `Codicon.searchLarge`.
pub const ACTIVITY_ITEMS: [(Icon, &str, ActivityAction); 6] = [
    (
        Icon::Files,
        "Explorer",
        ActivityAction::View(SidebarView::Explorer),
    ),
    (
        Icon::SearchLarge,
        "Search",
        ActivityAction::View(SidebarView::Search),
    ),
    (
        Icon::SourceControl,
        "Source Control",
        ActivityAction::View(SidebarView::Scm),
    ),
    (
        Icon::RunAndDebug,
        "Run and Debug",
        ActivityAction::View(SidebarView::RunAndDebug),
    ),
    (
        Icon::Extensions,
        "Extensions",
        ActivityAction::View(SidebarView::Extensions),
    ),
    (Icon::Agent, "Agents", ActivityAction::ToggleAuxBar),
];

/// The items pinned to the bar's bottom. VS Code's Accounts item is left out: there is no
/// account system, and its menu only offers Settings Sync and sign-in.
pub const ACTIVITY_BOTTOM_ITEMS: [(Icon, &str); 1] = [(Icon::SettingsGear, "Manage")];

/// The debug selector of an activity bar item, by its icon.
pub fn item_selector(icon: Icon) -> &'static str {
    match icon {
        Icon::Files => "activity-files",
        Icon::SearchLarge => "activity-search",
        Icon::SourceControl => "activity-scm",
        Icon::RunAndDebug => "activity-run",
        Icon::Extensions => "activity-extensions",
        Icon::Agent => "activity-agents",
        Icon::SettingsGear => "activity-manage",
        Icon::References => "activity-references",
        _ => "activity-item",
    }
}

/// The command whose keybinding an item's tooltip shows (the item's `keybindingId`).
fn activity_command(icon: Icon) -> Option<&'static str> {
    match icon {
        Icon::Files => Some("workbench.view.explorer"),
        Icon::SearchLarge => Some("workbench.view.search"),
        Icon::SourceControl => Some("workbench.view.scm"),
        Icon::RunAndDebug => Some("workbench.view.debug"),
        Icon::Extensions => Some("workbench.view.extensions"),
        _ => None,
    }
}

/// A row of the Manage menu (VS Code's `MenuId.GlobalActivity` registrations).
#[derive(Clone, Copy, Debug)]
pub enum ManageEntry {
    /// Command id, label, and whether the command is still to come: a pending row is
    /// shown disabled. A row is pending exactly when its command is not registered.
    Command(&'static str, &'static str, bool),
    Submenu(&'static str, &'static [ManageEntry]),
    Separator,
}

/// VS Code's Manage menu in its order. Extensions (order 3) and Tasks (order 6) are left
/// out: there is no extension host and no task runner.
pub const MANAGE_MENU: &[ManageEntry] = &[
    // 1_command
    ManageEntry::Command("workbench.action.showCommands", "Command Palette...", false),
    ManageEntry::Separator,
    // 2_configuration
    ManageEntry::Command("workbench.action.openSettings", "Settings", false),
    ManageEntry::Command(
        "workbench.action.openGlobalKeybindings",
        "Keyboard Shortcuts",
        false,
    ),
    ManageEntry::Command("workbench.action.openSnippets", "Snippets", true),
    ManageEntry::Submenu(
        "Themes",
        &[
            ManageEntry::Command("workbench.action.selectTheme", "Color Theme", false),
            ManageEntry::Command("workbench.action.selectIconTheme", "File Icon Theme", false),
        ],
    ),
];

/// The Manage menu's entries as the widget shows them. A row whose command is not
/// registered is disabled whatever the table says.
fn manage_entries(
    table: &[ManageEntry],
    ctx: &ContextKeys,
    registered: &dyn Fn(&str) -> bool,
    keymap: &nv_keymap::Keymap,
) -> Vec<Entry> {
    table
        .iter()
        .map(|row| match row {
            ManageEntry::Separator => Entry::Separator,
            ManageEntry::Command(id, label, _) => {
                let mut e = Entry::item(*id, *label);
                if let Some(binding) = keymap.primary_binding_for(id, ctx) {
                    e = e.with_keybinding(mac_label(&binding));
                }
                if !registered(id) {
                    e = e.disabled();
                }
                e
            }
            ManageEntry::Submenu(label, inner) => {
                Entry::submenu(*label, manage_entries(inner, ctx, registered, keymap))
            }
        })
        .collect()
}

// How many tooltip titles were built, for tests (per thread: a test's window lives on its
// test thread).
thread_local! {
    static TITLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[doc(hidden)]
pub fn activity_title_builds() -> usize {
    TITLES.with(std::cell::Cell::get)
}

/// [`Workbench::activity_title`] without the workbench: built when the tooltip opens, never
/// per frame (the keymap scan and the strings are only for the item under the pointer).
pub(crate) fn activity_tooltip(
    icon: Icon,
    label: &str,
    pending_changes: usize,
    cx: &gpui::App,
) -> String {
    TITLES.with(|n| n.set(n.get() + 1));
    let keymap = &cx.global::<KeymapGlobal>().keymap;
    let binding = activity_command(icon)
        .and_then(|command| keymap.primary_binding_for(command, &ContextKeys::new()));
    let mut title = match binding {
        Some(binding) => format!("{label} ({})", mac_label(&binding)),
        None => label.to_string(),
    };
    if icon == Icon::SourceControl && pending_changes > 0 {
        title.push_str(&format!(" - {pending_changes} pending changes"));
    }
    title
}

impl Workbench {
    /// What clicking an item does.
    pub(crate) fn run_activity_action(
        &mut self,
        action: ActivityAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ActivityAction::View(view) => self.click_activity(view, window, cx),
            ActivityAction::ToggleAuxBar => self.set_aux_visible(!self.aux_visible, window, cx),
        }
    }

    /// An item's tooltip (`computeTitle`): `name (keybinding)`, then ` - description` for
    /// each badge it carries.
    #[doc(hidden)]
    pub fn activity_title(&self, icon: Icon, label: &str, cx: &gpui::App) -> String {
        activity_tooltip(icon, label, self.scm_badge(), cx)
    }

    /// Opens the Manage menu (the gear's) for a click at `position`.
    pub fn show_manage_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.context_in(window, cx);
        let commands = &cx.global::<Commands>().0;
        let entries = manage_entries(
            MANAGE_MENU,
            &ctx,
            &|id| commands.contains(id),
            &cx.global::<KeymapGlobal>().keymap,
        );
        self.present_context_menu(
            entries,
            pointer_anchor(position),
            Args::none(),
            Restore::Previous,
            MenuTarget::Global,
            window,
            cx,
        );
    }

    /// The primary side bar's title for the view it shows.
    pub fn sidebar_title(&self) -> &str {
        match self.sidebar_view {
            SidebarView::Explorer => "Explorer",
            SidebarView::Search => "Search",
            SidebarView::Scm => "Source Control",
            SidebarView::RunAndDebug => "Run and Debug",
            SidebarView::Extensions => "Extensions",
            SidebarView::References => self.references.as_ref().map_or("References", |v| v.title()),
        }
    }

    /// What the shown side bar view says in place of content, for the views that have none.
    pub fn sidebar_message(&self) -> Option<&'static str> {
        self.sidebar_visible
            .then(|| self.sidebar_view.unavailable_message())
            .flatten()
    }

    /// The body of a view that is not available: a centred message.
    pub(crate) fn render_unavailable(
        &self,
        message: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        div()
            .debug_selector(|| "sidebar-message".into())
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.))
            .text_center()
            .text_color(color(t, "descriptionForeground"))
            .child(message)
    }
}

impl SidebarView {
    /// What a view without a feature behind it says.
    pub fn unavailable_message(self) -> Option<&'static str> {
        match self {
            SidebarView::RunAndDebug => Some("Debugging is not available in notvscode."),
            SidebarView::Extensions => Some("Extensions are not available in notvscode."),
            _ => None,
        }
    }
}

pub(crate) fn register_activity_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench;
    register_on_workbench(
        reg,
        "workbench.view.debug",
        "Show Run and Debug",
        Some("View"),
        |wb, window, cx| wb.show_sidebar_view(SidebarView::RunAndDebug, window, cx),
    );
    register_on_workbench(
        reg,
        "workbench.view.extensions",
        "Show Extensions",
        Some("View"),
        |wb, window, cx| wb.show_sidebar_view(SidebarView::Extensions, window, cx),
    );
}

impl Workbench {
    /// Shows a view that has no state of its own.
    pub(crate) fn show_sidebar_view(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_visible = true;
        self.sidebar_view = view;
        self.focus_active_editor(window, cx);
        cx.notify();
    }
}
