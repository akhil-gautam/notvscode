//! Every theme colour key the UI crates name exists in VS Code 1.139.1's colour registry. A
//! key the registry lacks resolves to nothing and draws in the magenta fallback.
use gpui::TestAppContext;
use nv_shell::Commands;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Dotted string literals in the UI sources that are neither colour keys, command ids nor
/// context keys: file names, setting ids, and VS Code command ids mapped to ours.
const NOT_COLOR_KEYS: &[&str] = &[
    // Extensions: a status bar item's command and id, a notification's button, a setting.
    "notvscode.extensions.statusItem",
    "status.progress",
    "extension.progress.cancel",
    "editor.defaultFormatter",
    "codicons.tsv",
    // The Git tab's pane id and the editor menu's Git submenu.
    "notvscode.git",
    "notvscode.git.editor",
    // Report files in the measuring mode's tests.
    "scroll.json",
    "typing.json",
    // Large-file confirmation placeholder (large_file_confirmation.rs): its setting key,
    // its two local Action ids (not registered commands) and the ErrorEditor pane id.
    "workbench.editorLargeFileConfirmation",
    "workbench.action.openLargeFile",
    "workbench.action.configureEditorLargeFileConfirmation",
    "workbench.editors.errorEditor",
    // The setting `notvscode://file/...` URLs ask by (open_paths.rs).
    "security.promptForLocalFileProtocolHandling",
    // The sysctl the crash report's header reads the macOS version from (app main.rs).
    "kern.osproductversion",
    // A command id in a unit test of the inlay hints (command_uri), not a colour.
    "x.run",
    // The Outline view (outline_view.rs, panes.rs): its settings and a focus command id.
    "outline.collapseItems",
    "outline.problems.enabled",
    "outline.problems.colors",
    "outline.problems.badges",
    "outline.icons",
    "workbench.explorer.fileView.focus",
    // Git blame (git_blame.rs): its status item id and the settings its toggles flip.
    "git.blame",
    "git.blame.statusBarItem.enabled",
    "git.blame.editorDecoration.enabled",
    // The Timeline view (timeline_view.rs, git_timeline.rs): its settings.
    "timeline.pageSize",
    "timeline.pageOnScroll",
    "git.timeline.showAuthor",
    "git.timeline.date",
    "git.timeline.showUncommitted",
    "git.timeline",
    // The Problems view (problems.rs, problems_filter.rs, marker_widget.rs,
    // context_menus.rs): two settings, its view id and its filter menu's id.
    "problems.autoReveal",
    "problems.sortOrder",
    "workbench.panel.markers.view",
    "submenu.problems.filter",
    // The commit input's quick fix menu (scm_input.rs): the id of its disabled problem rows.
    "scm.input.problem",
    // Terminal actions (terminal_actions.rs): the settings Select Default Profile writes and
    // Open New External Terminal reads.
    "terminal.external.osxExec",
    "terminal.integrated.profiles.osx",
    "terminal.integrated.defaultProfile.osx",
    // The Source Control input (scm_input.rs): its settings, the `[scminput]` keys it reads
    // and its history's storage key.
    "scm.inputFontSize",
    "scm.inputFontFamily",
    "scm.inputMinLineCount",
    "scm.inputMaxLineCount",
    "scm.history",
    "git.inputValidation",
    "git.inputValidationLength",
    "git.inputValidationSubjectLength",
    "git.showCommitInput",
    "editor.rulers",
    // The sync item and the Source Control "..." menu (scm_sync.rs, statusbar.rs,
    // context_menus.rs): a setting, a status entry id and the git extension's menu ids.
    "git.enableStatusBarSync",
    "status.scm.1",
    "git.changes",
    "git.pullpush",
    "git.remotes",
    "git.tags",
    "git.clone",
    // The remote commands (git_remote.rs, scm.rs): git settings.
    "git.ignoreRebaseWarning",
    "git.confirmForcePush",
    "git.autofetch",
    "git.promptToSaveFilesBeforeStash",
    "git.useCommitInputAsStashMessage",
    "git.confirmSync",
    "git.replaceTagsWhenPull",
    "git.allowForcePush",
    "git.enabled",
    // The Output view (output_view.rs, context_menus.rs): a setting and a menu id.
    "output.smartScroll.enabled",
    "submenu.view.filter",
    // The Welcome page (welcome.rs): a start entry id, a file name and a setting.
    "welcome.showNewFileEntries",
    "readme.md",
    "workbench.startupEditor",
    // Settings and a Settings-editor id read by menus.rs and workbench.rs.
    "security.workspace.trust.enabled",
    "workbench.localHistory.enabled",
    "workbench.editors.files.textFileEditor",
    "workbench.editors.textDiffEditor",
    "workbench.editor.workspaceTrust",
    "workbench.editor.settings2",
    "workbench.editor.extension",
    "workbench.editor.keybindings",
    // Editor tab settings read by ChromeSettings (zen.rs).
    "workbench.editor.tabSizing",
    "workbench.editor.wrapTabs",
    // The sticky scroll menu's Breadcrumbs row (context_menus.rs): a command still to come.
    "breadcrumbs.toggle",
    // Save participants (save_actions.rs): settings and a code action kind.
    "files.trimTrailingWhitespace",
    "editor.codeActionsOnSave",
    "editor.formatOnSave",
    "files.insertFinalNewline",
    "files.trimFinalNewlines",
    "source.fixAll",
    // Tab decorations (tab_decorations.rs), Open Editors (open_editors.rs, context_menus.rs):
    // settings, a view id and command ids.
    "workbench.editor.decorations.colors",
    "workbench.editor.decorations.badges",
    "problems.decorations.enabled",
    "problems.visibility",
    "git.decorations.enabled",
    "workbench.action.files.revert",
    "workbench.files.action.compareWithSaved",
    "workbench.explorer.openEditorsView",
    "explorer.openEditors.sortOrder",
    "explorer.openEditors.visible",
    "explorer.openEditors.minVisible",
    "workbench.action.toggleEditorGroupLayout",
    // Settings and ids the workbench chrome reads (centered_layout.rs, zen.rs, tab_modes.rs,
    // part_position.rs, overflow_menus.rs): none is a colour.
    "workbench.editor.centeredLayoutAutoResize",
    "workbench.editor.centeredLayoutFixedWidth",
    "workbench.activityBar.location",
    "config.workbench.activityBar.location",
    // Status bar inline inset settings read in parts.rs (V151-LOOK).
    "workbench.activityBar.compact",
    "window.density.layout",
    "workbench.panel.defaultLocation",
    "workbench.explorer.fileView",
    "workbench.editor.enablePreview",
    "workbench.editor",
    "zenMode.fullScreen",
    "zenMode.centerLayout",
    "zenMode.hideStatusBar",
    "zenMode.hideActivityBar",
    "zenMode.hideLineNumbers",
    "zenMode.restore",
    "zenMode.silentNotifications",
    "zenMode.showTabs",
    "zenMode.hideTabs",
    // Split Editor reads these (editor_layout.rs).
    "workbench.editor.splitSizing",
    "workbench.editor.openSideBySideDirection",
    // The status bar's editor entries (documents.rs) and the picker's setting (pickers.rs).
    "status.editor.columnSelectionMode",
    "status.editor.tabFocusMode",
    "status.editor.inputMode",
    "editor.action.toggleColumnSelection",
    "editor.action.toggleTabFocusMode",
    "editor.action.toggleOvertypeInsertMode",
    "files.associations",
    // The Markdown preview: its editor id and its settings (markdown_preview.rs).
    "vscode.markdown.preview.editor",
    "markdown.preview.breaks",
    "markdown.preview.doubleClickToSwitchToEditor",
    "markdown.preview.fontFamily",
    "markdown.preview.fontSize",
    "markdown.preview.frontMatter",
    "markdown.preview.lineHeight",
    "markdown.preview.linkify",
    "markdown.preview.openMarkdownLinks",
    "markdown.preview.scrollPreviewWithEditor",
    // The window zoom setting (documents.rs, editor_commands.rs).
    "window.zoomLevel",
    "window.zoomPerWindow",
    // Theme-choice settings (theming.rs, icon_theme_picker.rs).
    "workbench.iconTheme",
    "window.autoDetectColorScheme",
    "window.autoDetectHighContrast",
    "workbench.preferredDarkColorTheme",
    "workbench.preferredLightColorTheme",
    "workbench.preferredHighContrastColorTheme",
    "workbench.preferredHighContrastLightColorTheme",
    // Settings the menu bar reads (menus.rs MENU_SETTINGS).
    "editor.minimap.enabled",
    // The large-file warner (large_file.rs): a notification id and a setting.
    "editor.contrib.largeFileOptimizationsWarner",
    "editor.largeFileOptimizations",
    "editor.renderControlCharacters",
    "workbench.sideBar.location",
    "workbench.editor.showTabs",
    "workbench.editor.editorActionsLocation",
    "keybindings.json",
    // The setting that picks the Settings editor or settings.json (settings_commands.rs).
    "workbench.settings.editor",
    // Status bar entry ids and the commands, setting and storage key they use (statusbar.rs,
    // documents.rs).
    "status.workspaceTrust",
    "status.host",
    "status.scm.0",
    "status.problems",
    "status.message",
    "status.notifications",
    "status.editor.selection",
    "status.editor.indentation",
    "status.editor.encoding",
    "status.editor.eol",
    "status.editor.mode",
    "workbench.statusbar.hidden",
    "workbench.statusBar.visible",
    "workbench.action.editor.changeEncoding",
    "workbench.action.editor.changeEOL",
    "workbench.action.editor.changeLanguageMode",
    "notifications.showList",
    "terminal.integrated.allowInUntrustedWorkspace",
    "security.workspace.trust.untrustedFiles",
    "settings.json",
    "terminal.integrated.allowedLinkSchemes",
    "workbench.colorTheme",
    "workbench.sash.hoverDelay",
    "workbench.navigationControl.enabled",
    "workbench.sash.size",
    "workbench.editor.mouseBackForwardToNavigate",
    "editor.stickyScroll.enabled",
    // Settings the menu bar's checks read (`menus.rs`).
    "files.autoSave",
    "editor.wordWrap",
    // The Render Whitespace submenu's mode (menus.rs).
    "editor.renderWhitespace",
    "breadcrumbs.enabled",
    "vscode.openFolder",
    // Manage menu rows whose commands are still to come.
    "workbench.action.openGlobalKeybindings",
    "workbench.action.openSnippets",
    "workbench.action.selectIconTheme",
    // Content widget ids.
    "editor.widget.suggestWidget",
    "editor.contrib.resizableContentHoverWidget",
    "editor.widget.parameterHintsWidget",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The contents of every `"..."` literal (escapes kept as written); `//` comments skipped.
fn string_literals(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in src.lines() {
        let mut chars = line.chars().peekable();
        let mut lit: Option<String> = None;
        let mut prev = ' ';
        while let Some(c) = chars.next() {
            match &mut lit {
                Some(s) => match c {
                    '\\' => {
                        s.push(c);
                        if let Some(n) = chars.next() {
                            s.push(n);
                        }
                    }
                    '"' => out.push(lit.take().unwrap()),
                    _ => s.push(c),
                },
                None => {
                    if c == '/' && chars.peek() == Some(&'/') {
                        break;
                    }
                    // Skip char literals such as '"'.
                    if c == '"' && prev != '\'' {
                        lit = Some(String::new());
                    }
                }
            }
            prev = c;
        }
    }
    out
}

fn looks_like_key(s: &str) -> bool {
    let mut parts = s.split('.');
    let first = parts.next().unwrap_or("");
    first.starts_with(|c: char| c.is_ascii_lowercase())
        && s.contains('.')
        && s.split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

#[gpui::test]
fn every_theme_key_used_by_the_ui_is_in_the_color_registry(cx: &mut TestAppContext) {
    cx.update(nv_shell::init);
    let commands: BTreeSet<&'static str> = cx.update(|cx| {
        cx.global::<Commands>()
            .0
            .iter()
            .map(|e| e.meta.id.0)
            .collect()
    });

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let registry: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("assets/themes/color-registry.json")).unwrap(),
    )
    .unwrap();
    let known: BTreeSet<&str> = registry
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert!(known.len() > 900, "registry has {} keys", known.len());

    let mut files = Vec::new();
    for krate in [
        "agent_panel",
        "app",
        "editor_view",
        "icons",
        "palette",
        "shell",
        "terminal_view",
        "widgets",
    ] {
        rust_files(&root.join("crates/ui").join(krate).join("src"), &mut files);
    }
    // The menu table is command ids (some of commands still to come), not colours.
    files.retain(|f| f.file_name().is_none_or(|n| n != "menu_table.rs"));
    let mut checked = BTreeSet::new();
    let mut unknown = Vec::new();
    for file in &files {
        for lit in string_literals(&std::fs::read_to_string(file).unwrap()) {
            if !looks_like_key(&lit)
                || commands.contains(lit.as_str())
                // Product command ids, registered or not.
                || nv_shell::quick_open::SUGGESTED_COMMANDS.contains(&lit.as_str())
                || NOT_COLOR_KEYS.contains(&lit.as_str())
                || nv_shell::CONTEXT_KEYS.contains(&lit.as_str())
                || nv_editor_view::CONTEXT_KEYS.contains(&lit.as_str())
                || nv_shell::context_menus::MENU_CONTEXT_KEYS.contains(&lit.as_str())
            {
                continue;
            }
            if known.contains(lit.as_str()) {
                checked.insert(lit);
            } else {
                unknown.push(format!("{}: {lit}", file.display()));
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "not in color-registry.json:\n{}",
        unknown.join("\n")
    );
    // The scan really sees the colour lookups.
    for key in [
        "editor.background",
        "tab.inactiveForeground",
        "quickInput.background",
    ] {
        assert!(checked.contains(key), "{key} not found by the scan");
    }
}
