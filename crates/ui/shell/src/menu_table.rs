//! The data of the native menu bar: every menu of VS Code 1.140.0's macOS menu bar, from
//! the `MenubarMainMenu` registrations (`MenubarFileMenu` ... `MenubarSwitchGroupMenu`) and
//! the main process' application and Window menus. Titles are the `mnemonicTitle` without
//! the `&&`; the order is VS Code's (its groups `1_new`, `2_open`, ... become separators).
//! An item whose command is not registered is shown disabled (see `menus`), so the bar keeps
//! VS Code's shape; `tests/fixtures/menu-pending.txt` pins which ones those are.
use crate::menus::AppMenuAction;

/// The macOS Window menu's items (`Menubar.setMacWindowMenu`: role `window`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = notvscode, no_json)]
pub enum WindowItem {
    Minimize,
    Zoom,
    BringAllToFront,
}

impl WindowItem {
    pub fn title(self) -> &'static str {
        match self {
            WindowItem::Minimize => "Minimize",
            WindowItem::Zoom => "Zoom",
            WindowItem::BringAllToFront => "Bring All to Front",
        }
    }

    /// The key equivalent the menu shows (macOS: Cmd+M minimizes).
    pub fn keys(self) -> Option<&'static str> {
        match self {
            WindowItem::Minimize => Some("cmd-m"),
            WindowItem::Zoom | WindowItem::BringAllToFront => None,
        }
    }
}

/// One menu entry.
pub enum Item {
    /// Runs the command `id`. Checked while the context-key expression `toggled` holds;
    /// disabled while `enabled_when` does not (and always when `id` is not registered);
    /// absent from the menu while `shown_when` does not hold.
    Command {
        title: &'static str,
        id: &'static str,
        toggled: Option<&'static str>,
        enabled_when: Option<&'static str>,
        shown_when: Option<&'static str>,
    },
    /// A standard application item (`NSApplication` hide and unhide).
    App {
        title: &'static str,
        action: AppMenuAction,
        keys: Option<&'static str>,
    },
    Window(WindowItem),
    /// The macOS Services menu.
    Services,
    Separator,
    /// Absent while `shown_when` does not hold, and while none of its items is shown.
    Submenu {
        title: &'static str,
        items: &'static [Item],
        shown_when: Option<&'static str>,
    },
}

const fn c(title: &'static str, id: &'static str) -> Item {
    Item::Command {
        title,
        id,
        toggled: None,
        enabled_when: None,
        shown_when: None,
    }
}

/// A command with a check, shown while `toggled` holds.
const fn t(title: &'static str, id: &'static str, toggled: &'static str) -> Item {
    Item::Command {
        title,
        id,
        toggled: Some(toggled),
        enabled_when: None,
        shown_when: None,
    }
}

/// A command that is enabled only while `enabled_when` holds.
const fn e(title: &'static str, id: &'static str, enabled_when: &'static str) -> Item {
    Item::Command {
        title,
        id,
        toggled: None,
        enabled_when: Some(enabled_when),
        shown_when: None,
    }
}

/// A command with a check, shown only while `shown_when` holds.
const fn s_t(
    title: &'static str,
    id: &'static str,
    toggled: &'static str,
    shown_when: &'static str,
) -> Item {
    Item::Command {
        title,
        id,
        toggled: Some(toggled),
        enabled_when: None,
        shown_when: Some(shown_when),
    }
}

/// A command shown only while `shown_when` holds.
const fn v(title: &'static str, id: &'static str, shown_when: &'static str) -> Item {
    Item::Command {
        title,
        id,
        toggled: None,
        enabled_when: None,
        shown_when: Some(shown_when),
    }
}

const fn sub(title: &'static str, items: &'static [Item]) -> Item {
    Item::Submenu {
        title,
        items,
        shown_when: None,
    }
}

/// A submenu shown only while `shown_when` holds.
const fn sub_v(title: &'static str, shown_when: &'static str, items: &'static [Item]) -> Item {
    Item::Submenu {
        title,
        items,
        shown_when: Some(shown_when),
    }
}

const SEP: Item = Item::Separator;

const fn app(title: &'static str, action: AppMenuAction, keys: Option<&'static str>) -> Item {
    Item::App {
        title,
        action,
        keys,
    }
}

/// The product's application menu: `{productName}` in the bar.
pub const APPLICATION: &[Item] = &[
    c("About notvscode", "workbench.action.showAboutDialog"),
    c("Check for Updates...", "update.checkForUpdate"),
    SEP,
    sub(
        "Preferences",
        &[
            c("Settings", "workbench.action.openSettings"),
            c(
                "Keyboard Shortcuts",
                "workbench.action.openGlobalKeybindings",
            ),
            c("Snippets", "workbench.action.openSnippets"),
            sub(
                "Themes",
                &[c("Color Theme", "workbench.action.selectTheme")],
            ),
        ],
    ),
    SEP,
    Item::Services,
    SEP,
    app("Hide notvscode", AppMenuAction::Hide, Some("cmd-h")),
    app("Hide Others", AppMenuAction::HideOthers, Some("alt-cmd-h")),
    app("Show All", AppMenuAction::ShowAll, None),
    SEP,
    c("Quit notvscode", "workbench.action.quit"),
];

const FILE: &[Item] = &[
    c("New Text File", "workbench.action.files.newUntitledFile"),
    c("New File...", "welcome.showNewFileEntries"),
    c("New Window", "workbench.action.newWindow"),
    SEP,
    c("Open...", "workbench.action.files.openFileFolder"),
    c("Open Folder...", "workbench.action.files.openFolder"),
    sub(
        "Open Recent",
        &[
            e(
                "Reopen Closed Editor",
                "workbench.action.reopenClosedEditor",
                "canReopenClosedEditor",
            ),
            SEP,
            c("Quick Open Recent...", "workbench.action.openRecent"),
            SEP,
            c(
                "Clear Recently Opened...",
                "workbench.action.clearRecentFiles",
            ),
        ],
    ),
    SEP,
    c("Save", "workbench.action.files.save"),
    c("Save As...", "workbench.action.files.saveAs"),
    c("Save All", "workbench.action.files.saveAll"),
    SEP,
    t(
        "Auto Save",
        "workbench.action.toggleAutoSave",
        "config.files.autoSave != off",
    ),
    SEP,
    c("Revert File", "workbench.action.files.revert"),
    c("Close Editor", "workbench.action.closeActiveEditor"),
    c("Close Folder", "workbench.action.closeFolder"),
    c("Close Window", "workbench.action.closeWindow"),
];

const EDIT: &[Item] = &[
    c("Undo", "undo"),
    c("Redo", "redo"),
    SEP,
    c("Cut", "editor.action.clipboardCutAction"),
    c("Copy", "editor.action.clipboardCopyAction"),
    c("Paste", "editor.action.clipboardPasteAction"),
    SEP,
    c("Find", "actions.find"),
    c("Replace", "editor.action.startFindReplaceAction"),
    SEP,
    c("Find in Files", "workbench.action.findInFiles"),
    c("Replace in Files", "workbench.action.replaceInFiles"),
    SEP,
    c("Toggle Line Comment", "editor.action.commentLine"),
    c("Toggle Block Comment", "editor.action.blockComment"),
    c(
        "Emmet: Expand Abbreviation",
        "editor.emmet.action.expandAbbreviation",
    ),
];

const SELECTION: &[Item] = &[
    c("Select All", "editor.action.selectAll"),
    c("Expand Selection", "editor.action.smartSelect.expand"),
    c("Shrink Selection", "editor.action.smartSelect.shrink"),
    SEP,
    c("Copy Line Up", "editor.action.copyLinesUpAction"),
    c("Copy Line Down", "editor.action.copyLinesDownAction"),
    c("Move Line Up", "editor.action.moveLinesUpAction"),
    c("Move Line Down", "editor.action.moveLinesDownAction"),
    c("Duplicate Selection", "editor.action.duplicateSelection"),
    SEP,
    c("Add Cursor Above", "editor.action.insertCursorAbove"),
    c("Add Cursor Below", "editor.action.insertCursorBelow"),
    c(
        "Add Cursors to Line Ends",
        "editor.action.insertCursorAtEndOfEachLineSelected",
    ),
    c(
        "Add Next Occurrence",
        "editor.action.addSelectionToNextFindMatch",
    ),
    c(
        "Add Previous Occurrence",
        "editor.action.addSelectionToPreviousFindMatch",
    ),
    c("Select All Occurrences", "editor.action.selectHighlights"),
    SEP,
    c(
        "Switch to Cmd+Click for Multi-Cursor",
        "workbench.action.toggleMultiCursorModifier",
    ),
    c(
        "Column Selection Mode",
        "editor.action.toggleColumnSelection",
    ),
];

const APPEARANCE: &[Item] = &[
    t(
        "Full Screen",
        "workbench.action.toggleFullScreen",
        "isFullscreen",
    ),
    t("Zen Mode", "workbench.action.toggleZenMode", "inZenMode"),
    t(
        "Centered Layout",
        "workbench.action.toggleCenteredLayout",
        "isCenteredLayout",
    ),
    SEP,
    t(
        "Primary Side Bar",
        "workbench.action.toggleSidebarVisibility",
        "sideBarVisible",
    ),
    t(
        "Secondary Side Bar",
        "workbench.action.toggleAuxiliaryBar",
        "auxiliaryBarVisible",
    ),
    t(
        "Status Bar",
        "workbench.action.toggleStatusbarVisibility",
        "statusBarVisible",
    ),
    t("Panel", "workbench.action.togglePanel", "panelVisible"),
    SEP,
    sub(
        "Activity Bar Position",
        &[
            t(
                "Default",
                "workbench.action.activityBarLocation.default",
                "config.workbench.activityBar.location == default",
            ),
            t(
                "Top",
                "workbench.action.activityBarLocation.top",
                "config.workbench.activityBar.location == top",
            ),
            t(
                "Bottom",
                "workbench.action.activityBarLocation.bottom",
                "config.workbench.activityBar.location == bottom",
            ),
            t(
                "Hidden",
                "workbench.action.activityBarLocation.hide",
                "config.workbench.activityBar.location == hidden",
            ),
        ],
    ),
    // Group 3_workbench_layout_move, order 2, after Activity Bar Position (equal order: `compareMenuItems` goes on to the title): one item that runs `toggleSidebarPosition`, its
    // title naming the side the bar moves to (by `config.workbench.sideBar.location`).
    v(
        "Move Primary Side Bar Right",
        "workbench.action.toggleSidebarPosition",
        "config.workbench.sideBar.location != right",
    ),
    v(
        "Move Primary Side Bar Left",
        "workbench.action.toggleSidebarPosition",
        "config.workbench.sideBar.location == right",
    ),
    sub(
        "Panel Position",
        &[
            t(
                "Top",
                "workbench.action.positionPanelTop",
                "panelPosition == top",
            ),
            t(
                "Left",
                "workbench.action.positionPanelLeft",
                "panelPosition == left",
            ),
            t(
                "Right",
                "workbench.action.positionPanelRight",
                "panelPosition == right",
            ),
            t(
                "Bottom",
                "workbench.action.positionPanelBottom",
                "panelPosition == bottom",
            ),
        ],
    ),
    sub(
        "Align Panel",
        &[
            t(
                "Center",
                "workbench.action.alignPanelCenter",
                "panelAlignment == center",
            ),
            t(
                "Justify",
                "workbench.action.alignPanelJustify",
                "panelAlignment == justify",
            ),
            t(
                "Left",
                "workbench.action.alignPanelLeft",
                "panelAlignment == left",
            ),
            t(
                "Right",
                "workbench.action.alignPanelRight",
                "panelAlignment == right",
            ),
        ],
    ),
    // Group 3_workbench_layout_move, order 10: the plain submenu `when: !inZenMode`, and in
    // Zen Mode the same rows run the zen* commands, toggled from `zenMode.showTabs`.
    sub_v(
        "Tab Bar",
        "!inZenMode",
        &[
            t(
                "Multiple Tabs",
                "workbench.action.showMultipleEditorTabs",
                "config.workbench.editor.showTabs == multiple",
            ),
            t(
                "Single Tab",
                "workbench.action.showEditorTab",
                "config.workbench.editor.showTabs == single",
            ),
            t(
                "Hidden",
                "workbench.action.hideEditorTabs",
                "config.workbench.editor.showTabs == none",
            ),
        ],
    ),
    sub_v(
        "Tab Bar",
        "inZenMode",
        &[
            t(
                "Multiple Tabs",
                "workbench.action.zenShowMultipleEditorTabs",
                "config.zenMode.showTabs == multiple",
            ),
            t(
                "Single Tab",
                "workbench.action.zenShowEditorTab",
                "config.zenMode.showTabs == single",
            ),
            t(
                "Hidden",
                "workbench.action.zenHideEditorTabs",
                "config.zenMode.showTabs == none",
            ),
        ],
    ),
    // Group 3_workbench_layout_move, order 11.
    sub(
        "Editor Actions Position",
        &[
            s_t(
                "Tab Bar",
                "workbench.action.editorActionsDefault",
                "config.workbench.editor.editorActionsLocation == default",
                "config.workbench.editor.showTabs != none",
            ),
            t(
                "Title Bar",
                "workbench.action.editorActionsTitleBar",
                "config.workbench.editor.editorActionsLocation == titleBar || (config.workbench.editor.showTabs == none && config.workbench.editor.editorActionsLocation == default)",
            ),
            t(
                "Hidden",
                "workbench.action.hideEditorActions",
                "config.workbench.editor.editorActionsLocation == hidden",
            ),
        ],
    ),
    SEP,
    // Group 4_editor: Minimap 1, Breadcrumbs 2, Sticky Scroll 3, Render Whitespace 4,
    // Render Control Characters 5.
    t(
        "Minimap",
        "editor.action.toggleMinimap",
        "config.editor.minimap.enabled",
    ),
    t(
        "Breadcrumbs",
        "breadcrumbs.toggle",
        "config.breadcrumbs.enabled",
    ),
    t(
        "Sticky Scroll",
        "editor.action.toggleStickyScroll",
        "config.editor.stickyScroll.enabled",
    ),
    sub("Render Whitespace", RENDER_WHITESPACE),
    t(
        "Render Control Characters",
        "editor.action.toggleRenderControlCharacter",
        "config.editor.renderControlCharacters",
    ),
    SEP,
    // Group 5_zoom.
    c("Zoom In", "workbench.action.zoomIn"),
    c("Zoom Out", "workbench.action.zoomOut"),
    c("Reset Zoom", "workbench.action.zoomReset"),
];

/// `EditorRenderWhitespaceSubmenu`, the Render Whitespace item of Appearance (group 4_editor,
/// order 4): group `1_config`, the five `editor.action.renderWhitespace.*` commands by their
/// short titles, the one in effect checked (`config.editor.renderWhitespace`).
const RENDER_WHITESPACE: &[Item] = &[
    t(
        "None",
        "editor.action.renderWhitespace.none",
        "config.editor.renderWhitespace == none",
    ),
    t(
        "Boundary",
        "editor.action.renderWhitespace.boundary",
        "config.editor.renderWhitespace == boundary",
    ),
    t(
        "Selection",
        "editor.action.renderWhitespace.selection",
        "config.editor.renderWhitespace == selection",
    ),
    t(
        "Trailing",
        "editor.action.renderWhitespace.trailing",
        "config.editor.renderWhitespace == trailing",
    ),
    t(
        "All",
        "editor.action.renderWhitespace.all",
        "config.editor.renderWhitespace == all",
    ),
];

/// `MenubarLayoutMenu` (View > Editor Layout): groups `1_split` (Split Up, Down, Left, Right),
/// `2_split_in_group` (Split in Group, Join in Group: each only while its `when` holds),
/// `3_new_window`, `4_layouts` (orders 1, 3 to 9: Single, Two Columns, Three Columns, Two
/// Rows, Three Rows, Grid (2x2), Two Rows Right, Two Columns Bottom) and `5_flip`.
const EDITOR_LAYOUT: &[Item] = &[
    c("Split Up", "workbench.action.splitEditorUp"),
    c("Split Down", "workbench.action.splitEditorDown"),
    c("Split Left", "workbench.action.splitEditorLeft"),
    c("Split Right", "workbench.action.splitEditorRight"),
    SEP,
    Item::Command {
        title: "Split in Group",
        id: "workbench.action.splitEditorInGroup",
        toggled: None,
        enabled_when: None,
        shown_when: Some("activeEditorCanSplitInGroup"),
    },
    Item::Command {
        title: "Join in Group",
        id: "workbench.action.joinEditorInGroup",
        toggled: None,
        enabled_when: None,
        shown_when: Some("sideBySideEditorActive"),
    },
    SEP,
    c(
        "Move Editor into New Window",
        "workbench.action.moveEditorToNewWindow",
    ),
    c(
        "Copy Editor into New Window",
        "workbench.action.copyEditorToNewWindow",
    ),
    SEP,
    c("Single", "workbench.action.editorLayoutSingle"),
    c("Two Columns", "workbench.action.editorLayoutTwoColumns"),
    c("Three Columns", "workbench.action.editorLayoutThreeColumns"),
    c("Two Rows", "workbench.action.editorLayoutTwoRows"),
    c("Three Rows", "workbench.action.editorLayoutThreeRows"),
    c("Grid (2x2)", "workbench.action.editorLayoutTwoByTwoGrid"),
    c(
        "Two Rows Right",
        "workbench.action.editorLayoutTwoRowsRight",
    ),
    c(
        "Two Columns Bottom",
        "workbench.action.editorLayoutTwoColumnsBottom",
    ),
    SEP,
    c("Flip Layout", "workbench.action.toggleEditorGroupLayout"),
];

const VIEW: &[Item] = &[
    c("Command Palette...", "workbench.action.showCommands"),
    c("Open View...", "workbench.action.openView"),
    SEP,
    sub("Appearance", APPEARANCE),
    sub("Editor Layout", EDITOR_LAYOUT),
    SEP,
    c("Explorer", "workbench.view.explorer"),
    c("Search", "workbench.view.search"),
    c("Source Control", "workbench.view.scm"),
    c("Run", "workbench.view.debug"),
    c("Extensions", "workbench.view.extensions"),
    SEP,
    c("Problems", "workbench.actions.view.problems"),
    c("Output", "workbench.action.output.toggleOutput"),
    c("Debug Console", "workbench.debug.action.toggleRepl"),
    c("Terminal", "workbench.action.terminal.toggleTerminal"),
    SEP,
    t(
        "Word Wrap",
        "editor.action.toggleWordWrap",
        "config.editor.wordWrap != off",
    ),
];

const SWITCH_EDITOR: &[Item] = &[
    c("Next Editor", "workbench.action.nextEditor"),
    c("Previous Editor", "workbench.action.previousEditor"),
    SEP,
    c(
        "Next Used Editor",
        "workbench.action.openNextRecentlyUsedEditor",
    ),
    c(
        "Previous Used Editor",
        "workbench.action.openPreviousRecentlyUsedEditor",
    ),
    SEP,
    c("Next Editor in Group", "workbench.action.nextEditorInGroup"),
    c(
        "Previous Editor in Group",
        "workbench.action.previousEditorInGroup",
    ),
    SEP,
    c(
        "Next Used Editor in Group",
        "workbench.action.openNextRecentlyUsedEditorInGroup",
    ),
    c(
        "Previous Used Editor in Group",
        "workbench.action.openPreviousRecentlyUsedEditorInGroup",
    ),
];

const SWITCH_GROUP: &[Item] = &[
    c("Group 1", "workbench.action.focusFirstEditorGroup"),
    c("Group 2", "workbench.action.focusSecondEditorGroup"),
    c("Group 3", "workbench.action.focusThirdEditorGroup"),
    c("Group 4", "workbench.action.focusFourthEditorGroup"),
    c("Group 5", "workbench.action.focusFifthEditorGroup"),
    SEP,
    c("Next Group", "workbench.action.focusNextGroup"),
    c("Previous Group", "workbench.action.focusPreviousGroup"),
    SEP,
    c("Group Left", "workbench.action.focusLeftGroup"),
    c("Group Right", "workbench.action.focusRightGroup"),
    c("Group Above", "workbench.action.focusAboveGroup"),
    c("Group Below", "workbench.action.focusBelowGroup"),
];

const GO: &[Item] = &[
    e("Back", "workbench.action.navigateBack", "canNavigateBack"),
    e(
        "Forward",
        "workbench.action.navigateForward",
        "canNavigateForward",
    ),
    e(
        "Last Edit Location",
        "workbench.action.navigateToLastEditLocation",
        "canNavigateToLastEditLocation",
    ),
    SEP,
    sub("Switch Editor", SWITCH_EDITOR),
    sub("Switch Group", SWITCH_GROUP),
    SEP,
    c("Go to File...", "workbench.action.quickOpen"),
    c(
        "Go to Symbol in Workspace...",
        "workbench.action.showAllSymbols",
    ),
    SEP,
    c("Go to Symbol in Editor...", "workbench.action.gotoSymbol"),
    c("Go to Definition", "editor.action.revealDefinition"),
    c("Go to Declaration", "editor.action.revealDeclaration"),
    c("Go to Type Definition", "editor.action.goToTypeDefinition"),
    c("Go to Implementations", "editor.action.goToImplementation"),
    c("Go to References", "editor.action.goToReferences"),
    SEP,
    c("Go to Line/Column...", "workbench.action.gotoLine"),
    c("Go to Bracket", "editor.action.jumpToBracket"),
    SEP,
    c("Next Problem", "editor.action.marker.nextInFiles"),
    c("Previous Problem", "editor.action.marker.prevInFiles"),
    SEP,
    c("Next Change", "workbench.action.editor.nextChange"),
    c("Previous Change", "workbench.action.editor.previousChange"),
];

const RUN: &[Item] = &[
    c("Start Debugging", "workbench.action.debug.start"),
    c("Run Without Debugging", "workbench.action.debug.run"),
    c("Stop Debugging", "workbench.action.debug.stop"),
    c("Restart Debugging", "workbench.action.debug.restart"),
    SEP,
    c("Open Configurations", "workbench.action.debug.configure"),
    SEP,
    c("Step Over", "workbench.action.debug.stepOver"),
    c("Step Into", "workbench.action.debug.stepInto"),
    c("Step Out", "workbench.action.debug.stepOut"),
    c("Continue", "workbench.action.debug.continue"),
    SEP,
    c("Toggle Breakpoint", "editor.debug.action.toggleBreakpoint"),
];

// Groups: 1_create (New Terminal 1, New Terminal Window 2, Split Terminal 2), 3_run (Run Task 1,
// Run Build Task 2, Run Active File 3, Run Selected Text 4: one group, no separators).
const TERMINAL: &[Item] = &[
    c("New Terminal", "workbench.action.terminal.new"),
    c(
        "New Terminal Window",
        "workbench.action.terminal.newInNewWindow",
    ),
    c("Split Terminal", "workbench.action.terminal.split"),
    SEP,
    c("Run Task...", "workbench.action.tasks.runTask"),
    c("Run Build Task...", "workbench.action.tasks.build"),
    c("Run Active File", "workbench.action.terminal.runActiveFile"),
    c(
        "Run Selected Text",
        "workbench.action.terminal.runSelectedText",
    ),
];

const WINDOW: &[Item] = &[
    Item::Window(WindowItem::Minimize),
    Item::Window(WindowItem::Zoom),
    SEP,
    c("Switch Window...", "workbench.action.quickSwitchWindow"),
    SEP,
    Item::Window(WindowItem::BringAllToFront),
];

/// Help, limited to what works offline: the items that open Microsoft's web pages
/// (Documentation, Release Notes, Tips and Tricks, Search Feature Requests, View License,
/// Newsletter) are not shown.
const HELP: &[Item] = &[
    c("Welcome", "workbench.action.openWalkthrough"),
    c("Show All Commands", "workbench.action.showCommands"),
    SEP,
    c(
        "Keyboard Shortcuts Reference",
        "workbench.action.keybindingsReference",
    ),
    SEP,
    c("Report Issue", "workbench.action.openIssueReporter"),
    SEP,
    c("Toggle Developer Tools", "workbench.action.toggleDevTools"),
];

/// The top-level menus in menu-bar order: the application menu first, Window before Help.
pub const MENUS: &[(&str, &[Item])] = &[
    ("notvscode", APPLICATION),
    ("File", FILE),
    ("Edit", EDIT),
    ("Selection", SELECTION),
    ("View", VIEW),
    ("Go", GO),
    ("Run", RUN),
    ("Terminal", TERMINAL),
    ("Window", WINDOW),
    ("Help", HELP),
];

fn collect(items: &'static [Item], out: &mut Vec<&'static str>) {
    for item in items {
        match item {
            Item::Command { id, .. } => out.push(id),
            Item::Submenu { items, .. } => collect(items, out),
            _ => {}
        }
    }
}

/// Every command id of the table, recursively, deduplicated and sorted.
pub fn all_command_ids() -> Vec<&'static str> {
    let mut ids = Vec::new();
    for (_, items) in MENUS {
        collect(items, &mut ids);
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}
