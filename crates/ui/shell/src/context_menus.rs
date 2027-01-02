//! Right-click menus, the way VS Code builds them: a registry of menu items keyed by
//! [`MenuId`] (`MenuRegistry.appendMenuItem`), each with a command, a title, a `group` and
//! `order`, and `when` / `precondition` clauses over context keys. [`build_menu`] filters the
//! items by their `when`, drops those whose command is not registered, orders them by group
//! and order with a separator between groups, and looks up each command's keybinding label.
//! The result is what [`nv_widgets::context_menu::ContextMenu`] shows.
//!
//! Adding an item is one row in [`MENU_ITEMS`]: the integrated terminal's "Open in Integrated
//! Terminal" (plan 5) or the editor's language-server items (plan 6: Go to Definition, Peek,
//! Rename Symbol, Format Document, ... in `EditorContext`'s `navigation` and `1_modification`
//! groups) need their command registered and a row here, and nothing else.
//!
//! Rows and their `when` clauses are VS Code 1.140.0's, read from `workbench.desktop.main.js`
//! (the `N.<MenuId>` `appendMenuItem` calls and the actions' `menu`/`contextMenuOpts`); the
//! titles are the nls strings it shows.
use crate::minimap_menu::{MINIMAP_CONTEXT, MINIMAP_SIDE, MINIMAP_SIZE, MINIMAP_SLIDER};
use crate::{
    globals::{AppHandler, Commands, KeymapGlobal, ThemeExt, dispatch_command},
    theme_ext::{color, hsla_of},
    workbench::Workbench,
};
use gpui::{App, AppContext, Context, FocusHandle, Focusable, Subscription, Window};
use nv_command::{Args, Registry};
use nv_keymap::{ContextKeys, Keymap, WhenExpr, mac_label};
use nv_widgets::{
    TextInput,
    context_menu::{ContextMenu, ContextMenuEvent, Entry, MenuStyle, Rect},
};
use std::cmp::Ordering;

/// The minimap menu's options are enabled while the minimap is.
const MINIMAP_ON: &str = "config.editor.minimap.enabled";

/// A VS Code `MenuId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuId(pub &'static str);

/// A right click on the editor's sticky scroll widget (`MenuId.StickyScrollContext`).
pub const STICKY_SCROLL_CONTEXT: MenuId = MenuId("StickyScrollContext");
/// The editor's context menu.
pub const EDITOR_CONTEXT: MenuId = MenuId("EditorContext");
/// The editor tab's context menu.
pub const EDITOR_TITLE_CONTEXT: MenuId = MenuId("EditorTitleContext");
/// A row (or the empty area) of the Explorer.
pub const EXPLORER_CONTEXT: MenuId = MenuId("ExplorerContext");
/// A row (or group row) of the Explorer's Open Editors view (`MenuId.OpenEditorsContext`).
pub const OPEN_EDITORS_CONTEXT: MenuId = MenuId("OpenEditorsContext");
/// The tab menu's "Split & Move" submenu (`MenuId.EditorSplitMoveSubmenu`).
pub const EDITOR_SPLIT_MOVE_SUBMENU: MenuId = MenuId("EditorSplitMoveSubmenu");
/// A row of the Search view's results.
pub const SEARCH_CONTEXT: MenuId = MenuId("SearchContext");
/// The panel's tab bar.
pub const PANEL_TITLE_CONTEXT: MenuId = MenuId("PanelTitleContext");
/// The editor group title's "..." (`MenuId.EditorTitle` minus its `navigation` group).
pub const EDITOR_TITLE: MenuId = MenuId("EditorTitle");
/// The side bar title's "..." (`MenuId.ViewContainerTitle`).
pub const VIEW_CONTAINER_TITLE: MenuId = MenuId("ViewContainerTitle");
/// The "Views" submenu of the container's "..." (one row per view of the container).
pub const VIEWS_SUBMENU: MenuId = MenuId("Views");
/// Right click on a view container's title (`MenuId.ViewContainerTitleContext`).
pub const VIEW_CONTAINER_TITLE_CONTEXT: MenuId = MenuId("ViewContainerTitleContext");
/// The "Activity Bar Position" submenu (`MenuId.ActivityBarPositionMenu`).
pub const ACTIVITY_BAR_POSITION_MENU: MenuId = MenuId("ActivityBarPositionMenu");
/// Right click on a view's header (`MenuId.ViewTitleContext`).
pub const VIEW_TITLE_CONTEXT: MenuId = MenuId("ViewTitleContext");
/// A view's title "..." (`MenuId.ViewTitle` minus its `navigation` group).
pub const VIEW_TITLE: MenuId = MenuId("ViewTitle");
/// Right click on a Timeline item (`MenuId.TimelineItemContext`).
pub const TIMELINE_ITEM_CONTEXT: MenuId = MenuId("TimelineItemContext");
/// The panel title's "..." (`MenuId.PanelTitle` minus its `navigation` group).
pub const PANEL_TITLE: MenuId = MenuId("PanelTitle");
/// The Output view's filter dropdown (`submenu.view.filter`): the log level toggles.
pub const OUTPUT_FILTER_MENU: MenuId = MenuId("submenu.view.filter");
/// The Problems view's filter dropdown (the toggles of `MarkersFilters`).
pub const PROBLEMS_FILTER_MENU: MenuId = MenuId("submenu.problems.filter");
/// The Problems view's row menu (`MenuId.ProblemsPanelContext`).
pub const PROBLEMS_PANEL_CONTEXT: MenuId = MenuId("ProblemsPanelContext");
/// The Source Control view's "..." menu (`MenuId.SCMTitle`).
pub const SCM_TITLE: MenuId = MenuId("SCMTitle");
/// The editor menu's Git submenu, ours.
pub const EDITOR_GIT_MENU: MenuId = MenuId("notvscode.git.editor");
/// The git extension's Commit submenu.
pub const GIT_COMMIT_MENU: MenuId = MenuId("git.commit");
/// The Changes submenu.
pub const GIT_CHANGES_MENU: MenuId = MenuId("git.changes");
/// The "Pull, Push" submenu.
pub const GIT_PULLPUSH_MENU: MenuId = MenuId("git.pullpush");
/// The Branch submenu.
pub const GIT_BRANCH_MENU: MenuId = MenuId("git.branch");
/// The Remote submenu.
pub const GIT_REMOTES_MENU: MenuId = MenuId("git.remotes");
/// The Tags submenu.
pub const GIT_TAGS_MENU: MenuId = MenuId("git.tags");
/// The Stash submenu.
pub const GIT_STASH_MENU: MenuId = MenuId("git.stash");
/// A single-line text input (VS Code's `TextInputActionsProvider`).
pub const TEXT_INPUT_CONTEXT: MenuId = MenuId("TextInputContext");

/// What a menu row is.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Runs the command with this id.
    Command(&'static str),
    /// Opens the submenu of the rows registered under this menu id.
    Submenu(MenuId),
}

/// One `MenuRegistry.appendMenuItem`.
#[derive(Clone, Copy, Debug)]
pub struct MenuItem {
    pub menu: MenuId,
    pub kind: Kind,
    pub title: &'static str,
    /// Rows of one group are together, groups are separated; `navigation` comes first.
    pub group: &'static str,
    pub order: f32,
    /// The row is shown only when this holds ("" = always).
    pub when: &'static str,
    /// The row is enabled only when this holds ("" = always); otherwise it is shown dimmed.
    pub precondition: &'static str,
    /// The row is checked when this holds (`toggled`; "" = never).
    pub toggled: &'static str,
    /// The label while the row is checked (the action's `toggled.title`; "" = the title).
    pub toggled_title: &'static str,
    /// The label otherwise, where the menu renders short titles ("" = the title).
    pub short_title: &'static str,
}

const fn cmd(
    menu: MenuId,
    command: &'static str,
    title: &'static str,
    group: &'static str,
    order: f32,
    when: &'static str,
    precondition: &'static str,
) -> MenuItem {
    MenuItem {
        menu,
        kind: Kind::Command(command),
        title,
        group,
        order,
        when,
        precondition,
        toggled: "",
        toggled_title: "",
        short_title: "",
    }
}

/// A row that is checked while `toggled` holds.
const ALL_EXPLORER_VIEWS: &str = "view == workbench.explorer.openEditorsView || view == workbench.explorer.fileView || view == outline || view == timeline";

const fn toggle(
    menu: MenuId,
    command: &'static str,
    title: &'static str,
    group: &'static str,
    order: f32,
    toggled: &'static str,
    precondition: &'static str,
) -> MenuItem {
    MenuItem {
        toggled,
        ..cmd(menu, command, title, group, order, "", precondition)
    }
}

const fn sub(
    menu: MenuId,
    submenu: MenuId,
    title: &'static str,
    group: &'static str,
    order: f32,
) -> MenuItem {
    MenuItem {
        menu,
        kind: Kind::Submenu(submenu),
        title,
        group,
        order,
        when: "",
        precondition: "",
        toggled: "",
        toggled_title: "",
        short_title: "",
    }
}

/// `String.prototype.localeCompare` for menu titles: case-insensitive first, the case breaking
/// a tie (lower case first, as ICU does).
fn locale_compare(a: &str, b: &str) -> Ordering {
    let fold = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<Vec<_>>();
    fold(a).cmp(&fold(b)).then_with(|| b.cmp(a))
}

/// The registry: VS Code's rows for the commands this app implements.
pub const MENU_ITEMS: &[MenuItem] = &[
    // MenuId.EditorContext
    cmd(
        EDITOR_CONTEXT,
        "editor.action.changeAll",
        "Change All Occurrences",
        "1_modification",
        1.2,
        "editorTextFocus && !editorReadonly",
        "",
    ),
    cmd(
        EDITOR_CONTEXT,
        "editor.action.clipboardCutAction",
        "Cut",
        "9_cutcopypaste",
        1.,
        "!editorReadonly",
        "",
    ),
    cmd(
        EDITOR_CONTEXT,
        "editor.action.clipboardCopyAction",
        "Copy",
        "9_cutcopypaste",
        2.,
        "",
        "",
    ),
    cmd(
        EDITOR_CONTEXT,
        "editor.action.clipboardPasteAction",
        "Paste",
        "9_cutcopypaste",
        4.,
        "!editorReadonly",
        "",
    ),
    cmd(
        EDITOR_CONTEXT,
        "workbench.action.showCommands",
        "Command Palette...",
        "z_commands",
        1.,
        "!editorSimpleInput",
        "",
    ),
    MenuItem {
        when: "resourceScheme == file && gitOpenRepositoryCount != 0",
        ..sub(EDITOR_CONTEXT, EDITOR_GIT_MENU, "Git", "9_z_git", 1.)
    },
    cmd(
        EDITOR_GIT_MENU,
        "notvscode.git.toggleFileBlame",
        "File Blame",
        "1_look",
        1.,
        "",
        "",
    ),
    cmd(
        EDITOR_GIT_MENU,
        "notvscode.git.fileHistory",
        "File History",
        "1_look",
        2.,
        "",
        "",
    ),
    cmd(
        EDITOR_GIT_MENU,
        "notvscode.git.lineHistory",
        "History of Selected Lines",
        "1_look",
        3.,
        "",
        "",
    ),
    cmd(
        EDITOR_GIT_MENU,
        "notvscode.git.previousRevision",
        "Open Previous Revision",
        "1_look",
        4.,
        "",
        "",
    ),
    cmd(
        EDITOR_GIT_MENU,
        "notvscode.git.copyLink",
        "Copy Link to Lines",
        "2_link",
        1.,
        "",
        "",
    ),
    cmd(
        EDITOR_GIT_MENU,
        "notvscode.git.openLineOnHost",
        "Open on the Web",
        "2_link",
        2.,
        "",
        "",
    ),
    // MenuId.EditorTitleContext
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.closeActiveEditor",
        "Close",
        "1_close",
        10.,
        "!activeEditorCannotClose",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.closeOtherEditors",
        "Close Others",
        "1_close",
        20.,
        "",
        "groupEditorsCount != 1",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.closeEditorsToTheRight",
        "Close to the Right",
        "1_close",
        30.,
        "editorTabsVisible",
        "!activeEditorIsLastInGroup && !multipleEditorsSelectedInGroup",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.closeUnmodifiedEditors",
        "Close Saved",
        "1_close",
        40.,
        "",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.closeEditorsInGroup",
        "Close All",
        "1_close",
        50.,
        "",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.files.save",
        "Save",
        "1_close_save",
        10.,
        "activeEditorIsDirty",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.files.saveAs",
        "Save As...",
        "1_close_save",
        20.,
        "activeEditorIsDirty",
        "!multipleEditorsSelectedInGroup",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "copyFilePath",
        "Copy Path",
        "1_cutcopypaste",
        10.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "copyRelativeFilePath",
        "Copy Relative Path",
        "1_cutcopypaste",
        20.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "revealFileInOS",
        "Reveal in Finder",
        "2_files",
        0.,
        "isFileSystemResource",
        "!multipleEditorsSelectedInGroup",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "revealInExplorer",
        "Reveal in Explorer View",
        "2_files",
        1.,
        "isFileSystemResource",
        "!multipleEditorsSelectedInGroup",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.keepEditor",
        "Keep Open",
        "3_preview",
        10.,
        "config.workbench.editor.enablePreview",
        "!activeEditorIsNotPreview",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.pinEditor",
        "Pin",
        "3_preview",
        20.,
        "!activeEditorIsPinned",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.unpinEditor",
        "Unpin",
        "3_preview",
        20.,
        "activeEditorIsPinned",
        "",
    ),
    cmd(
        EDITOR_TITLE_CONTEXT,
        "workbench.action.splitEditor",
        "Split Right",
        "5_split",
        10.,
        "!splitEditorsVertically",
        "",
    ),
    sub(
        EDITOR_TITLE_CONTEXT,
        EDITOR_SPLIT_MOVE_SUBMENU,
        "Split & Move",
        "5_split",
        15.,
    ),
    // MenuId.OpenEditorsContext (the Open Editors view). `Reopen Editor With...` needs a second
    // editor type to choose from, and Revert File / Compare with Saved have no command yet:
    // they show once their commands are registered.
    cmd(
        OPEN_EDITORS_CONTEXT,
        "explorer.openToSide",
        "Open to the Side",
        "navigation",
        10.,
        "resourceScheme == file || resourceScheme == untitled",
        "",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "copyFilePath",
        "Copy Path",
        "1_cutcopypaste",
        10.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "copyRelativeFilePath",
        "Copy Relative Path",
        "1_cutcopypaste",
        20.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.action.files.save",
        "Save",
        "2_save",
        10.,
        "resourceScheme == untitled || (!groupFocusedInOpenEditors && !readonlyEditorFocusedInOpenEditors && !autoSaveAfterShortDelayContext)",
        "dirtyEditorFocusedInOpenEditors",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.action.files.revert",
        "Revert File",
        "2_save",
        20.,
        "!groupFocusedInOpenEditors && !readonlyEditorFocusedInOpenEditors && resourceScheme != untitled && !autoSaveAfterShortDelayContext",
        "dirtyEditorFocusedInOpenEditors",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.files.action.saveAllInGroup",
        "Save All",
        "2_save",
        30.,
        "groupFocusedInOpenEditors",
        "dirtyWorkingCopies",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.files.action.compareWithSaved",
        "Compare with Saved",
        "3_compare",
        10.,
        "isFileSystemResource && !autoSaveAfterShortDelayContext",
        "dirtyEditorFocusedInOpenEditors",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.action.closeActiveEditor",
        "Close",
        "4_close",
        10.,
        "!groupFocusedInOpenEditors",
        "",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.action.closeOtherEditors",
        "Close Others",
        "4_close",
        20.,
        "!groupFocusedInOpenEditors",
        "",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.action.closeUnmodifiedEditors",
        "Close Saved",
        "4_close",
        30.,
        "",
        "",
    ),
    cmd(
        OPEN_EDITORS_CONTEXT,
        "workbench.action.closeEditorsInGroup",
        "Close All",
        "4_close",
        40.,
        "",
        "",
    ),
    // MenuId.EditorSplitMoveSubmenu (a row of groups has no Up / Down / Above / Below)
    cmd(
        EDITOR_SPLIT_MOVE_SUBMENU,
        "workbench.action.splitEditorLeft",
        "Split Left",
        "1_split",
        30.,
        "",
        "",
    ),
    cmd(
        EDITOR_SPLIT_MOVE_SUBMENU,
        "workbench.action.splitEditorRight",
        "Split Right",
        "1_split",
        40.,
        "",
        "",
    ),
    cmd(
        EDITOR_SPLIT_MOVE_SUBMENU,
        "workbench.action.moveEditorToLeftGroup",
        "Move Left",
        "2_move",
        30.,
        "",
        "",
    ),
    cmd(
        EDITOR_SPLIT_MOVE_SUBMENU,
        "workbench.action.moveEditorToRightGroup",
        "Move Right",
        "2_move",
        40.,
        "",
        "",
    ),
    // MenuId.TimelineItemContext (git `package.json` menus.timeline/item/context)
    cmd(
        TIMELINE_ITEM_CONTEXT,
        "git.timeline.openDiff",
        "Open Changes",
        "1_actions",
        1.0,
        "timelineItem =~ /git:file\\b/",
        "",
    ),
    cmd(
        TIMELINE_ITEM_CONTEXT,
        "git.timeline.viewCommit",
        "Open Commit",
        "1_actions",
        2.0,
        "timelineItem =~ /git:file:commit\\b/",
        "",
    ),
    cmd(
        TIMELINE_ITEM_CONTEXT,
        "git.timeline.compareWithSelected",
        "Compare with Selected",
        "3_compare",
        1.0,
        "git.timeline.selectedForCompare && timelineItem =~ /git:file\\b/",
        "",
    ),
    cmd(
        TIMELINE_ITEM_CONTEXT,
        "git.timeline.selectForCompare",
        "Select for Compare",
        "3_compare",
        2.0,
        "timelineItem =~ /git:file\\b/",
        "",
    ),
    cmd(
        TIMELINE_ITEM_CONTEXT,
        "git.timeline.copyCommitId",
        "Copy Commit Hash",
        "5_copy",
        1.0,
        "timelineItem =~ /git:file:commit\\b/",
        "",
    ),
    cmd(
        TIMELINE_ITEM_CONTEXT,
        "git.timeline.copyCommitMessage",
        "Copy Commit Message",
        "5_copy",
        2.0,
        "timelineItem =~ /git:file:commit\\b/",
        "",
    ),
    // `when: D.and(En.HasResource, Yzo)` (1.143.0 WB 19365472), `Yzo` = `timelineHasProvider`
    // (WB 19336237). `!explorerResourceIsFolder` stays (there is no folder timeline), standing
    // for the bundle's `resourceSet` with `isFileSystemResource`.
    cmd(
        EXPLORER_CONTEXT,
        "files.openTimeline",
        "Open Timeline",
        "4_timeline",
        1.,
        "!explorerResourceIsFolder && isFileSystemResource && timelineHasProvider",
        "",
    ),
    // MenuId.ExplorerContext
    cmd(
        EXPLORER_CONTEXT,
        "explorer.newFile",
        "New File...",
        "navigation",
        4.,
        "explorerResourceIsFolder",
        "!explorerResourceReadonly",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "explorer.newFolder",
        "New Folder...",
        "navigation",
        6.,
        "explorerResourceIsFolder",
        "!explorerResourceReadonly",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "explorer.openToSide",
        "Open to the Side",
        "navigation",
        10.,
        "!explorerResourceIsFolder",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "revealFileInOS",
        "Reveal in Finder",
        "navigation",
        20.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "filesExplorer.findInFolder",
        "Find in Folder...",
        "4_search",
        10.,
        "explorerResourceIsFolder",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "filesExplorer.cut",
        "Cut",
        "5_cutcopypaste",
        8.,
        "!explorerResourceIsRoot",
        "!explorerResourceReadonly",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "filesExplorer.copy",
        "Copy",
        "5_cutcopypaste",
        10.,
        "!explorerResourceIsRoot",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "filesExplorer.paste",
        "Paste",
        "5_cutcopypaste",
        20.,
        "explorerResourceIsFolder",
        "!explorerResourceReadonly && fileCopied",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "copyFilePath",
        "Copy Path",
        "6_copypath",
        10.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "copyRelativeFilePath",
        "Copy Relative Path",
        "6_copypath",
        20.,
        "isFileSystemResource",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "renameFile",
        "Rename...",
        "7_modification",
        10.,
        "!explorerResourceIsRoot",
        "!explorerResourceReadonly",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "moveFileToTrash",
        "Delete",
        "7_modification",
        20.,
        "!explorerResourceIsRoot && explorerResourceMoveableToTrash",
        "",
    ),
    cmd(
        EXPLORER_CONTEXT,
        "deleteFile",
        "Delete Permanently",
        "7_modification",
        20.,
        "!explorerResourceIsRoot && !explorerResourceMoveableToTrash",
        "",
    ),
    // MenuId.SearchContext
    cmd(
        SEARCH_CONTEXT,
        "search.action.replace",
        "Replace",
        "search",
        1.,
        "replaceActive && matchFocus && isEditableItem",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.replaceAllInFile",
        "Replace All",
        "search",
        1.,
        "replaceActive && fileMatchFocus && isEditableItem",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.remove",
        "Dismiss",
        "search",
        2.,
        "",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.excludeFileTypeFromSearch",
        "Exclude File Type from Search",
        "search",
        5.,
        "fileMatchFocus",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.includeFileTypeInSearch",
        "Include File Type from Search",
        "search",
        6.,
        "fileMatchFocus",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.copyMatch",
        "Copy",
        "search_2",
        1.,
        "fileMatchOrMatchFocus",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.copyPath",
        "Copy Path",
        "search_2",
        2.,
        "fileMatchOrFolderMatchWithResourceFocus",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.copyAll",
        "Copy All",
        "search_2",
        3.,
        "hasSearchResult",
        "",
    ),
    cmd(
        SEARCH_CONTEXT,
        "search.action.revealInSideBar",
        "Reveal in Explorer View",
        "search_3",
        1.,
        "fileMatchFocus && hasSearchResult",
        "",
    ),
    // The panel's tab bar: one row per view (checked while its tab is shown), the tab's own
    // `Hide '{0}'` and Hide Panel. VS Code builds them in `CompositeBar.getContextMenuActions`,
    // `showContextMenu` and `PanelPart.fillExtraContextMenuActions`.
    cmd(
        PANEL_TITLE_CONTEXT,
        "show.toggleCompositePinned",
        "Hide '{0}'",
        "1_tab",
        1.,
        "panelTabMenu && panelTabPinned",
        "panelPinnedMany",
    ),
    cmd(
        PANEL_TITLE_CONTEXT,
        "show.toggleCompositePinned",
        "Keep '{0}'",
        "1_tab",
        1.,
        "panelTabMenu && !panelTabPinned",
        "",
    ),
    toggle(
        PANEL_TITLE_CONTEXT,
        "workbench.panel.markers",
        "Problems",
        "2_views",
        1.,
        "panelPinned.problems",
        "!panelPinned.problems || panelPinnedMany",
    ),
    toggle(
        PANEL_TITLE_CONTEXT,
        "workbench.panel.output",
        "Output",
        "2_views",
        2.,
        "panelPinned.output",
        "!panelPinned.output || panelPinnedMany",
    ),
    toggle(
        PANEL_TITLE_CONTEXT,
        "workbench.panel.repl",
        "Debug Console",
        "2_views",
        3.,
        "panelPinned.debugConsole",
        "!panelPinned.debugConsole || panelPinnedMany",
    ),
    toggle(
        PANEL_TITLE_CONTEXT,
        "terminal",
        "Terminal",
        "2_views",
        4.,
        "panelPinned.terminal",
        "!panelPinned.terminal || panelPinnedMany",
    ),
    toggle(
        PANEL_TITLE_CONTEXT,
        "~remote.forwardedPorts",
        "Ports",
        "2_views",
        5.,
        "panelPinned.ports",
        "!panelPinned.ports || panelPinnedMany",
    ),
    // `VYi` in the bundle: Undo, Redo | Cut, Copy, Paste | Select All, all always on. The
    // commands are the ones VS Code names (its labels look their keybindings up by id); they
    // run on the input, not the editor (see `OpenMenu::input`).
    cmd(TEXT_INPUT_CONTEXT, "undo", "Undo", "1_undo", 1., "", ""),
    cmd(TEXT_INPUT_CONTEXT, "redo", "Redo", "1_undo", 2., "", ""),
    cmd(
        TEXT_INPUT_CONTEXT,
        "editor.action.clipboardCutAction",
        "Cut",
        "2_clipboard",
        1.,
        "",
        "",
    ),
    cmd(
        TEXT_INPUT_CONTEXT,
        "editor.action.clipboardCopyAction",
        "Copy",
        "2_clipboard",
        2.,
        "",
        "",
    ),
    cmd(
        TEXT_INPUT_CONTEXT,
        "editor.action.clipboardPasteAction",
        "Paste",
        "2_clipboard",
        3.,
        "",
        "",
    ),
    cmd(
        TEXT_INPUT_CONTEXT,
        "editor.action.selectAll",
        "Select All",
        "3_select",
        1.,
        "",
        "",
    ),
    cmd(
        PANEL_TITLE_CONTEXT,
        "workbench.action.closePanel",
        "Hide Panel",
        "4_panel",
        1.,
        "",
        "",
    ),
    // The sticky widget's menu (`MenuId.StickyScrollContext`, rendered with short titles): the
    // two toggles, both without a group, so they sort by their titles.
    MenuItem {
        toggled_title: "Sticky Scroll",
        ..toggle(
            STICKY_SCROLL_CONTEXT,
            "editor.action.toggleStickyScroll",
            "Toggle Editor Sticky Scroll",
            "",
            0.0,
            "config.editor.stickyScroll.enabled",
            "",
        )
    },
    MenuItem {
        toggled_title: "Breadcrumbs",
        short_title: "Breadcrumbs",
        ..toggle(
            STICKY_SCROLL_CONTEXT,
            "breadcrumbs.toggle",
            "Toggle Breadcrumbs",
            "",
            0.0,
            "config.breadcrumbs.enabled",
            "",
        )
    },
    // The scrollbar's menu (`ContextMenuController._showScrollbarContextMenu`): Minimap, then
    // the options, which are disabled while the minimap is off.
    toggle(
        MINIMAP_CONTEXT,
        "editor.action.toggleMinimap",
        "Minimap",
        "1_minimap",
        1.0,
        "config.editor.minimap.enabled",
        "",
    ),
    toggle(
        MINIMAP_CONTEXT,
        "nv.minimap.toggleRenderCharacters",
        "Render Characters",
        "2_options",
        1.0,
        "config.editor.minimap.renderCharacters",
        MINIMAP_ON,
    ),
    // With the minimap on these are submenus; off, each is one disabled row (the bundle's
    // `if(!enabled) return item({label, enabled})`).
    MenuItem {
        when: MINIMAP_ON,
        ..sub(
            MINIMAP_CONTEXT,
            MINIMAP_SIZE,
            "Vertical size",
            "2_options",
            2.0,
        )
    },
    MenuItem {
        when: MINIMAP_ON,
        ..sub(MINIMAP_CONTEXT, MINIMAP_SLIDER, "Slider", "2_options", 3.0)
    },
    MenuItem {
        when: MINIMAP_ON,
        ..sub(MINIMAP_CONTEXT, MINIMAP_SIDE, "Side", "2_options", 4.0)
    },
    cmd(
        MINIMAP_CONTEXT,
        "nv.minimap.size.proportional",
        "Vertical size",
        "2_options",
        2.0,
        "!config.editor.minimap.enabled",
        MINIMAP_ON,
    ),
    cmd(
        MINIMAP_CONTEXT,
        "nv.minimap.slider.mouseover",
        "Slider",
        "2_options",
        3.0,
        "!config.editor.minimap.enabled",
        MINIMAP_ON,
    ),
    cmd(
        MINIMAP_CONTEXT,
        "nv.minimap.side.right",
        "Side",
        "2_options",
        4.0,
        "!config.editor.minimap.enabled",
        MINIMAP_ON,
    ),
    toggle(
        MINIMAP_SIZE,
        "nv.minimap.size.proportional",
        "Proportional",
        "1_size",
        1.0,
        "config.editor.minimap.size == proportional",
        "",
    ),
    toggle(
        MINIMAP_SIZE,
        "nv.minimap.size.fill",
        "Fill",
        "1_size",
        2.0,
        "config.editor.minimap.size == fill",
        "",
    ),
    toggle(
        MINIMAP_SIZE,
        "nv.minimap.size.fit",
        "Fit",
        "1_size",
        3.0,
        "config.editor.minimap.size == fit",
        "",
    ),
    toggle(
        MINIMAP_SLIDER,
        "nv.minimap.slider.mouseover",
        "Mouse Over",
        "1_slider",
        1.0,
        "config.editor.minimap.showSlider == mouseover",
        "",
    ),
    toggle(
        MINIMAP_SLIDER,
        "nv.minimap.slider.always",
        "Always",
        "1_slider",
        2.0,
        "config.editor.minimap.showSlider == always",
        "",
    ),
    toggle(
        MINIMAP_SIDE,
        "nv.minimap.side.right",
        "Right",
        "1_side",
        1.0,
        "config.editor.minimap.side == right",
        "",
    ),
    toggle(
        MINIMAP_SIDE,
        "nv.minimap.side.left",
        "Left",
        "1_side",
        2.0,
        "config.editor.minimap.side == left",
        "",
    ),
    // MenuId.EditorTitle: the "..." of an editor group. VS Code's rows, each
    // `when: !editorPartModal` (true in a normal window). The `navigation` group (the split and
    // maximize icons) is drawn inline, not here. "Lock Group" has no command here.
    cmd(
        EDITOR_TITLE,
        "workbench.action.showEditorsInGroup",
        "Show Opened Editors",
        "3_open",
        10.,
        "",
        "",
    ),
    cmd(
        EDITOR_TITLE,
        "workbench.action.closeEditorsInGroup",
        "Close All",
        "5_close",
        10.,
        "",
        "",
    ),
    cmd(
        EDITOR_TITLE,
        "workbench.action.closeUnmodifiedEditors",
        "Close Saved",
        "5_close",
        20.,
        "",
        "",
    ),
    toggle(
        EDITOR_TITLE,
        "workbench.action.toggleKeepEditors",
        "Enable Preview Editors",
        "7_settings",
        10.,
        "config.workbench.editor.enablePreview",
        "",
    ),
    cmd(
        EDITOR_TITLE,
        "workbench.action.toggleMaximizeEditorGroup",
        "Maximize Group",
        "8_group_operations",
        5.,
        "!editorPartMaximizedEditorGroup && editorPartMultipleEditorGroups",
        "",
    ),
    cmd(
        EDITOR_TITLE,
        "workbench.action.toggleMaximizeEditorGroup",
        "Unmaximize Group",
        "8_group_operations",
        5.,
        "editorPartMaximizedEditorGroup",
        "",
    ),
    cmd(
        EDITOR_TITLE,
        "workbench.action.configureEditor",
        "Configure Editors",
        "9_configure",
        10.,
        "",
        "",
    ),
    // MenuId.ViewContainerTitle: the side bar's "..." holds the "Views" submenu, one row per
    // view of the container (`registerViewsVisibilityActionsForContainer`): checked while the
    // view shows, enabled while it may be hidden and is not the last one visible.
    sub(VIEW_CONTAINER_TITLE, VIEWS_SUBMENU, "Views", "", 1.),
    toggle(
        VIEWS_SUBMENU,
        "workbench.explorer.openEditorsView.toggleVisibility",
        "Open Editors",
        "",
        0.,
        "workbench.explorer.openEditorsView.visible",
        "workbench.explorer.openEditorsView.enabled",
    ),
    toggle(
        VIEWS_SUBMENU,
        "workbench.explorer.fileView.toggleVisibility",
        "Folders",
        "",
        1.,
        "workbench.explorer.fileView.visible",
        "workbench.explorer.fileView.enabled",
    ),
    toggle(
        VIEWS_SUBMENU,
        "outline.toggleVisibility",
        "Outline",
        "",
        2.0,
        "outline.visible",
        "outline.enabled",
    ),
    toggle(
        VIEWS_SUBMENU,
        "timeline.toggleVisibility",
        "Timeline",
        "",
        3.0,
        "timeline.visible",
        "timeline.enabled",
    ),
    // MenuId.ViewContainerTitleContext: the same rows, flat, on a right click of the title.
    toggle(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "workbench.explorer.openEditorsView.toggleVisibility",
        "Open Editors",
        "1_toggleVisibility",
        0.,
        "workbench.explorer.openEditorsView.visible",
        "workbench.explorer.openEditorsView.enabled",
    ),
    toggle(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "workbench.explorer.fileView.toggleVisibility",
        "Folders",
        "1_toggleVisibility",
        1.,
        "workbench.explorer.fileView.visible",
        "workbench.explorer.fileView.enabled",
    ),
    toggle(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "outline.toggleVisibility",
        "Outline",
        "1_toggleVisibility",
        2.0,
        "outline.visible",
        "outline.enabled",
    ),
    toggle(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "timeline.toggleVisibility",
        "Timeline",
        "1_toggleVisibility",
        3.0,
        "timeline.visible",
        "timeline.enabled",
    ),
    // "Move Primary Side Bar Right/Left" (`3_workbench_layout_move`, order 1): the container
    // is the side bar's (`viewContainerLocation == sidebar`); both rows run
    // `toggleSidebarPosition` and the title names the side the bar goes to.
    cmd(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "workbench.action.toggleSidebarPosition",
        "Move Primary Side Bar Right",
        "3_workbench_layout_move",
        1.,
        "config.workbench.sideBar.location != right",
        "",
    ),
    cmd(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "workbench.action.toggleSidebarPosition",
        "Move Primary Side Bar Left",
        "3_workbench_layout_move",
        1.,
        "config.workbench.sideBar.location == right",
        "",
    ),
    // "Activity Bar Position" (`3_workbench_layout_move`, order 1, ahead of the move row: equal
    // orders are broken by title) and "Hide Primary Side Bar" (`toggleSidebarVisibility`, order 2, `sideBarVisible`).
    sub(
        VIEW_CONTAINER_TITLE_CONTEXT,
        ACTIVITY_BAR_POSITION_MENU,
        "Activity Bar Position",
        "3_workbench_layout_move",
        1.,
    ),
    cmd(
        VIEW_CONTAINER_TITLE_CONTEXT,
        "workbench.action.toggleSidebarVisibility",
        "Hide Primary Side Bar",
        "3_workbench_layout_move",
        2.,
        "sideBarVisible",
        "",
    ),
    toggle(
        ACTIVITY_BAR_POSITION_MENU,
        "workbench.action.activityBarLocation.default",
        "Default",
        "",
        1.,
        "config.workbench.activityBar.location == default",
        "",
    ),
    toggle(
        ACTIVITY_BAR_POSITION_MENU,
        "workbench.action.activityBarLocation.hide",
        "Hidden",
        "",
        4.,
        "config.workbench.activityBar.location == hidden",
        "",
    ),
    // MenuId.ViewTitle for the Outline view (`outline.*` registrations).
    MenuItem {
        when: "view == outline",
        ..toggle(
            VIEW_TITLE,
            "outline.followCursor",
            "Follow Cursor",
            "config",
            1.0,
            "outlineFollowsCursor",
            "",
        )
    },
    MenuItem {
        when: "view == outline",
        ..toggle(
            VIEW_TITLE,
            "outline.filterOnType",
            "Filter on Type",
            "config",
            2.0,
            "outlineFiltersOnType",
            "",
        )
    },
    MenuItem {
        when: "view == outline",
        ..toggle(
            VIEW_TITLE,
            "outline.sortByPosition",
            "Sort By: Position",
            "sort",
            1.0,
            "outlineSortMode == 0",
            "",
        )
    },
    MenuItem {
        when: "view == outline",
        ..toggle(
            VIEW_TITLE,
            "outline.sortByName",
            "Sort By: Name",
            "sort",
            2.0,
            "outlineSortMode == 1",
            "",
        )
    },
    MenuItem {
        when: "view == outline",
        ..toggle(
            VIEW_TITLE,
            "outline.sortByKind",
            "Sort By: Category",
            "sort",
            3.0,
            "outlineSortMode == 2",
            "",
        )
    },
    // MenuId.ViewTitleContext: "Hide '<view>'" (`1_hide`, `view == X && X.visible`; `{0}` is
    // filled from the request), disabled under the same condition as the toggle, then every
    // view's toggle (`2_toggleVisibility`, `view` is one of the visible views).
    cmd(
        VIEW_TITLE_CONTEXT,
        "workbench.explorer.openEditorsView.removeView",
        "Hide '{0}'",
        "1_hide",
        1.,
        "view == workbench.explorer.openEditorsView && workbench.explorer.openEditorsView.visible",
        "workbench.explorer.openEditorsView.enabled",
    ),
    cmd(
        VIEW_TITLE_CONTEXT,
        "workbench.explorer.fileView.removeView",
        "Hide '{0}'",
        "1_hide",
        1.,
        "view == workbench.explorer.fileView && workbench.explorer.fileView.visible",
        "workbench.explorer.fileView.enabled",
    ),
    cmd(
        VIEW_TITLE_CONTEXT,
        "outline.removeView",
        "Hide '{0}'",
        "1_hide",
        1.,
        "view == outline && outline.visible",
        "outline.enabled",
    ),
    cmd(
        VIEW_TITLE_CONTEXT,
        "timeline.removeView",
        "Hide '{0}'",
        "1_hide",
        1.,
        "view == timeline && timeline.visible",
        "timeline.enabled",
    ),
    MenuItem {
        when: ALL_EXPLORER_VIEWS,
        ..toggle(
            VIEW_TITLE_CONTEXT,
            "workbench.explorer.openEditorsView.toggleVisibility",
            "Open Editors",
            "2_toggleVisibility",
            0.,
            "workbench.explorer.openEditorsView.visible",
            "workbench.explorer.openEditorsView.enabled",
        )
    },
    MenuItem {
        when: ALL_EXPLORER_VIEWS,
        ..toggle(
            VIEW_TITLE_CONTEXT,
            "workbench.explorer.fileView.toggleVisibility",
            "Folders",
            "2_toggleVisibility",
            1.,
            "workbench.explorer.fileView.visible",
            "workbench.explorer.fileView.enabled",
        )
    },
    MenuItem {
        when: ALL_EXPLORER_VIEWS,
        ..toggle(
            VIEW_TITLE_CONTEXT,
            "outline.toggleVisibility",
            "Outline",
            "2_toggleVisibility",
            2.0,
            "outline.visible",
            "outline.enabled",
        )
    },
    MenuItem {
        when: ALL_EXPLORER_VIEWS,
        ..toggle(
            VIEW_TITLE_CONTEXT,
            "timeline.toggleVisibility",
            "Timeline",
            "2_toggleVisibility",
            3.0,
            "timeline.visible",
            "timeline.enabled",
        )
    },
    MenuItem {
        when: "activeLogOutput.isLog",
        ..toggle(
            OUTPUT_FILTER_MENU,
            "workbench.actions.workbench.panel.output.toggle.trace",
            "Trace",
            "2_log_filter",
            0.,
            "output.filter.trace",
            "",
        )
    },
    MenuItem {
        when: "activeLogOutput.isLog",
        ..toggle(
            OUTPUT_FILTER_MENU,
            "workbench.actions.workbench.panel.output.toggle.debug",
            "Debug",
            "2_log_filter",
            1.,
            "output.filter.debug",
            "",
        )
    },
    MenuItem {
        when: "activeLogOutput.isLog",
        ..toggle(
            OUTPUT_FILTER_MENU,
            "workbench.actions.workbench.panel.output.toggle.info",
            "Info",
            "2_log_filter",
            2.,
            "output.filter.info",
            "",
        )
    },
    MenuItem {
        when: "activeLogOutput.isLog",
        ..toggle(
            OUTPUT_FILTER_MENU,
            "workbench.actions.workbench.panel.output.toggle.warn",
            "Warning",
            "2_log_filter",
            3.,
            "output.filter.warning",
            "",
        )
    },
    MenuItem {
        when: "activeLogOutput.isLog",
        ..toggle(
            OUTPUT_FILTER_MENU,
            "workbench.actions.workbench.panel.output.toggle.error",
            "Error",
            "2_log_filter",
            4.,
            "output.filter.error",
            "",
        )
    },
    // The Problems view's filter menu: the severities, then the file filters (the excluded
    // files row is checked while `files.exclude` does not apply).
    toggle(
        PROBLEMS_FILTER_MENU,
        "workbench.actions.workbench.panel.markers.view.toggleErrors",
        "Show Errors",
        "1_filter",
        1.,
        "problems.filter.errors",
        "",
    ),
    toggle(
        PROBLEMS_FILTER_MENU,
        "workbench.actions.workbench.panel.markers.view.toggleWarnings",
        "Show Warnings",
        "1_filter",
        2.,
        "problems.filter.warnings",
        "",
    ),
    toggle(
        PROBLEMS_FILTER_MENU,
        "workbench.actions.workbench.panel.markers.view.toggleInfos",
        "Show Infos",
        "1_filter",
        3.,
        "problems.filter.info",
        "",
    ),
    toggle(
        PROBLEMS_FILTER_MENU,
        "workbench.actions.workbench.panel.markers.view.toggleActiveFile",
        "Show Active File Only",
        "2_filter",
        1.,
        "problems.filter.activeFile",
        "",
    ),
    toggle(
        PROBLEMS_FILTER_MENU,
        "workbench.actions.workbench.panel.markers.view.toggleExcludedFiles",
        "Show Excluded Files",
        "2_filter",
        2.,
        "!problems.filter.excludedFiles",
        "",
    ),
    // `MenuId.ProblemsPanelContext`.
    cmd(
        PROBLEMS_PANEL_CONTEXT,
        "problems.action.copy",
        "Copy",
        "navigation",
        0.,
        "focusedView == workbench.panel.markers.view && problemsVisibility && !relatedInformationFocus",
        "",
    ),
    cmd(
        PROBLEMS_PANEL_CONTEXT,
        "problems.action.copyMessage",
        "Copy Message",
        "navigation",
        0.,
        "problemFocus",
        "",
    ),
    cmd(
        PROBLEMS_PANEL_CONTEXT,
        "problems.action.copyRelatedInformationMessage",
        "Copy Message",
        "navigation",
        0.,
        "relatedInformationFocus",
        "",
    ),
    // MenuId.SCMTitle and the git extension's submenus (package.json `menus`). Rows of
    // commands that are not registered yet are hidden by `build_menu`.
    cmd(
        SCM_TITLE,
        "git.pull",
        "Pull",
        "1_header",
        1.,
        "scmProvider == git",
        "",
    ),
    cmd(
        SCM_TITLE,
        "git.push",
        "Push",
        "1_header",
        2.,
        "scmProvider == git",
        "",
    ),
    cmd(
        SCM_TITLE,
        "git.clone",
        "Clone",
        "1_header",
        3.,
        "scmProvider == git",
        "",
    ),
    cmd(
        SCM_TITLE,
        "git.checkout",
        "Checkout to...",
        "1_header",
        4.,
        "scmProvider == git",
        "",
    ),
    cmd(
        SCM_TITLE,
        "git.fetch",
        "Fetch",
        "1_header",
        5.,
        "scmProvider == git",
        "",
    ),
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_COMMIT_MENU, "Commit", "2_main", 1.)
    },
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_CHANGES_MENU, "Changes", "2_main", 2.)
    },
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_PULLPUSH_MENU, "Pull, Push", "2_main", 3.)
    },
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_BRANCH_MENU, "Branch", "2_main", 4.)
    },
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_REMOTES_MENU, "Remote", "2_main", 5.)
    },
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_STASH_MENU, "Stash", "2_main", 6.)
    },
    MenuItem {
        when: "scmProvider == git",
        ..sub(SCM_TITLE, GIT_TAGS_MENU, "Tags", "2_main", 7.)
    },
    cmd(
        SCM_TITLE,
        "git.showOutput",
        "Show Git Output",
        "3_footer",
        0.,
        "scmProvider == git",
        "",
    ),
    cmd(
        GIT_COMMIT_MENU,
        "git.commit",
        "Commit",
        "1_commit",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_COMMIT_MENU,
        "git.undoCommit",
        "Undo Last Commit",
        "1_commit",
        4.,
        "",
        "",
    ),
    cmd(
        GIT_COMMIT_MENU,
        "git.rebaseAbort",
        "Abort Rebase",
        "1_commit",
        5.,
        "",
        "gitRebaseInProgress",
    ),
    cmd(
        GIT_COMMIT_MENU,
        "git.commitAmend",
        "Commit (Amend)",
        "3_amend",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_COMMIT_MENU,
        "git.commitStagedAmend",
        "Commit Staged (Amend)",
        "3_amend",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_COMMIT_MENU,
        "git.commitAllAmend",
        "Commit All (Amend)",
        "3_amend",
        3.,
        "",
        "",
    ),
    cmd(
        GIT_CHANGES_MENU,
        "git.stageAll",
        "Stage All Changes",
        "changes",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_CHANGES_MENU,
        "git.unstageAll",
        "Unstage All Changes",
        "changes",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_CHANGES_MENU,
        "git.cleanAll",
        "Discard All Changes",
        "changes",
        3.,
        "",
        "",
    ),
    cmd(GIT_PULLPUSH_MENU, "git.sync", "Sync", "1_sync", 1., "", ""),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.syncRebase",
        "Sync (Rebase)",
        "1_sync",
        2.,
        "gitState == idle",
        "",
    ),
    cmd(GIT_PULLPUSH_MENU, "git.pull", "Pull", "2_pull", 1., "", ""),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.pullRebase",
        "Pull (Rebase)",
        "2_pull",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.pullFrom",
        "Pull from...",
        "2_pull",
        3.,
        "",
        "",
    ),
    cmd(GIT_PULLPUSH_MENU, "git.push", "Push", "3_push", 1., "", ""),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.pushForce",
        "Push (Force)",
        "3_push",
        2.,
        "config.git.allowForcePush",
        "",
    ),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.pushTo",
        "Push to...",
        "3_push",
        3.,
        "",
        "",
    ),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.pushToForce",
        "Push to... (Force)",
        "3_push",
        4.,
        "config.git.allowForcePush",
        "",
    ),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.fetch",
        "Fetch",
        "4_fetch",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.fetchPrune",
        "Fetch (Prune)",
        "4_fetch",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_PULLPUSH_MENU,
        "git.fetchAll",
        "Fetch From All Remotes",
        "4_fetch",
        3.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.branch",
        "Create Branch...",
        "2_branch",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.branchFrom",
        "Create Branch From...",
        "2_branch",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.merge",
        "Merge...",
        "1_merge",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.rebase",
        "Rebase Branch...",
        "1_merge",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.renameBranch",
        "Rename Branch...",
        "3_modify",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.deleteBranch",
        "Delete Branch...",
        "3_modify",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.deleteRemoteBranch",
        "Delete Remote Branch...",
        "3_modify",
        3.,
        "",
        "",
    ),
    cmd(
        GIT_BRANCH_MENU,
        "git.publish",
        "Publish Branch...",
        "4_publish",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_REMOTES_MENU,
        "git.addRemote",
        "Add Remote...",
        "remote",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_REMOTES_MENU,
        "git.removeRemote",
        "Remove Remote",
        "remote",
        2.,
        "",
        "",
    ),
    cmd(GIT_STASH_MENU, "git.stash", "Stash", "1_stash", 1.0, "", ""),
    cmd(
        GIT_STASH_MENU,
        "git.stashIncludeUntracked",
        "Stash (Include Untracked)",
        "1_stash",
        2.0,
        "",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashStaged",
        "Stash Staged",
        "1_stash",
        3.0,
        "gitVersion2.35",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashApplyLatest",
        "Apply Latest Stash",
        "2_apply",
        1.0,
        "",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashApply",
        "Apply Stash...",
        "2_apply",
        2.0,
        "",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashPopLatest",
        "Pop Latest Stash",
        "3_pop",
        1.0,
        "",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashPop",
        "Pop Stash...",
        "3_pop",
        2.0,
        "",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashDrop",
        "Drop Stash...",
        "4_drop",
        1.0,
        "",
        "",
    ),
    cmd(
        GIT_STASH_MENU,
        "git.stashDropAll",
        "Drop All Stashes...",
        "4_drop",
        2.0,
        "",
        "",
    ),
    cmd(
        GIT_TAGS_MENU,
        "git.createTag",
        "Create Tag...",
        "1_tags",
        1.,
        "",
        "",
    ),
    cmd(
        GIT_TAGS_MENU,
        "git.deleteTag",
        "Delete Tag...",
        "1_tags",
        2.,
        "",
        "",
    ),
    cmd(
        GIT_TAGS_MENU,
        "git.deleteRemoteTag",
        "Delete Remote Tag...",
        "1_tags",
        3.,
        "",
        "",
    ),
    cmd(
        GIT_TAGS_MENU,
        "git.pushTags",
        "Push Tags",
        "2_tags",
        1.,
        "",
        "",
    ),
];

/// The context keys the rows' `when` and `precondition` clauses read besides the ones the
/// workbench sets for keybindings ([`crate::CONTEXT_KEYS`]); each menu's source sets them.
pub const MENU_CONTEXT_KEYS: &[&str] = &[
    "view",
    "config.breadcrumbs.enabled",
    "config.workbench.sideBar.location",
    "workbench.explorer.openEditorsView.visible",
    "workbench.explorer.openEditorsView.enabled",
    "workbench.explorer.fileView.visible",
    "workbench.explorer.fileView.enabled",
    "outline.visible",
    "outline.enabled",
    "timeline.visible",
    "timeline.enabled",
    "timelineItem",
    "groupFocusedInOpenEditors",
    "dirtyEditorFocusedInOpenEditors",
    "readonlyEditorFocusedInOpenEditors",
    "autoSaveAfterShortDelayContext",
    "dirtyWorkingCopies",
    "resourceScheme",
    "panelTabMenu",
    "panelPinnedMany",
    "panelTabPinned",
    "panelPinned.problems",
    "panelPinned.output",
    "panelPinned.debugConsole",
    "panelPinned.terminal",
    "panelPinned.ports",
    "editorSimpleInput",
    "activeEditorCannotClose",
    "groupEditorsCount",
    "editorTabsVisible",
    "activeEditorIsLastInGroup",
    "multipleEditorsSelectedInGroup",
    "activeEditorIsDirty",
    "isFileSystemResource",
    "config.workbench.editor.enablePreview",
    "activeEditorIsNotPreview",
    "splitEditorsVertically",
    "config.editor.minimap.enabled",
    "config.editor.minimap.renderCharacters",
    "config.editor.minimap.size",
    "config.editor.minimap.showSlider",
    "config.editor.minimap.side",
    "config.editor.stickyScroll.enabled",
];

/// VS Code sorts groups with `localeCompare`: punctuation before digits before letters,
/// character by character (so `1_close` < `1_close_save` < `11_share` < `2_files`);
/// `navigation` first.
pub fn group_cmp(a: &str, b: &str) -> Ordering {
    match (a == "navigation", b == "navigation") {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    let key = |c: char| -> (u8, char) {
        if c.is_alphabetic() {
            (2, c.to_lowercase().next().unwrap_or(c))
        } else if c.is_ascii_digit() {
            (1, c)
        } else {
            (0, c)
        }
    };
    a.chars().map(key).cmp(b.chars().map(key))
}

fn holds(clause: &str, ctx: &ContextKeys) -> bool {
    if clause.is_empty() {
        return true;
    }
    match WhenExpr::parse(clause) {
        Ok(expr) => expr.eval(ctx),
        Err(err) => {
            tracing::warn!(clause, %err, "menu clause does not parse");
            false
        }
    }
}

/// The entries of `menu` in `ctx`: rows whose `when` holds and whose command is registered,
/// in group and order, separators between groups; a row whose `precondition` fails is
/// disabled. A submenu with no entries is left out.
pub fn build_menu(
    items: &[MenuItem],
    menu: MenuId,
    ctx: &ContextKeys,
    commands: &Registry<AppHandler>,
    keymap: &Keymap,
) -> Vec<Entry> {
    build_menu_with(items, menu, ctx, commands, keymap, Vec::new())
}

/// [`build_menu`] with `more` rows among them.
fn build_menu_with(
    items: &[MenuItem],
    menu: MenuId,
    ctx: &ContextKeys,
    commands: &Registry<AppHandler>,
    keymap: &Keymap,
    more: Vec<MenuRow>,
) -> Vec<Entry> {
    let rows: Vec<&MenuItem> = items
        .iter()
        .filter(|i| i.menu == menu && holds(i.when, ctx))
        .filter(|i| match i.kind {
            Kind::Command(id) => commands.contains(id),
            Kind::Submenu(_) => true,
        })
        .collect();
    let mut all = more;
    for row in rows {
        let entry = match row.kind {
            Kind::Command(id) => {
                // `MenuItemAction`: a checked row takes `toggled.title`; with `renderShortTitle`
                // the label is the short title.
                let checked = !row.toggled.is_empty() && holds(row.toggled, ctx);
                let label = match (checked, row.toggled_title, row.short_title) {
                    (true, t, _) if !t.is_empty() => t,
                    (_, _, s) if !s.is_empty() => s,
                    _ => row.title,
                };
                let mut e = Entry::item(id, label);
                if let Some(binding) = keymap.primary_binding_for(id, ctx) {
                    e = e.with_keybinding(mac_label(&binding));
                }
                if !holds(row.precondition, ctx) {
                    e = e.disabled();
                }
                if !row.toggled.is_empty() {
                    e = e.checked(checked);
                }
                e
            }
            Kind::Submenu(sub) => {
                let inner = build_menu(items, sub, ctx, commands, keymap);
                if inner.is_empty() {
                    continue;
                }
                Entry::submenu(row.title, inner)
            }
        };
        all.push(MenuRow {
            group: row.group.to_string(),
            order: row.order,
            title: row.title.to_string(),
            entry,
        });
    }
    all.sort_by(|a, b| {
        // `compareMenuItems`: group, then order, then the titles (`localeCompare`).
        group_cmp(&a.group, &b.group)
            .then(a.order.partial_cmp(&b.order).unwrap_or(Ordering::Equal))
            .then_with(|| locale_compare(&a.title, &b.title))
    });
    entries_of(all)
}

/// A row that is not in [`MENU_ITEMS`]: an extension's.
pub(crate) struct MenuRow {
    pub(crate) group: String,
    pub(crate) order: f32,
    pub(crate) title: String,
    pub(crate) entry: Entry,
}

/// `rows` as they are, separators between groups.
pub(crate) fn entries_of(rows: impl IntoIterator<Item = MenuRow>) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut previous: Option<String> = None;
    for row in rows {
        if previous.as_ref().is_some_and(|g| *g != row.group) {
            entries.push(Entry::Separator);
        }
        previous = Some(row.group);
        entries.push(row.entry);
    }
    entries
}

/// Whether `menu` has a row at all, whatever the context: a registered command, or a submenu
/// that has one. Cheap (no context, no allocation), for deciding per frame whether a "..."
/// button is drawn; opening it builds the rows for real with [`build_menu`], and a menu whose
/// rows all fail their `when` then shows nothing.
pub fn has_rows(items: &[MenuItem], menu: MenuId, commands: &Registry<AppHandler>) -> bool {
    items.iter().any(|i| {
        i.menu == menu
            && match i.kind {
                Kind::Command(id) => commands.contains(id),
                Kind::Submenu(sub) => has_rows(items, sub, commands),
            }
    })
}

/// `{0}` in the labels of `entries` becomes `arg`.
fn fill_label_arg(entries: &mut [Entry], arg: &str) {
    for entry in entries {
        match entry {
            Entry::Item(item) => item.label = item.label.replace("{0}", arg).into(),
            Entry::Submenu(sub) => fill_label_arg(&mut sub.entries, arg),
            Entry::Separator => {}
        }
    }
}

/// How VS Code returns the focus when a context menu goes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restore {
    /// To whatever had it (the Explorer's tree, ...).
    Previous,
    /// To the active editor (`onHide: groupsView.activeGroup.focus()`).
    ActiveEditor,
}

/// What a context menu is about: it closes when this goes away.
#[derive(Clone, Debug)]
pub(crate) enum MenuTarget {
    /// A document with a tab in some group.
    Doc(crate::documents::DocId),
    /// An Explorer entry (or the folder itself).
    Path(std::path::PathBuf),
    /// The Search view's results, as of this generation.
    Results(u64),
    /// The panel, while it is shown.
    Panel,
    /// A text input, while it exists.
    Input(gpui::WeakEntity<TextInput>),
    /// Nothing in particular: the menu stays until it is dismissed (the Manage menu).
    Global,
    /// The window's own chrome (the "..." of the side bar): alive as long as the window is.
    Chrome,
    /// An editor group, by id: the menu closes when the group is gone.
    Group(nv_workspace::GroupId),
}

/// What opens a context menu.
pub(crate) struct MenuRequest {
    pub menu: MenuId,
    /// Context keys over the workbench's for the rows' clauses and keybinding labels.
    pub keys: ContextKeys,
    /// What the chosen command is given (VS Code's `getActionsContext` / `arg`).
    pub args: Args,
    /// Window coordinates.
    pub anchor: Rect,
    pub restore: Restore,
    /// What `{0}` in the titles stands for (`Hide '{0}'`).
    pub label_arg: Option<String>,
    pub target: MenuTarget,
}

/// An open context menu and what runs its commands.
pub struct OpenMenu {
    pub(crate) menu: gpui::Entity<ContextMenu>,
    /// The context VS Code's `getActionsContext`/`menuActionOptions.arg` gives the commands.
    args: Args,
    target: MenuTarget,
    /// The commands of a text input's menu run on this input, not on the editor.
    input: Option<gpui::WeakEntity<TextInput>>,
    return_focus: Option<FocusHandle>,
    restore: Restore,
    _subscription: Subscription,
}

fn menu_style(cx: &App) -> MenuStyle {
    let t = cx.theme();
    MenuStyle {
        font_family: ".SystemUIFont".into(),
        background: color(t, "menu.background"),
        foreground: color(t, "menu.foreground"),
        selection_background: color(t, "menu.selectionBackground"),
        selection_foreground: color(t, "menu.selectionForeground"),
        // Unset in Dark Modern: no outline, rather than the missing-key magenta.
        selection_border: t.color("menu.selectionBorder").map(hsla_of),
        separator: color(t, "menu.separatorBackground"),
        border: color(t, "menu.border"),
        disabled_foreground: color(t, "disabledForeground"),
    }
}

/// Runs a text-input menu command on `input`.
fn run_input_command(
    command: &str,
    input: &gpui::WeakEntity<TextInput>,
    _window: &mut Window,
    cx: &mut App,
) {
    let Some(input) = input.upgrade() else { return };
    input.update(cx, |input, cx| match command {
        "undo" => input.undo(cx),
        "redo" => input.redo(cx),
        "editor.action.clipboardCutAction" => input.cut(cx),
        "editor.action.clipboardCopyAction" => input.copy(cx),
        "editor.action.clipboardPasteAction" => input.paste(cx),
        "editor.action.selectAll" => input.select_all(cx),
        _ => {}
    });
}

/// What `when` clauses know of a file (`ResourceContextKey`): of the one open in `editor`, its
/// language too.
pub(crate) fn write_resource(
    path: &std::path::Path,
    editor: Option<&nv_editor::Editor>,
    keys: &mut ContextKeys,
    cx: &App,
) {
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let language = match editor {
        Some(editor) => crate::lsp::language_id(path, editor, cx),
        None => {
            let known = crate::extension_data::language_of(path, cx);
            known.unwrap_or("plaintext").to_string()
        }
    };
    if editor.is_some() {
        keys.set("editorLangId", language.as_str());
    }
    keys.set("resourceLangId", language.as_str());
    keys.set("resourceScheme", "file");
    keys.set("resourceFilename", part(path.file_name()).as_str());
    let ending = part(path.extension());
    let dot = if ending.is_empty() { "" } else { "." };
    keys.set("resourceExtname", format!("{dot}{ending}").as_str());
    keys.set("resourcePath", path.to_string_lossy().as_ref());
    let folder = path.parent().unwrap_or(path);
    keys.set("resourceDirname", folder.to_string_lossy().as_ref());
}

/// The anchor VS Code gives a mouse event: a 2×2 box at the pointer.
pub fn pointer_anchor(position: gpui::Point<gpui::Pixels>) -> Rect {
    Rect::new(position.x.as_f32(), position.y.as_f32(), 2., 2.)
}

impl Workbench {
    /// Shows the menu `request` asks for. Nothing is shown when no row qualifies.
    pub(crate) fn show_context_menu(
        &mut self,
        request: MenuRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MenuRequest {
            menu,
            keys,
            args,
            anchor,
            restore,
            label_arg,
            target,
        } = request;
        let ctx = ContextKeys::layered(&[&self.context_in(window, cx), &keys]);
        let more = self.rows_of_extensions(menu, &target, &ctx, cx);
        let mut entries = build_menu_with(
            MENU_ITEMS,
            menu,
            &ctx,
            &cx.global::<Commands>().0,
            &cx.global::<KeymapGlobal>().keymap,
            more,
        );
        if let Some(arg) = &label_arg {
            fill_label_arg(&mut entries, arg);
        }
        self.present_context_menu(entries, anchor, args, restore, target, window, cx);
    }

    /// The rows extensions add to one of the app's menus, for what the menu is about.
    fn rows_of_extensions(
        &mut self,
        menu: MenuId,
        target: &MenuTarget,
        ctx: &ContextKeys,
        cx: &App,
    ) -> Vec<MenuRow> {
        let name = match menu {
            EDITOR_CONTEXT => "editor/context",
            EDITOR_TITLE => "editor/title",
            EDITOR_TITLE_CONTEXT => "editor/title/context",
            EXPLORER_CONTEXT => "explorer/context",
            PANEL_TITLE_CONTEXT => return self.panel_extension_rows(),
            _ => return Vec::new(),
        };
        let given = match target {
            MenuTarget::Doc(id) => self.exthost_uri_of(*id).map(|(uri, _)| vec![uri]),
            MenuTarget::Group(id) => {
                let group = self.groups.index_of_group(*id);
                let doc = group.and_then(|g| self.groups.groups()[g].active_doc());
                doc.and_then(|d| self.exthost_uri_of(d))
                    .map(|(uri, _)| vec![uri])
            }
            MenuTarget::Path(path) => {
                let uri = nv_exthost::dto::file_uri(path);
                Some(vec![uri.clone(), serde_json::json!([uri])])
            }
            _ => None,
        };
        let mut rows = self.extension_menu_rows(name, ctx, &given.unwrap_or_default(), cx);
        if menu == EDITOR_TITLE {
            // Those are buttons.
            rows.retain(|r| r.group != "navigation");
        }
        rows
    }

    /// Shows a menu of ready-made `entries`; nothing is shown when there are none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_context_menu(
        &mut self,
        entries: Vec<Entry>,
        anchor: Rect,
        args: Args,
        restore: Restore,
        target: MenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A press waiting to be replayed belongs to the menu that took it, not to this one.
        self.replay_press = None;
        // A menu already open is closed the normal way (its input gets the focus back, or its
        // blur is replayed), and what it would have returned the focus to stays the new
        // menu's: unless that was an input that has gone.
        let inherited = self.context_menu.as_ref().and_then(|m| {
            let dead = m.input.as_ref().is_some_and(|i| i.upgrade().is_none());
            m.return_focus.clone().filter(|_| !dead)
        });
        self.close_context_menu(window, cx);
        let return_focus = inherited.or_else(|| window.focused(cx));
        if entries.is_empty() {
            return;
        }
        let style = menu_style(cx);
        let widget = cx.new(|cx| ContextMenu::new(entries, anchor, style, window, cx));
        let subscription = cx.subscribe_in(&widget, window, |wb, _, ev, window, cx| {
            wb.on_context_menu_event(ev.clone(), window, cx)
        });
        let input = match &target {
            MenuTarget::Input(input) => Some(input.clone()),
            _ => None,
        };
        let menu_focus = widget.focus_handle(cx);
        self.context_menu = Some(OpenMenu {
            menu: widget,
            args,
            target,
            input,
            return_focus,
            restore,
            _subscription: subscription,
        });
        // After the menu is recorded: what the input's host does when it loses the focus
        // (the Explorer's edit box commits, the palette closes) waits for the menu.
        window.focus(&menu_focus, cx);
        cx.notify();
    }

    /// Closes the open menu when what it is about has gone, and replays the right press its
    /// block took (called when the window renders, after the state that changed it).
    pub(crate) fn sync_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.context_menu
            && !self.menu_target_exists(&open.target)
        {
            self.close_context_menu(window, cx);
        }
        if self.context_menu.is_none()
            && let Some(press) = self.replay_press.take()
        {
            // Once this frame is drawn the block is gone and the press reaches what is below.
            window.defer(cx, move |window, cx| {
                window.dispatch_event(gpui::PlatformInput::MouseDown(press), cx);
            });
        }
    }

    fn menu_target_exists(&self, target: &MenuTarget) -> bool {
        match target {
            MenuTarget::Doc(doc) => self.groups.groups().iter().any(|g| g.contains(*doc)),
            MenuTarget::Path(path) => self
                .explorer
                .as_ref()
                .is_some_and(|e| path == e.tree.root() || e.tree.contains(path)),
            MenuTarget::Results(generation) => self
                .search
                .as_ref()
                .is_some_and(|s| s.results_generation() == *generation),
            MenuTarget::Panel => self.panel_visible,
            MenuTarget::Input(input) => input.upgrade().is_some(),
            MenuTarget::Global | MenuTarget::Chrome => true,
            MenuTarget::Group(id) => self.groups.index_of_group(*id).is_some(),
        }
    }

    /// Closes the open context menu, if any, handing the focus back when the menu had it.
    pub fn dismiss_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context_menu(window, cx);
    }

    fn close_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Args> {
        let open = self.context_menu.take()?;
        let had_focus = open.menu.focus_handle(cx).contains_focused(window, cx);
        let input = open.input.as_ref().and_then(|i| i.upgrade());
        if had_focus {
            match (open.restore, open.return_focus) {
                (Restore::ActiveEditor, _) | (_, None) => self.focus_main_part(window, cx),
                // The input the menu was about may be gone: never focus its dead handle.
                (Restore::Previous, _) if open.input.is_some() && input.is_none() => {
                    self.focus_main_part(window, cx)
                }
                (Restore::Previous, Some(handle)) => window.focus(&handle, cx),
            }
        }
        if let Some(input) = input {
            self.replay_input_blur(&input, window, cx);
        }
        cx.notify();
        Some(open.args)
    }

    /// The input's host did nothing when the input lost the focus to its menu. If the focus
    /// is not back on the input now (a shortcut under the menu moved it), do what a normal
    /// blur does: the Explorer's edit box commits or cancels, the palette and the breadcrumb
    /// picker close. The focus stays where the shortcut put it.
    fn replay_input_blur(
        &mut self,
        input: &gpui::Entity<TextInput>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if input.focus_handle(cx).contains_focused(window, cx) {
            return;
        }
        let focus = window.focused(cx);
        let active = self.groups.active_doc();
        let edit_box = self
            .explorer
            .as_ref()
            .and_then(|e| e.edit.as_ref())
            .is_some_and(|e| e.input == *input);
        if edit_box {
            self.finish_edit(true, window, cx);
        }
        if self
            .quick
            .as_ref()
            .is_some_and(|q| !q.picker.focus_handle(cx).contains_focused(window, cx))
        {
            self.dismiss_quick(window, cx);
        }
        if self.breadcrumb_picker.is_some() && !self.picker_focus.contains_focused(window, cx) {
            self.close_breadcrumb_picker(false, window, cx);
        }
        // Unless the host opened another editor, which took the focus itself.
        if self.groups.active_doc() == active
            && let Some(focus) = focus
        {
            window.focus(&focus, cx);
        }
    }

    fn on_context_menu_event(
        &mut self,
        ev: ContextMenuEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            ContextMenuEvent::Dismiss => {
                self.close_context_menu(window, cx);
            }
            ContextMenuEvent::PressedOutside(press) => {
                self.close_context_menu(window, cx);
                self.replay_press = Some(press);
                cx.notify();
            }
            ContextMenuEvent::Activate(command) => {
                // A row of the status bar's menu that is not a command.
                if let Some(action) = crate::statusbar::parse_menu_id(&command) {
                    self.close_context_menu(window, cx);
                    self.run_status_menu_action(action, cx);
                    return;
                }
                if let Some(ix) = crate::git_tab::parse_menu_id(&command) {
                    self.close_context_menu(window, cx);
                    if let Some(tab) = self.git_tab() {
                        window.defer(cx, move |window, cx| {
                            tab.update(cx, |tab, cx| tab.run_menu(ix, window, cx))
                        });
                    }
                    return;
                }
                if let Some(n) = crate::extension_trees::parse_menu_id(&command) {
                    self.close_context_menu(window, cx);
                    self.run_extension_menu(n, window, cx);
                    return;
                }
                if let Some(fix) = crate::scm_input::parse_fix_id(&command) {
                    self.close_context_menu(window, cx);
                    self.scm_input_apply_fix(fix, cx);
                    return;
                }
                if let Some(action) = crate::notifications::parse_menu_id(&command) {
                    self.close_context_menu(window, cx);
                    self.run_notification_menu_action(action, window, cx);
                    return;
                }
                let input = self.context_menu.as_ref().and_then(|m| m.input.clone());
                // The focus goes back first (VS Code hides the menu, then runs the action).
                if let Some(args) = self.close_context_menu(window, cx) {
                    match input {
                        Some(input) => run_input_command(&command, &input, window, cx),
                        None => {
                            dispatch_command(&command, &args, window, cx);
                        }
                    }
                }
            }
        }
    }

    /// The menu of text input `input` for a right click at `position` (VS Code's
    /// `TextInputActionsProvider`): Undo, Redo, Cut, Copy, Paste, Select All, on the input.
    pub(crate) fn show_text_input_menu(
        &mut self,
        input: gpui::Entity<TextInput>,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_context_menu(
            MenuRequest {
                menu: TEXT_INPUT_CONTEXT,
                keys: ContextKeys::new(),
                args: Args::none(),
                anchor: pointer_anchor(position),
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Input(input.downgrade()),
            },
            window,
            cx,
        );
    }

    /// The editor's menu (`MenuId.EditorContext`) for a right click at `position` in the
    /// editor of document `id`. The editor has taken the focus and moved its cursor; its
    /// group becomes the active one.
    pub(crate) fn show_editor_context_menu(
        &mut self,
        id: crate::documents::DocId,
        from: gpui::EntityId,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The group of the view that was clicked, not the first that shows the document.
        if let Some(group) = self
            .doc(id)
            .and_then(|d| d.group_of_view(from))
            .and_then(|g| self.groups.index_of_group(g))
        {
            self.groups.focus_group(group);
        }
        let mut keys = ContextKeys::new();
        // The clicked view's own keys, from the focus the click gave it: the click that
        // activates the window comes before gpui marks it active, and `context_in` sees no
        // focused editor then (F4-m1).
        if let Some(view) = self
            .doc(id)
            .and_then(|d| d.views().map(|(_, v)| v).find(|v| v.entity_id() == from))
        {
            view.read(cx)
                .write_context_after_click(window, cx, &mut keys);
        }
        keys.set_bool("editorSimpleInput", false);
        if let Some(doc) = self.doc(id)
            && let Some(path) = &doc.path
        {
            write_resource(
                path,
                Some(doc.cursor_view().read(cx).editor()),
                &mut keys,
                cx,
            );
        }
        // The anchor VS Code gives a mouse event: a 2x2 box at the click.
        let anchor = pointer_anchor(position);
        self.show_context_menu(
            MenuRequest {
                menu: EDITOR_CONTEXT,
                keys,
                args: Args::none(),
                anchor,
                restore: Restore::ActiveEditor,
                label_arg: None,
                target: MenuTarget::Doc(id),
            },
            window,
            cx,
        );
    }

    /// The tab menu (`MenuId.EditorTitleContext`) for a right click at `position` on tab `tab`
    /// of group `group`. As in VS Code the tab is not activated: the menu acts on it
    /// (`getActionsContext: { groupId, editorIndex }`) and its context keys describe it.
    #[doc(hidden)]
    pub fn show_tab_context_menu(
        &mut self,
        group: usize,
        tab: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.groups.groups().get(group) else {
            return;
        };
        let Some(t) = g.tabs().get(tab) else { return };
        let Some(doc) = self.doc(t.doc) else { return };
        let (id, preview, count) = (doc.id, t.preview, g.tabs().len());
        let sticky = g.is_sticky(tab);
        let mut keys = ContextKeys::new();
        // The tab strip is not the editor: its labels show the bindings that hold outside it
        // (`alt+cmd+c`, not the editor's `cmd+k alt+cmd+c`).
        for key in ["editorFocus", "editorTextFocus", "textInputFocus"] {
            keys.set_bool(key, false);
        }
        keys.set_bool("activeEditorCannotClose", false);
        keys.set("groupEditorsCount", count as f64);
        keys.set_bool("editorTabsVisible", true);
        keys.set_bool("activeEditorIsLastInGroup", tab + 1 == count);
        keys.set_bool("multipleEditorsSelectedInGroup", false);
        keys.set_bool("activeEditorIsDirty", doc.is_dirty(cx));
        keys.set_bool("isFileSystemResource", doc.path.is_some());
        keys.set_bool(
            "config.workbench.editor.enablePreview",
            self.settings.settings().workbench.enable_preview,
        );
        keys.set_bool("activeEditorIsNotPreview", !preview);
        keys.set_bool("activeEditorIsPinned", sticky);
        keys.set_bool("splitEditorsVertically", false);
        self.show_context_menu(
            MenuRequest {
                menu: EDITOR_TITLE_CONTEXT,
                keys,
                args: crate::groups::target_args(group, id),
                anchor: pointer_anchor(position),
                restore: Restore::ActiveEditor,
                label_arg: None,
                target: MenuTarget::Doc(id),
            },
            window,
            cx,
        );
    }

    /// The Open Editors menu (`MenuId.OpenEditorsContext`) for a right click at `position` on
    /// row `ix`. It acts on that editor (`{ group, doc }`) without activating it; on a group
    /// row it acts on that group.
    pub(crate) fn show_open_editors_context_menu(
        &mut self,
        ix: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::open_editors::{Row, rows_in};
        let order = self.open_editors_sort_order();
        let Some(row) = rows_in(self, order, ix..ix + 1, cx).pop() else {
            return;
        };
        self.open_editors.cursor = Some(ix);
        let mut keys = ContextKeys::new();
        for key in ["editorFocus", "editorTextFocus", "textInputFocus"] {
            keys.set_bool(key, false);
        }
        keys.set_bool("listFocus", true);
        keys.set_bool("openEditorsFocus", true);
        keys.set_bool(
            "dirtyWorkingCopies",
            self.documents.iter().any(|d| d.is_dirty(cx)),
        );
        let settings = self.settings.settings();
        keys.set_bool(
            "autoSaveAfterShortDelayContext",
            settings.files.auto_save == nv_settings::AutoSave::AfterDelay
                && settings.files.auto_save_delay <= 1000,
        );
        let (group, doc, args) = match row {
            Row::Group { group, .. } => {
                keys.set_bool("groupFocusedInOpenEditors", true);
                let gi = self.groups.index_of_group(group).unwrap_or_default();
                let doc = self.groups.groups().get(gi).and_then(|g| g.active_doc());
                let args = match doc {
                    Some(doc) => crate::groups::target_args(gi, doc),
                    None => Args(serde_json::Value::Null),
                };
                (gi, None, args)
            }
            Row::Editor {
                group, doc, dirty, ..
            } => {
                let gi = self.groups.index_of_group(group).unwrap_or_default();
                let d = self.doc(doc);
                keys.set_bool("groupFocusedInOpenEditors", false);
                keys.set_bool("dirtyEditorFocusedInOpenEditors", dirty);
                keys.set_bool(
                    "readonlyEditorFocusedInOpenEditors",
                    d.is_some_and(|d| d.meta.read_only),
                );
                keys.set_bool("isFileSystemResource", d.is_some_and(|d| d.path.is_some()));
                keys.set(
                    "resourceScheme",
                    if d.is_some_and(|d| d.path.is_some()) {
                        "file"
                    } else {
                        "untitled"
                    },
                );
                (gi, Some(doc), crate::groups::target_args(gi, doc))
            }
        };
        let _ = group;
        self.show_context_menu(
            MenuRequest {
                menu: OPEN_EDITORS_CONTEXT,
                keys,
                args,
                anchor: pointer_anchor(position),
                restore: Restore::Previous,
                label_arg: None,
                target: match doc {
                    Some(doc) => MenuTarget::Doc(doc),
                    None => MenuTarget::Global,
                },
            },
            window,
            cx,
        );
    }

    /// The Explorer's menu (`MenuId.ExplorerContext`) for a right click at `position` on the
    /// row of `row`, or on the empty area (`None`, where it acts on the folder itself: the
    /// root). As in VS Code the tree takes the focus and the row is selected first; the
    /// focus returns to the tree when the menu goes away.
    pub(crate) fn show_explorer_context_menu(
        &mut self,
        row: Option<std::path::PathBuf>,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.explorer_focus, cx);
        let Some(explorer) = &mut self.explorer else {
            return;
        };
        let (path, is_dir, is_root) = match row {
            Some(path) => {
                explorer.tree.select(&path);
                let is_dir = explorer.tree.kind(&path) == Some(nv_workspace::EntryKind::Dir);
                (path, is_dir, false)
            }
            // The empty area is the folder itself; the selection stays, as in VS Code.
            None => (explorer.tree.root().to_path_buf(), true, true),
        };
        let mut keys = ContextKeys::new();
        for key in ["editorFocus", "editorTextFocus", "textInputFocus"] {
            keys.set_bool(key, false);
        }
        for key in [
            "listFocus",
            "filesExplorerFocus",
            "explorerViewletFocus",
            "foldersViewVisible",
            "isFileSystemResource",
            "explorerResourceMoveableToTrash",
        ] {
            keys.set_bool(key, true);
        }
        keys.set_bool("listHasSelectionOrFocus", !is_root);
        keys.set_bool("explorerResourceIsFolder", is_dir);
        keys.set_bool("explorerResourceIsRoot", is_root);
        keys.set_bool(
            "explorerResourceReadonly",
            crate::explorer::is_read_only(&path),
        );
        if !is_dir {
            write_resource(&path, None, &mut keys, cx);
        }
        self.show_context_menu(
            MenuRequest {
                menu: EXPLORER_CONTEXT,
                keys,
                // A path that is not UTF-8 is sent lossily rather than not at all.
                args: Args(serde_json::json!({ "path": path.to_string_lossy() })),
                anchor: pointer_anchor(position),
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Path(path),
            },
            window,
            cx,
        );
    }

    /// A text input's menu is open: the input's host keeps what it shows although the focus
    /// has moved to the menu (it comes back when the menu closes).
    pub(crate) fn input_menu_open(&self) -> bool {
        self.context_menu
            .as_ref()
            .is_some_and(|m| m.input.is_some())
    }

    /// Gives the open menu the focus if something else has it, so a key never lands in what
    /// is under the menu.
    pub(crate) fn refocus_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.context_menu {
            let focus = open.menu.focus_handle(cx);
            if !focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
        }
    }

    /// Ask for a menu that has no rows (as a shortcut-opened menu can). For tests.
    #[doc(hidden)]
    pub fn show_empty_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_context_menu(
            MenuRequest {
                menu: MenuId("Nothing"),
                keys: ContextKeys::new(),
                args: Args::none(),
                anchor: pointer_anchor(gpui::point(gpui::px(0.), gpui::px(0.))),
                restore: Restore::Previous,
                label_arg: None,
                target: MenuTarget::Panel,
            },
            window,
            cx,
        );
    }

    /// Whether the open menu holds the focus.
    #[doc(hidden)]
    pub fn context_menu_focused(&self, window: &Window, cx: &App) -> bool {
        self.context_menu
            .as_ref()
            .is_some_and(|m| m.menu.focus_handle(cx).contains_focused(window, cx))
    }

    /// Whether a press taken by a closed menu waits to be replayed on what is under it.
    #[doc(hidden)]
    pub fn replay_pending(&self) -> bool {
        self.replay_press.is_some()
    }

    /// Queue `press` as a menu's outside press would. For tests.
    #[doc(hidden)]
    pub fn queue_replay_press(&mut self, press: gpui::MouseDownEvent) {
        self.replay_press = Some(press);
    }

    /// Where the panels of the open context menu are.
    pub(crate) fn context_menu_bounds(
        &self,
        window: &Window,
        cx: &App,
    ) -> Vec<gpui::Bounds<gpui::Pixels>> {
        let menu = self.context_menu.as_ref().map(|m| m.menu.read(cx));
        let rects = menu.map(|m| m.panel_rects(window)).unwrap_or_default();
        rects
            .iter()
            .map(|r| gpui::Bounds {
                origin: gpui::point(gpui::px(r.x), gpui::px(r.y)),
                size: gpui::size(gpui::px(r.w), gpui::px(r.h)),
            })
            .collect()
    }

    /// Whether a context menu is open.
    pub fn context_menu_open(&self) -> bool {
        self.context_menu.is_some()
    }

    /// The open context menu's entries. For tests.
    #[doc(hidden)]
    pub fn context_menu_entries(&self, cx: &App) -> Option<Vec<Entry>> {
        self.context_menu
            .as_ref()
            .map(|m| m.menu.read(cx).entries().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_sort_like_vs_codes_locale_compare() {
        let mut groups = vec![
            "z_commands",
            "9_cutcopypaste",
            "navigation",
            "1_modification",
            "11_share",
            "1_close_save",
            "1_close",
            "2_files",
            "1_cutcopypaste",
        ];
        groups.sort_by(|a, b| group_cmp(a, b));
        assert_eq!(
            groups,
            vec![
                "navigation",
                "1_close",
                "1_close_save",
                "1_cutcopypaste",
                "1_modification",
                "11_share",
                "2_files",
                "9_cutcopypaste",
                "z_commands",
            ]
        );
    }

    #[test]
    fn every_clause_parses_and_reads_known_keys() {
        let known: Vec<&str> = crate::CONTEXT_KEYS
            .iter()
            .chain(MENU_CONTEXT_KEYS)
            .copied()
            .collect();
        for item in MENU_ITEMS {
            for clause in [item.when, item.precondition] {
                if clause.is_empty() {
                    continue;
                }
                let expr = WhenExpr::parse(clause)
                    .unwrap_or_else(|e| panic!("{} `{clause}`: {e}", item.title));
                for key in expr.keys() {
                    assert!(
                        known.contains(&key),
                        "{} reads the unknown context key {key}",
                        item.title
                    );
                }
            }
        }
    }
}
