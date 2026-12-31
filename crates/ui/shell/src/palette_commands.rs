//! The commands VS Code lists in its Command Palette, generated from its bundle by
//! `scripts/gen_palette_fixture.py` into `palette_commands.tsv` (one row per command id:
//! category, title, source, state, when). The palette shows a registered command only when VS
//! Code shows its id, under VS Code's own "Category: Title" label, and a `conditional` one only
//! while its `when` (the menu item's `when` and the command's `precondition`, joined) holds in
//! the live context keys: a key nothing set is false.
use nv_keymap::{ContextKeys, WhenExpr};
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
    /// The clause of a `conditional` entry in VS Code's serialised form; empty for the others
    /// and for the entries whose clause the generator could not read.
    pub when: &'static str,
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
/// The rows the generator does not make: built-in extensions' and ours.
const MORE: &str = include_str!("palette_commands_more.tsv");

type Table = HashMap<&'static str, VsCodeCommand>;

/// The rows of a fixture: `id, category, title, source, state, when` separated by tabs.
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
            let when = f.next().unwrap_or("");
            Some((
                id,
                VsCodeCommand {
                    id,
                    category,
                    title,
                    source,
                    state,
                    when,
                },
            ))
        })
        .collect()
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = parse(TSV);
        table.extend(parse(MORE));
        table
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

/// The serialised `when` of the `conditional` row `id`, when the generator could read it.
pub fn when_of(id: &str) -> Option<&'static str> {
    table()
        .get(id)
        .filter(|c| c.state == State::Conditional && !c.when.is_empty())
        .map(|c| c.when)
}

/// Every readable clause, parsed once on first use (the clauses are small; nothing is parsed
/// until the palette first lists commands).
fn parsed() -> &'static HashMap<&'static str, WhenExpr> {
    static PARSED: OnceLock<HashMap<&'static str, WhenExpr>> = OnceLock::new();
    PARSED.get_or_init(|| {
        table()
            .values()
            .filter(|c| c.state == State::Conditional && !c.when.is_empty())
            .filter_map(|c| match WhenExpr::parse(c.when) {
                Ok(e) => Some((c.id, e)),
                Err(err) => {
                    tracing::warn!(id = c.id, when = c.when, %err, "palette when does not parse");
                    None
                }
            })
            .collect()
    })
}

/// Whether the entry `id` is listed under the context `ctx`: its clause holds (a clause the
/// fixture could not read, or no clause, always holds).
pub fn when_holds(id: &str, ctx: &ContextKeys) -> bool {
    parsed().get(id).is_none_or(|e| e.eval(ctx))
}

/// One entry of the Command Palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteRow {
    pub id: &'static str,
    /// "Category: Title".
    pub label: String,
    /// Its `when` holds in the context: only these rows are listed.
    pub enabled: bool,
    /// The keybinding label, filled in by whoever has the keymap.
    pub keybinding: Option<String>,
    /// The command is in the history (recently used).
    pub recent: bool,
}

/// Every command VS Code can list (not a hidden one), in id order, with whether its `when`
/// holds in `ctx` and whether `history` (most recent first) has it.
pub fn palette_rows(ctx: &ContextKeys, history: &[String]) -> Vec<PaletteRow> {
    let mut rows: Vec<PaletteRow> = table()
        .values()
        .filter(|c| c.state != State::Hidden)
        .map(|c| PaletteRow {
            id: c.id,
            label: c.label(),
            enabled: when_holds(c.id, ctx),
            keybinding: None,
            recent: history.iter().any(|h| h == c.id),
        })
        .collect();
    rows.sort_by_key(|r| r.id);
    rows
}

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
             when_cmd\t\tConditional\tmenu\tconditional\ta && !b\n\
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
