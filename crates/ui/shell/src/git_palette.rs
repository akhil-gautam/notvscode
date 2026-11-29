//! The Command Palette conditions of the git extension's commands that the app registers outside
//! the remote, clone, history and blame modules (each of those keeps its own table): the
//! extension's `contributes.menus.commandPalette` `when`s, from VS Code 1.143.0's
//! `extensions/git/package.json`. A command the extension contributes with no `commandPalette`
//! entry is listed unconditionally (`git.checkoutDetached`).
//!
//! The commands' `enablement` (`!operationInProgress` on all of them but `git.openChange`)
//! counts too: the palette keeps only enabled items (`getMenuActions(O.CommandPalette)…
//! .filter(r => r instanceof MenuItemAction && r.enabled)`, 1.143.0 WB 16657433).
//!
//! Not here, because their clauses read keys the app does not set: `git.openFile`
//! (`scmActiveResourceHasChanges`) and `git.openRepositoriesInParentFolders`
//! (`git.parentRepositoryCount`). Neither is listed.
use crate::git_remote::PALETTE_WHEN;
use nv_keymap::{ContextKeys, WhenExpr};
use std::{collections::HashMap, sync::OnceLock};

/// The extension's `enablement` of every command here but `git.openChange`.
const ENABLEMENT: &str = "!operationInProgress";

/// Id, palette condition (`""`: none) and whether the command has [`ENABLEMENT`].
const COMMANDS: &[(&str, &str, bool)] = &[
    (
        "git.init",
        "config.git.enabled && !git.missing && remoteName != 'codespaces'",
        true,
    ),
    ("git.refresh", PALETTE_WHEN, true),
    ("git.openChange", PALETTE_WHEN, false),
    ("git.stage", PALETTE_WHEN, true),
    ("git.stageAll", PALETTE_WHEN, true),
    ("git.stageAllMerge", PALETTE_WHEN, true),
    ("git.unstage", PALETTE_WHEN, true),
    ("git.unstageAll", PALETTE_WHEN, true),
    ("git.clean", PALETTE_WHEN, true),
    ("git.cleanAll", PALETTE_WHEN, true),
    ("git.commit", PALETTE_WHEN, true),
    ("git.checkout", PALETTE_WHEN, true),
    ("git.checkoutDetached", "", true),
    ("git.branch", PALETTE_WHEN, true),
    ("git.branchFrom", PALETTE_WHEN, true),
];

pub fn is_command(id: &str) -> bool {
    COMMANDS.iter().any(|(c, _, _)| *c == id)
}

/// Whether the palette lists `id` under `ctx`: its palette condition holds and it is enabled.
pub fn palette_lists(id: &str, ctx: &ContextKeys) -> bool {
    // `None`: no condition at all (always listed).
    static PARSED: OnceLock<HashMap<&'static str, Option<WhenExpr>>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        COMMANDS
            .iter()
            .filter_map(|&(id, when, gated)| {
                let clause = match (when.is_empty(), gated) {
                    (true, false) => return Some((id, None)),
                    (true, true) => ENABLEMENT.to_string(),
                    (false, false) => when.to_string(),
                    (false, true) => format!("{when} && {ENABLEMENT}"),
                };
                Some((id, Some(WhenExpr::parse(&clause).ok()?)))
            })
            .collect()
    });
    match parsed.get(id) {
        Some(None) => true,
        Some(Some(e)) => e.eval(ctx),
        None => false,
    }
}
