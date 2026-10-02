//! The ids `DISPLAY_COMMANDS` registers.
use nv_editor::{COMMANDS, DISPLAY_COMMANDS, registry};
use std::collections::HashSet;

#[test]
fn display_commands_are_exactly_these_ids() {
    let ids: Vec<&str> = DISPLAY_COMMANDS.iter().map(|c| c.meta.id.0).collect();
    assert_eq!(
        ids,
        [
            "editor.fold",
            "editor.unfold",
            "editor.toggleFold",
            "editor.toggleFoldRecursively",
            "editor.foldRecursively",
            "editor.unfoldRecursively",
            "editor.foldAll",
            "editor.unfoldAll",
            "editor.foldLevel1",
            "editor.foldLevel2",
            "editor.foldLevel3",
            "editor.foldLevel4",
            "editor.foldLevel5",
            "editor.foldLevel6",
            "editor.foldLevel7",
            "editor.foldAllExcept",
            "editor.unfoldAllExcept",
            "editor.foldAllBlockComments",
            "editor.foldAllMarkerRegions",
            "editor.unfoldAllMarkerRegions",
            "editor.gotoParentFold",
            "editor.gotoPreviousFold",
            "editor.gotoNextFold",
            "editor.createFoldingRangeFromSelection",
            "editor.removeManualFoldingRanges",
            "editor.toggleImportFold",
            "editor.action.toggleWordWrap",
        ]
    );
}

#[test]
fn display_commands_do_not_repeat_the_editor_commands_and_are_registered() {
    let editor_ids: HashSet<&str> = COMMANDS.iter().map(|c| c.meta.id.0).collect();
    let registry = registry();
    for c in DISPLAY_COMMANDS {
        assert!(!editor_ids.contains(c.meta.id.0), "{}", c.meta.id.0);
        assert!(registry.contains(c.meta.id.0), "{}", c.meta.id.0);
    }
    assert!(nv_editor::find_command("editor.foldAll").is_some());
}
