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

fn table() -> &'static HashMap<&'static str, VsCodeCommand> {
    static TABLE: OnceLock<HashMap<&'static str, VsCodeCommand>> = OnceLock::new();
    TABLE.get_or_init(|| {
        TSV.lines()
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
    })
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

/// Whether VS Code can list `id` in the Command Palette.
pub fn shown_by_vs_code(id: &str) -> bool {
    !NOT_VS_CODES_COMMAND.contains(&id) && get(id).is_some_and(|c| c.state != State::Hidden)
}
