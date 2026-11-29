//! The Command Palette conditions of the git extension's commands that the app registers outside
//! the remote, clone, history and blame modules (each of those keeps its own table): the
//! extension's `contributes.menus.commandPalette` `when`s, from VS Code 1.143.0's
//! `extensions/git/package.json`. A command the extension contributes with no `commandPalette`
//! entry is listed unconditionally (`git.checkoutDetached`).
//!
//! Not here, because their clauses read keys the app does not set: `git.openFile`
//! (`scmActiveResourceHasChanges`) and `git.openRepositoriesInParentFolders`
//! (`git.parentRepositoryCount`). Neither is listed.
use crate::git_remote::PALETTE_WHEN;
use nv_keymap::{ContextKeys, WhenExpr};
use std::{collections::HashMap, sync::OnceLock};

/// Id and palette condition (`""`: always listed).
const COMMANDS: &[(&str, &str)] = &[
    (
        "git.init",
        "config.git.enabled && !git.missing && remoteName != 'codespaces'",
    ),
    ("git.refresh", PALETTE_WHEN),
    ("git.openChange", PALETTE_WHEN),
    ("git.stage", PALETTE_WHEN),
    ("git.stageAll", PALETTE_WHEN),
    ("git.stageAllMerge", PALETTE_WHEN),
    ("git.unstage", PALETTE_WHEN),
    ("git.unstageAll", PALETTE_WHEN),
    ("git.clean", PALETTE_WHEN),
    ("git.cleanAll", PALETTE_WHEN),
    ("git.commit", PALETTE_WHEN),
    ("git.checkout", PALETTE_WHEN),
    ("git.checkoutDetached", ""),
    ("git.branch", PALETTE_WHEN),
    ("git.branchFrom", PALETTE_WHEN),
];

pub fn is_command(id: &str) -> bool {
    COMMANDS.iter().any(|(c, _)| *c == id)
}

/// Whether the palette lists `id` under `ctx`.
pub fn palette_lists(id: &str, ctx: &ContextKeys) -> bool {
    static PARSED: OnceLock<HashMap<&'static str, Option<WhenExpr>>> = OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        COMMANDS
            .iter()
            .filter_map(|(id, when)| {
                let expr = if when.is_empty() {
                    None
                } else {
                    Some(WhenExpr::parse(when).ok()?)
                };
                Some((*id, expr))
            })
            .collect()
    });
    match parsed.get(id) {
        Some(None) => true,
        Some(Some(e)) => e.eval(ctx),
        None => false,
    }
}
