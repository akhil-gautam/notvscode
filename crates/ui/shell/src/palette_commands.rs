//! The commands VS Code 1.140.0 lists in its Command Palette, generated from its bundle by
//! `scripts/gen_palette_fixture.py` into `palette_commands.tsv` (one row per command id:
//! category, title, source, state). The palette shows a registered command only when VS Code
//! shows its id, under VS Code's own "Category: Title" label.
use std::{collections::HashMap, sync::OnceLock};

/// Where VS Code gets the entry from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// An entry of `MenuId.CommandPalette` (an Action2 with `f1`, or a palette menu item).
    Menu,
    /// An action of the focused text editor (`EditorAction`), shown by its bare label.
    Editor,
}

/// When VS Code lists the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Always,
    /// Gated by a `when` / `precondition` clause.
    Conditional,
    /// Registered with a statically false `when`: never listed.
    Hidden,
}

#[derive(Clone, Copy, Debug)]
pub struct VsCodeCommand {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub source: Source,
    pub state: State,
}

impl VsCodeCommand {
    /// "Category: Title", or the bare title.
    pub fn label(&self) -> String {
        if self.category.is_empty() {
            self.title.to_string()
        } else {
            format!("{}: {}", self.category, self.title)
        }
    }
}

const TSV: &str = include_str!("palette_commands.tsv");

type Table = HashMap<&'static str, VsCodeCommand>;

/// The rows of a fixture: `id, category, title, source, state` separated by tabs.
fn parse(tsv: &'static str) -> Table {
    tsv.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (id, category, title) = (f.next()?, f.next()?, f.next()?);
            let source = match f.next()? {
                "editor" => Source::Editor,
                _ => Source::Menu,
            };
            let state = match f.next()? {
                "hidden" => State::Hidden,
                "conditional" => State::Conditional,
                _ => State::Always,
            };
            Some((
                id,
                VsCodeCommand {
                    id,
                    category,
                    title,
                    source,
                    state,
                },
            ))
        })
        .collect()
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| parse(TSV))
}

/// Every command in the fixture, listed or hidden.
pub fn all() -> impl Iterator<Item = &'static VsCodeCommand> {
    table().values()
}

pub fn get(id: &str) -> Option<&'static VsCodeCommand> {
    table().get(id)
}

/// Ids the app registers for something other than VS Code's command of that id: the Ports panel
/// view container (VS Code's `~remote.forwardedPorts` is the remote "Open..." action).
pub const NOT_VS_CODES_COMMAND: [&str; 1] = ["~remote.forwardedPorts"];

/// Commands whose palette entry has a `precondition` (VS Code lists an entry only while it
/// holds): the symbol navigation actions, until the language server provides them, and the
/// Workspace Trust commands while trust is on, and the workspace settings while a folder is open.
pub const REQUIRES_CONTEXT: [(&str, &str); 13] = [
    (
        "editor.action.revealDefinition",
        "editorHasDefinitionProvider",
    ),
    (
        "editor.action.peekDefinition",
        "editorHasDefinitionProvider",
    ),
    (
        "editor.action.goToImplementation",
        "editorHasImplementationProvider",
    ),
    (
        "editor.action.peekImplementation",
        "editorHasImplementationProvider",
    ),
    ("editor.action.goToReferences", "editorHasReferenceProvider"),
    (
        "editor.action.referenceSearch.trigger",
        "editorHasReferenceProvider",
    ),
    // `precondition: isWorkspaceTrustEnabled && config.security.workspace.trust.enabled == true`;
    // the key is false when the setting is off.
    ("workbench.trust.manage", "isWorkspaceTrustEnabled"),
    ("workbench.trust.configure", "isWorkspaceTrustEnabled"),
    // `precondition: workbenchState != empty`: a folder is open.
    (
        "workbench.action.openWorkspaceSettings",
        "workspaceFolderCount",
    ),
    (
        "workbench.action.openWorkspaceSettingsFile",
        "workspaceFolderCount",
    ),
    // `when: notificationCenterVisible` / `when: notificationToastsVisible` of the palette entries.
    ("notifications.hideList", "notificationCenterVisible"),
    ("notifications.focusToasts", "notificationToastsVisible"),
    // `menu: [{ id: CommandPalette, when: inKeybindings }]`: only in the Keyboard Shortcuts editor.
    ("keybindings.editor.clearSearchHistory", "inKeybindings"),
];

/// Whether VS Code can list `id` in the Command Palette.
pub fn shown_by_vs_code(id: &str) -> bool {
    lists(table(), id)
}

fn lists(table: &Table, id: &str) -> bool {
    !NOT_VS_CODES_COMMAND.contains(&id) && table.get(id).is_some_and(|c| c.state != State::Hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No row of 1.140.0 is hidden, so the path is checked on a table of its own: a row that
    /// VS Code registers with a statically false `when` is never listed.
    #[test]
    fn a_hidden_row_is_never_listed() {
        let t = parse(
            "# comment\n\
             always_cmd\tCat\tAlways\tmenu\talways\n\
             when_cmd\t\tConditional\tmenu\tconditional\n\
             off_cmd\tCat\tOff\tmenu\thidden\n\
             editor_cmd\t\tFormat\teditor\tconditional\n\
             broken\n",
        );
        assert_eq!(t.len(), 4, "a short line is skipped");
        assert!(lists(&t, "always_cmd"));
        assert!(lists(&t, "when_cmd"), "a `when` is not evaluated");
        assert!(!lists(&t, "off_cmd"));
        assert!(!lists(&t, "not_there"));
        assert_eq!(t["off_cmd"].state, State::Hidden);
        assert_eq!(t["editor_cmd"].source, Source::Editor);
        assert_eq!(t["always_cmd"].label(), "Cat: Always");
        assert_eq!(t["when_cmd"].label(), "Conditional");
    }

    #[test]
    fn an_id_the_app_borrows_is_not_vs_codes_but_undo_is() {
        assert!(!shown_by_vs_code("~remote.forwardedPorts"));
        assert!(shown_by_vs_code("undo"));
    }
}
