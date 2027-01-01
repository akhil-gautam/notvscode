//! The Command Palette lists exactly the commands VS Code 1.140.0 lists, under its labels.
//! The reference is `src/palette_commands.tsv`, generated from VS Code's bundle by
//! `scripts/gen_palette_fixture.py` (Action2 `f1`, `MenuId.CommandPalette` entries, and the
//! focused editor's actions, and `menuOpts` palette entries). This file reads that TSV itself,
//! apart from the app's own copy of it, so a wrong filter cannot vouch for itself; and
//! `vs_code_lists_these_by_hand` does not read it at all, so a registration form the
//! generator misses cannot hide a command from both.
use crate::support;

use gpui::TestAppContext;
use nv_shell::{Commands, quick_input::QuickKind, quick_open::AccessRow};
use std::collections::{BTreeMap, BTreeSet};

const FIXTURE: &str = include_str!("../../src/palette_commands.tsv");

struct Row {
    label: String,
    editor: bool,
    hidden: bool,
}

/// id -> what VS Code shows for it.
fn fixture() -> BTreeMap<&'static str, Row> {
    FIXTURE
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            assert_eq!(f.len(), 6, "{l:?}");
            let label = if f[1].is_empty() || f[3] == "editor" {
                f[2].to_string()
            } else {
                format!("{}: {}", f[1], f[2])
            };
            (
                f[0],
                Row {
                    label,
                    editor: f[3] == "editor",
                    hidden: f[4] == "hidden",
                },
            )
        })
        .collect()
}

/// (id, label) of every row the palette lists, with or without a text editor open.
fn palette(cx: &mut TestAppContext, with_editor: bool) -> Vec<(String, String)> {
    let h = support::setup(cx);
    if with_editor {
        let p = h.file("a.rs", "fn a() {}\n");
        h.open(cx, &p);
    }
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.quick.as_ref().expect("the palette is open");
            let QuickKind::Access(a) = &q.kind else {
                panic!("not quick access");
            };
            let labels: Vec<String> = q
                .picker
                .read(cx)
                .items()
                .iter()
                .map(|i| i.label.clone())
                .collect();
            assert_eq!(labels.len(), a.rows.len());
            a.rows
                .iter()
                .zip(labels)
                .map(|(row, label)| match row {
                    AccessRow::Command(id) => (id.to_string(), label),
                    _ => panic!("a file row in the command palette"),
                })
                .collect()
        })
        .unwrap()
}

fn registered(cx: &mut TestAppContext) -> BTreeMap<String, String> {
    cx.update(nv_shell::init);
    cx.update(|cx| {
        cx.global::<Commands>()
            .0
            .iter()
            .map(|e| (e.meta.id.0.to_string(), e.meta.display_title()))
            .collect()
    })
}

/// A fixture this small means the generator lost most of the bundle.
#[test]
fn the_fixture_covers_the_bundle() {
    let f = fixture();
    assert!(f.len() > 900, "{} commands", f.len());
    for (id, label) in [
        ("workbench.action.files.save", "File: Save"),
        (
            "workbench.action.togglePanel",
            "View: Toggle Panel Visibility",
        ),
        ("workbench.action.showCommands", "Show All Commands"),
        ("workbench.action.closeActiveEditor", "View: Close Editor"),
        ("workbench.action.gotoLine", "Go to Line/Column..."),
        ("editor.action.formatDocument", "Format Document"),
        ("editor.action.commentLine", "Toggle Line Comment"),
        ("copyFilePath", "File: Copy Path of Active File"),
        ("revealFileInOS", "File: Reveal in Finder"),
        ("workbench.view.explorer", "View: Show Explorer"),
        ("undo", "Undo"),
        ("redo", "Redo"),
        ("editor.action.selectAll", "Select All"),
        ("editor.action.clipboardPasteAction", "Paste"),
    ] {
        let row = f
            .get(id)
            .unwrap_or_else(|| panic!("{id} is not in the fixture"));
        assert_eq!(row.label, label, "{id}");
    }
}

/// What VS Code 1.140.0's palette shows, written down by hand from the running editor (not
/// from the bundle or the TSV). Whichever of them the app implements is listed; the first
/// three it must implement.
const VS_CODE_LISTS_THESE: &[(&str, &str)] = &[
    ("undo", "Undo"),
    ("redo", "Redo"),
    ("editor.action.selectAll", "Select All"),
    ("workbench.action.files.save", "File: Save"),
    ("workbench.action.files.saveAll", "Save All"),
    ("workbench.action.showCommands", "Show All Commands"),
    (
        "workbench.action.togglePanel",
        "View: Toggle Panel Visibility",
    ),
    ("workbench.action.closeActiveEditor", "View: Close Editor"),
    ("workbench.action.gotoLine", "Go to Line/Column..."),
    ("editor.action.commentLine", "Toggle Line Comment"),
    ("copyFilePath", "File: Copy Path of Active File"),
    ("revealFileInOS", "File: Reveal in Finder"),
];

/// Independent of the TSV: the palette shows what a person sees in VS Code. Undo, Redo and
/// Select All come from a registration form (`menuOpts`) a reader of the bundle can miss.
#[gpui::test]
fn vs_code_lists_these_by_hand(cx: &mut TestAppContext) {
    let registered = registered(cx);
    let rows = palette(cx, true);
    for (n, (id, label)) in VS_CODE_LISTS_THESE.iter().enumerate() {
        if n < 3 {
            assert!(registered.contains_key(*id), "{id} is implemented");
        } else if !registered.contains_key(*id) {
            continue;
        }
        assert!(
            rows.iter().any(|(i, l)| i == id && l == label),
            "{id} ({label:?}) is not in the palette"
        );
    }
    // Cut, Copy and Paste are listed too, once the app has them as commands.
    for (id, label) in [
        ("editor.action.clipboardCutAction", "Cut"),
        ("editor.action.clipboardCopyAction", "Copy"),
        ("editor.action.clipboardPasteAction", "Paste"),
    ] {
        if registered.contains_key(id) {
            assert!(
                rows.iter().any(|(i, l)| i == id && l == label),
                "{id} ({label:?}) is not in the palette"
            );
        }
    }
}

/// A command of the git extension, whose palette conditions `git_remote::palette_lists` holds.
fn is_git_extension(id: &str) -> bool {
    nv_shell::git_remote::is_git_extension_command(id)
}

/// The app's own commands, which VS Code does not have (the themes in Settings, the Git tab).
fn is_ours(id: &str) -> bool {
    id.starts_with("notvscode.themes.") || id.starts_with("notvscode.git.")
}

/// Expected palette label for `id`: VS Code's label, with `productService.applicationName`
/// (`'code'`) substituted by ours (`'notvscode'`) for the commands whose VS Code title
/// interpolates `eo.applicationName` (1.143.0 `workbench.desktop.main.js` ~19859420,
/// nls 27348 / 27352).
fn expected_label(id: &str, vs_code_label: &str) -> String {
    if matches!(
        id,
        nv_shell::shell_command::INSTALL | nv_shell::shell_command::UNINSTALL
    ) {
        vs_code_label.replace(
            "'code'",
            &format!("'{}'", nv_shell::shell_command::APPLICATION_NAME),
        )
    } else {
        vs_code_label.to_string()
    }
}

/// Everything the palette lists is something VS Code lists, under VS Code's label.
#[gpui::test]
fn the_palette_lists_only_what_vs_code_lists(cx: &mut TestAppContext) {
    let fixture = fixture();
    let rows = palette(cx, true);
    assert!(rows.len() > 50, "{} rows", rows.len());
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|(id, label)| match fixture.get(id.as_str()) {
            // The git extension's palette rows are not the workbench's (`palette_lists`).
            None if is_git_extension(id) || is_ours(id) => None,
            None => Some(format!("{id} ({label:?}) is not in VS Code's palette")),
            Some(r) if r.hidden => Some(format!("{id} is hidden in VS Code's palette")),
            // With no folder open the Explorer's empty view carries the Folders view's focus
            // command under its own name (`DO.NAME`, 1.143.0 WB 16661100); the fixture is read
            // from the Folders view's descriptor.
            Some(_)
                if id == "workbench.explorer.fileView.focus"
                    && label == nv_shell::focus_views::NO_FOLDER_FOCUS_TITLE =>
            {
                None
            }
            Some(r) => {
                let expected = expected_label(id, &r.label);
                if label != &expected {
                    Some(format!("{id}: {label:?}, VS Code shows {expected:?}"))
                } else {
                    None
                }
            }
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every command the app implements that VS Code lists is in the palette.
#[gpui::test]
fn every_implemented_command_vs_code_lists_is_listed(cx: &mut TestAppContext) {
    let fixture = fixture();
    let registered = registered(cx);
    let listed: BTreeSet<String> = palette(cx, true).into_iter().map(|(id, _)| id).collect();
    // What the palette evaluates: the window keys and the settings the clauses read.
    let ctx = {
        let h = support::setup(cx);
        h.window
            .update(cx, |wb, _, cx| wb.menu_context(cx))
            .unwrap()
    };
    let missing: Vec<&String> = registered
        .keys()
        .filter(|id| fixture.get(id.as_str()).is_some_and(|r| !r.hidden))
        .filter(|id| !nv_shell::palette_commands::NOT_VS_CODES_COMMAND.contains(&id.as_str()))
        // Listed only while their `when` holds (tests/palette_when.rs checks that).
        .filter(|id| nv_shell::palette_commands::when_holds(id, &ctx))
        .filter(|id| !listed.contains(*id))
        .collect();
    assert!(missing.is_empty(), "{missing:#?}");
}

/// The palette lists our own commands; those for a file are left out without one.
#[gpui::test]
fn our_own_commands_are_listed(cx: &mut TestAppContext) {
    let ours: BTreeSet<String> = palette(cx, false)
        .into_iter()
        .filter(|(id, _)| is_ours(id))
        .map(|(_, label)| label)
        .collect();
    assert_eq!(
        ours.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "Git: Explain Selected Commit with AI",
            "Git: Open Git Tab",
            "Git: Open Next Revision",
            "Git: Open Previous Revision",
            "Git: Review Selected Commit with AI",
            "Git: Search Commits...",
            "Git: Toggle Authors Above Functions",
            "Git: Toggle Profile Photos",
            "Git: Write Commit Message with AI",
            "Preferences: Export Theme Template...",
            "Preferences: Import Theme...",
            "Preferences: Surprise Me with a Theme",
            "Preferences: Themes",
        ]
    );
}

/// The commands VS Code registers for keys and menus only (core editor commands, the find
/// widget's toggles, the lists, Explorer and Search plumbing) stay out of the palette even
/// though the app registers them.
#[gpui::test]
fn commands_vs_code_never_lists_are_registered_but_not_listed(cx: &mut TestAppContext) {
    let fixture = fixture();
    let registered = registered(cx);
    let listed: BTreeSet<String> = palette(cx, true).into_iter().map(|(id, _)| id).collect();
    for id in [
        "cursorLeft",
        "cursorWordLeftSelect",
        "deleteLeft",
        "type",
        "tab",
        "toggleFindCaseSensitive",
        "toggleFindRegex",
        "toggleFindWholeWord",
        "editor.action.replaceOne",
        "editor.action.replaceAll",
        "list.focusDown",
        "filesExplorer.copy",
        "search.action.copyAll",
        "search.action.replace",
        "workbench.action.openEditorAtIndex1",
        "workbench.action.closeQuickOpen",
    ] {
        assert!(registered.contains_key(id), "{id} is registered");
        assert!(
            !fixture.contains_key(id),
            "{id} is not in VS Code's palette"
        );
        assert!(!listed.contains(id), "{id} is listed");
    }
    // The whole rule: nothing registered without a fixture row is listed.
    let leaked: Vec<&String> = registered
        .keys()
        .filter(|id| {
            !fixture.contains_key(id.as_str())
                && listed.contains(*id)
                && !is_git_extension(id)
                && !is_ours(id)
        })
        .collect();
    assert!(leaked.is_empty(), "{leaked:#?}");
}

/// The editor's own actions are VS Code's picks of the focused text editor: none without one.
#[gpui::test]
fn editor_actions_need_an_open_editor(cx: &mut TestAppContext) {
    let fixture = fixture();
    let registered = registered(cx);
    let editor_actions: Vec<&String> = registered
        .keys()
        .filter(|id| {
            fixture
                .get(id.as_str())
                .is_some_and(|r| r.editor && !r.hidden)
        })
        .collect();
    assert!(
        editor_actions.len() > 5,
        "the app implements editor actions: {editor_actions:?}"
    );
    let without: BTreeSet<String> = palette(cx, false).into_iter().map(|(id, _)| id).collect();
    let with: BTreeSet<String> = palette(cx, true).into_iter().map(|(id, _)| id).collect();
    // What the palette evaluates: the window keys and the settings the clauses read.
    let ctx = {
        let h = support::setup(cx);
        h.window
            .update(cx, |wb, _, cx| wb.menu_context(cx))
            .unwrap()
    };
    for id in &editor_actions {
        // Listed only while its `when` holds (tests/palette_when.rs).
        if !nv_shell::palette_commands::when_holds(id, &ctx) {
            continue;
        }
        assert!(!without.contains(*id), "{id} is listed without an editor");
        assert!(with.contains(*id), "{id} is not listed with an editor");
    }
    // Menu entries do not depend on an editor.
    assert!(without.contains("workbench.action.togglePanel"));
}

/// Entries the palette gained (VS Code lists them) work on the active file.
#[gpui::test]
fn the_path_commands_run_from_the_palette_on_the_active_file(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    let p = h.file("a.rs", "fn a() {}\n");
    h.open(cx, &p);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "Copy Path of Active File");
    cx.simulate_keystrokes(h.any, "enter");
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(p.to_string_lossy().into_owned())
    );
}

/// The symbol navigation actions are Action2s whose base class turns `f1` on for them
/// (`SymbolNavigationAction._patchConfig`), so VS Code's palette lists them under their
/// titles while a provider exists. A reader that only looks for a literal `f1: true` misses
/// them (the generator once did).
#[test]
fn the_fixture_has_the_symbol_navigation_actions() {
    let fixture = fixture();
    for (id, label) in [
        ("editor.action.revealDefinition", "Go to Definition"),
        ("editor.action.revealDeclaration", "Go to Declaration"),
        ("editor.action.goToTypeDefinition", "Go to Type Definition"),
        ("editor.action.goToImplementation", "Go to Implementations"),
        ("editor.action.goToReferences", "Go to References"),
        ("editor.action.peekDefinition", "Peek Definition"),
        ("editor.action.peekImplementation", "Peek Implementations"),
        ("editor.action.referenceSearch.trigger", "Peek References"),
        ("editor.action.rename", "Rename Symbol"),
    ] {
        let row = fixture
            .get(id)
            .unwrap_or_else(|| panic!("{id} is not in the fixture"));
        assert_eq!((&row.label[..], row.hidden), (label, false), "{id}");
    }
}

/// The git extension's commands the app registers outside the remote, clone, history and blame
/// modules are listed under the extension's `commandPalette` clauses (VS Code 1.143.0
/// `extensions/git/package.json`), with its titles; a command with no `commandPalette` entry
/// (`git.checkoutDetached`) is always listed.
#[gpui::test]
fn the_git_extensions_other_commands_are_listed_by_its_palette_clauses(cx: &mut TestAppContext) {
    use nv_shell::git_remote::palette_lists;
    let registered = registered(cx);
    let mut ctx = nv_keymap::ContextKeys::new();
    ctx.set_bool("config.git.enabled", true);
    ctx.set_bool("git.missing", false);
    ctx.set("gitOpenRepositoryCount", "1");
    for (id, label) in [
        ("git.init", "Git: Initialize Repository"),
        ("git.refresh", "Git: Refresh"),
        ("git.openChange", "Git: Open Changes"),
        ("git.stage", "Git: Stage Changes"),
        ("git.stageAll", "Git: Stage All Changes"),
        ("git.stageAllMerge", "Git: Stage All Merge Changes"),
        ("git.unstage", "Git: Unstage Changes"),
        ("git.unstageAll", "Git: Unstage All Changes"),
        ("git.clean", "Git: Discard Changes"),
        ("git.cleanAll", "Git: Discard All Changes"),
        ("git.commit", "Git: Commit"),
        ("git.checkout", "Git: Checkout to..."),
        ("git.checkoutDetached", "Git: Checkout to (Detached)..."),
        ("git.branch", "Git: Create Branch..."),
        ("git.branchFrom", "Git: Create Branch From..."),
    ] {
        assert_eq!(registered.get(id).map(String::as_str), Some(label), "{id}");
        assert!(is_git_extension(id), "{id}");
        assert!(palette_lists(id, &ctx), "{id} is listed in a repository");
    }
    // No repository open: Initialize Repository and the detached checkout only.
    ctx.set("gitOpenRepositoryCount", "0");
    assert!(!palette_lists("git.commit", &ctx));
    assert!(palette_lists("git.init", &ctx));
    assert!(palette_lists("git.checkoutDetached", &ctx));
    // Git disabled: still the detached checkout, which has no clause.
    ctx.set_bool("config.git.enabled", false);
    assert!(!palette_lists("git.init", &ctx));
    assert!(palette_lists("git.checkoutDetached", &ctx));
}

/// The extension gives those commands `enablement: !operationInProgress` (all but
/// `git.openChange`), and the palette keeps only enabled items (`getMenuActions(O.CommandPalette)
/// … .filter(r => r instanceof MenuItemAction && r.enabled)`, 1.143.0 WB 16657433): while a git
/// operation runs they drop out.
#[test]
fn the_git_extensions_other_commands_drop_out_while_an_operation_runs() {
    use nv_shell::git_remote::palette_lists;
    let mut ctx = nv_keymap::ContextKeys::new();
    ctx.set_bool("config.git.enabled", true);
    ctx.set_bool("git.missing", false);
    ctx.set("gitOpenRepositoryCount", "1");
    let gated = [
        "git.init",
        "git.refresh",
        "git.stage",
        "git.stageAll",
        "git.stageAllMerge",
        "git.unstage",
        "git.unstageAll",
        "git.clean",
        "git.cleanAll",
        "git.commit",
        "git.checkout",
        "git.checkoutDetached",
        "git.branch",
        "git.branchFrom",
    ];
    for running in [false, true] {
        ctx.set_bool("operationInProgress", running);
        for id in gated {
            assert_eq!(palette_lists(id, &ctx), !running, "{id}, running {running}");
        }
        // Open Changes has no enablement.
        assert!(palette_lists("git.openChange", &ctx), "running {running}");
    }
}
