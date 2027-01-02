//! App shell: globals, keystroke interception, command dispatch, Workbench layout.
pub mod activity_bar;
mod aux_maximize;
pub mod branch_picker;
pub mod breadcrumb_picker;
pub mod breadcrumbs;
pub mod centered_layout;
pub mod chat;
pub mod chat_attach;
pub mod code_actions;
pub mod code_lens;
pub mod commands;
pub mod compare;
mod completion;
pub mod context_menus;
mod decorations;
pub mod definition;
pub mod dialog;
pub mod diff_editor;
mod display_events;
pub mod document_links;
pub mod documents;
pub mod editor_commands;
pub mod editor_layout;
pub mod editor_picker;
pub mod explorer;
pub mod explorer_clipboard;
pub mod explorer_ops;
mod extension_commands;
mod extension_data;
pub mod extension_page;
mod extension_points;
mod extension_trees;
pub mod extensions;
pub mod extensions_view;
mod exthost;
pub mod exthost_accounts;
mod exthost_decorations;
mod exthost_documents;
mod exthost_languages;
pub mod exthost_pages;
mod exthost_providers;
mod exthost_quick;
mod exthost_requests;
mod exthost_screen;
mod exthost_terminals;
pub mod file_icons;
pub mod focus_parts;
pub mod focus_views;
pub mod folder;
pub mod folding_provider;
pub mod format;
pub mod format_on_type;
pub mod git_ai;
pub mod git_annotate;
pub mod git_autofetch;
pub mod git_blame;
pub mod git_clone;
pub mod git_history;
pub mod git_hunks;
mod git_palette;
pub mod git_photos;
pub mod git_remote;
mod git_settings;
pub mod git_steps;
pub mod git_tab;
pub mod git_timeline;
pub mod globals;
pub mod grid_view;
pub mod groups;
pub mod hot_exit;
pub mod hover;
pub mod icon_theme_picker;
pub mod inlay_hints;
pub mod inline_review;
pub mod instance;
pub mod keybindings_commands;
pub mod keybindings_editor;
pub mod keyboard;
pub mod keys;
pub mod labels;
pub mod large_file;
pub mod large_file_confirmation;
pub mod layout;
pub mod lists;
pub mod lsp;
mod lsp_files;
pub mod lsp_providers;
pub mod markdown_preview;
pub mod markdown_view;
pub mod marker_widget;
pub mod menu_table;
pub mod menus;
pub mod minimap_menu;
pub mod navigation;
pub mod notifications;
pub mod open_editors;
pub mod open_paths;
pub mod outline_view;
pub mod output_view;
pub mod overflow_menus;
pub mod palette_commands;
pub mod panel;
pub mod panes;
pub mod parameter_hints;
pub mod part_position;
pub mod part_sizes;
pub mod parts;
pub mod path_commands;
pub mod peek;
pub mod pickers;
pub mod problems;
pub mod problems_filter;
pub mod quick_diff;
pub mod quick_input;
pub mod quick_open;
pub mod references_view;
pub mod rename;
pub mod reopen;
pub mod sashes;
pub mod save_actions;
pub mod save_errors;
pub mod scm;
pub mod scm_input;
pub mod scm_ops;
pub mod scm_sync;
pub mod scm_view;
pub mod search_view;
pub mod semantic_tokens;
pub mod session;
pub mod settings;
pub mod settings_commands;
pub mod settings_editor;
pub mod shell_command;
pub mod smart_select;
pub mod snippets;
pub mod statusbar;
pub mod suggest;
pub mod suggest_accept;
pub mod suggest_details;
pub mod tab_decorations;
pub mod tab_modes;
pub mod terminal_actions;
pub mod terminal_find;
pub mod terminal_panel;
pub mod theme_ext;
pub mod theme_gallery;
pub mod theme_picker;
pub mod theming;
pub mod timeline_view;
pub mod trust;
pub mod trust_editor;
mod trust_lifecycle;
pub mod user;
pub mod watermark;
pub mod welcome;
pub mod window;
pub mod word_highlights;
pub mod workbench;
pub mod workspace_edit;
pub mod workspace_symbols;
pub mod zen;

pub use folder::load_storage;
pub use globals::{
    AppHandler, Commands, ContextKeysGlobal, KeymapGlobal, ThemeExt, ThemeGlobal, dispatch_command,
};
pub use settings::{load_user_settings, reload_user_settings};
pub use user::{
    load_user_keybindings, simulate_keybindings_file_change, user_keybindings_file,
    user_keybindings_path,
};
pub use workbench::Workbench;

use gpui::App;
use nv_command::Registry;
use nv_keymap::{ContextKeys, Keymap, Layer};
use nv_theme::Theme;
use std::sync::Arc;

/// Every context key the app sets: the application's (`init`), the window's (`inQuickOpen`),
/// the chat view's (`AgentPanel::write_context`) and the focused editor's
/// (`EditorView::write_context`). The keymap coverage test checks
/// this list against the keys actually set, and classifies the default keymap's `when` keys
/// by it.
pub const CONTEXT_KEYS: [&str; 239] = [
    "inZenMode",
    "isCenteredLayout",
    "isFullscreen",
    "sideBarFocus",
    "auxiliaryBarFocus",
    "auxiliaryBarMaximized",
    "openEditorsVisible",
    "openEditorsFocus",
    "workbench.explorer.openEditorsView.active",
    "notificationCenterVisible",
    "notificationToastsVisible",
    "notificationFocus",
    "panelPosition",
    "panelAlignment",
    "sideBarVisible",
    "auxiliaryBarVisible",
    "panelVisible",
    "statusBarVisible",
    "isMac",
    "isMacNative",
    "openFolderWorkspaceSupport",
    "emptyWorkspaceSupport",
    "inEditorsPicker",
    "inQuickOpen",
    "editorIsOpen",
    "workbenchState",
    "workspaceFolderCount",
    "activeEditorGroupEmpty",
    "multipleEditorGroups",
    "editorPartMultipleEditorGroups",
    "editorPartMaximizedEditorGroup",
    "activeEditorIsPinned",
    "editorTextFocus",
    "editorFocus",
    "textInputFocus",
    "editorHasSelection",
    "editorHasMultipleSelections",
    "editorLangId",
    "resourceLangId",
    "activeCustomEditorId",
    "editorReadonly",
    "editorColumnSelection",
    "selectionAnchorSet",
    "foldingEnabled",
    "editorWordWrap",
    "canToggleWordWrap",
    "isWordWrapMinified",
    "isDominatedByLongLines",
    "findWidgetVisible",
    "findInputFocussed",
    "replaceInputFocussed",
    "stickyScrollFocused",
    "stickyScrollVisible",
    "listFocus",
    "listHasSelectionOrFocus",
    "filesExplorerFocus",
    "explorerViewletFocus",
    "foldersViewVisible",
    "explorerResourceIsFolder",
    "explorerResourceIsRoot",
    "treeElementCanCollapse",
    "treeElementCanExpand",
    "treeElementHasParent",
    "treeElementHasChild",
    "viewContainer.workbench.view.explorer.enabled",
    "canNavigateBack",
    "canNavigateForward",
    "canNavigateBackInNavigationLocations",
    "canNavigateForwardInNavigationLocations",
    "canNavigateToLastNavigationLocation",
    "canNavigateBackInEditLocations",
    "canNavigateForwardInEditLocations",
    "canNavigateToLastEditLocation",
    "canReopenClosedEditor",
    "viewContainer.workbench.view.debug.enabled",
    "viewContainer.workbench.view.extensions.enabled",
    "hasGallery",
    "hasLocalServer",
    "explorerResourceReadonly",
    "explorerResourceMoveableToTrash",
    "searchViewletVisible",
    "searchViewletFocus",
    "replaceActive",
    "hasSearchResult",
    "viewHasSearchPattern",
    "viewHasReplacePattern",
    "viewHasFilePattern",
    "viewHasSomeCollapsibleResult",
    "workbench.view.search.active",
    "inSearchEditor",
    "resourceScheme",
    "resourceFilename",
    "resourceExtname",
    "resourcePath",
    "resourceDirname",
    "isInDiffRightEditor",
    "operationInProgress",
    "resourceSelectedForCompare",
    "activeEditor",
    "fileMatchFocus",
    "matchFocus",
    "fileMatchOrMatchFocus",
    "fileMatchOrFolderMatchFocus",
    "fileMatchOrFolderMatchWithResourceFocus",
    "isEditableItem",
    "fileCopied",
    "explorerResourceCut",
    "workbench.panel.markers.view.active",
    "problemsViewMode",
    "problemsVisibility",
    "problemFocus",
    "problemsFilterFocus",
    "relatedInformationFocus",
    "problems.filter.errors",
    "problems.filter.warnings",
    "problems.filter.info",
    "problems.filter.activeFile",
    "problems.filter.excludedFiles",
    "focusedView",
    "view.workbench.panel.markers.view.visible",
    "workbench.panel.output.active",
    "workbench.panel.repl.view.active",
    "terminal.active",
    "panelFocus",
    "config.breadcrumbs.enabled",
    "config.git.enabled",
    "config.git.allowForcePush",
    "git.missing",
    "gitOpenRepositoryCount",
    "scmProvider",
    "gitState",
    "gitMergeInProgress",
    "gitRebaseInProgress",
    "gitCherryPickInProgress",
    "gitVersion2.35",
    "outputFilterFocus",
    "outputView.scrollLock",
    "activeOutputChannel",
    "activeLogOutput.isLog",
    "output.filter.trace",
    "output.filter.debug",
    "output.filter.info",
    "output.filter.warning",
    "output.filter.error",
    "chatIsEnabled",
    "chatLocation",
    "inChat",
    "inChatInput",
    "chatInputHasText",
    "chatInputHasSendableContent",
    "chatSessionOptionsValid",
    "chatSessionRequestInProgress",
    "chatSessionHasActiveRequest",
    "chatHasToolConfirmation",
    "chatHasFileAttachments",
    "hasUndecidedChatEditingResource",
    "chatEdits.hasEditorModifications",
    "chatEdits.cursorInChangeRange",
    "chatEdits.isCurrentlyBeingModified",
    "chatEdits.isRequestInProgress",
    "terminalProcessSupported",
    "terminalHasBeenCreated",
    "terminalIsOpen",
    "terminalFocus",
    "terminalFocusInAny",
    "terminalTabsFocus",
    "terminalTabsSingularSelection",
    "terminalFindVisible",
    "terminalFindFocused",
    "terminalFindInputFocused",
    "terminalTextSelected",
    "terminalTextSelectedInFocused",
    "terminalAltBufferActive",
    "terminalSplitPaneActive",
    "workbench.scm.active",
    "scmRepository",
    "scmInputIsInFirstPosition",
    "scmInputIsInLastPosition",
    "scmInputHasValidationMessage",
    "textCompareEditorVisible",
    "textCompareEditorActive",
    "isInDiffEditor",
    "editorHasCodeActionsProvider",
    "editorHasCodeLensProvider",
    "editorHasCompletionItemProvider",
    "editorHasDeclarationProvider",
    "editorHasDefinitionProvider",
    "editorHasDocumentFormattingProvider",
    "editorHasDocumentSelectionFormattingProvider",
    "editorHasMultipleDocumentFormattingProvider",
    "editorHasImplementationProvider",
    "editorHasInlayHintsProvider",
    "editorHasReferenceProvider",
    "editorHasRenameProvider",
    // A rename waits for its server in the focused editor (`editor.cancelOperation`).
    "cancellableOperation",
    "editorHasSignatureHelpProvider",
    "editorHasTypeDefinitionProvider",
    "markersNavigationVisible",
    "messageVisible",
    "referenceSearchVisible",
    "reference-list.isActive",
    "reference-list.hasResult",
    "references-view.canNavigate",
    "inSnippetMode",
    "inSnippetChoice",
    "hasNextTabstop",
    "hasPrevTabstop",
    "suggestWidgetVisible",
    "suggestWidgetDetailsVisible",
    "suggestWidgetMultipleSuggestions",
    "suggestWidgetHasFocusedSuggestion",
    "suggestionMakesTextEdit",
    "acceptSuggestionOnEnter",
    "parameterHintsVisible",
    "parameterHintsMultipleSignatures",
    "codeActionMenuVisible",
    "hasWordHighlights",
    "isWorkspaceTrustEnabled",
    "isWorkspaceTrusted",
    "inKeybindings",
    "inKeybindingsSearch",
    "keybindingFocus",
    "whenFocus",
    "keybindingsSearchHasValue",
    "inSettingsEditor",
    "inSettingsSearch",
    "inSettingsJSONEditor",
    "settingRowFocus",
    "settingsTocRowFocus",
    "settingFirstRowFocus",
    "outlineFollowsCursor",
    "outlineFiltersOnType",
    "outlineSortMode",
    "outlineAllCollapsed",
    "outlineFocused",
    "timelineFollowActiveEditor",
    "timelineFocused",
    "timelineHasProvider",
    "git.timeline.selectedForCompare",
];

pub fn init(cx: &mut App) {
    cx.set_global(ThemeGlobal(Arc::new(Theme::dark_2026())));
    if let Err(err) = nv_icons::register(cx) {
        tracing::warn!(%err, "codicon font not registered");
    }
    if let Err(err) = cx
        .text_system()
        .add_fonts(vec![std::borrow::Cow::Borrowed(nv_icon_theme::SETI_FONT)])
    {
        tracing::warn!(%err, "seti file icon font not registered");
    }
    settings::warm_font_names(cx);
    // A text input's right click shows the menu in the window of that input.
    cx.set_global(nv_widgets::TextInputMenuHook(std::rc::Rc::new(
        |input, at, window, cx| {
            // After the input's own handler, which holds the input while it runs.
            window.defer(cx, move |window, cx| {
                if let Some(Some(wb)) = window.root::<Workbench>() {
                    wb.update(cx, |wb, cx| wb.show_text_input_menu(input, at, window, cx));
                }
            });
        },
    )));

    let mut ctx = ContextKeys::new();
    ctx.set_bool("isMac", true);
    // Native macOS build with folder support: cmd+o resolves to `openFileFolder`.
    ctx.set_bool("isMacNative", true);
    ctx.set_bool("openFolderWorkspaceSupport", true);
    // A window can be empty (no folder): Close Folder is available.
    ctx.set_bool("emptyWorkspaceSupport", true);
    cx.set_global(ContextKeysGlobal(ctx));

    let mut reg: Registry<AppHandler> = Registry::new();
    commands::register_workbench_commands(&mut reg);
    editor_commands::register_editor_commands(&mut reg);
    chat::register_chat_commands(&mut reg);
    chat_attach::register_attach_commands(&mut reg);
    inline_review::register(&mut reg);
    shell_command::register(&mut reg);
    let mut keymap = Keymap::new();
    let report = keymap.load_layer(Layer::Default, Keymap::default_macos_json(), &|id| {
        reg.contains(id)
    });
    tracing::info!(?report, registered = reg.len(), "default keymap loaded");
    cx.set_global(Commands(reg));
    cx.set_global(KeymapGlobal {
        keymap,
        pending: Vec::new(),
        pending_since: None,
    });

    cx.set_global(keyboard::KeyboardLayoutGlobal(
        nv_keymap::KeyboardLayout::us(),
    ));
    cx.set_global(snippets::SnippetStore::default());
    cx.intercept_keystrokes(keys::handle_keystroke).detach();

    menus::install(cx);
}
