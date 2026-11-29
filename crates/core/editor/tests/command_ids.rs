//! Golden list: every editor command id is a real VS Code id and none go missing.
use nv_editor::{COMMANDS, registry};

const EXPECTED: &[&str] = &[
    "cursorLeft",
    "cursorLeftSelect",
    "cursorRight",
    "cursorRightSelect",
    "cursorUp",
    "cursorUpSelect",
    "cursorDown",
    "cursorDownSelect",
    "cursorWordLeft",
    "cursorWordLeftSelect",
    "cursorWordRight",
    "cursorWordRightSelect",
    "cursorWordEndRight",
    "cursorWordEndRightSelect",
    "cursorHome",
    "cursorHomeSelect",
    "cursorEnd",
    "cursorEndSelect",
    "cursorTop",
    "cursorTopSelect",
    "cursorBottom",
    "cursorBottomSelect",
    "cursorPageUp",
    "cursorPageUpSelect",
    "cursorPageDown",
    "cursorPageDownSelect",
    "editor.action.insertLineAfter",
    "editor.action.insertLineBefore",
    "editor.action.copyLinesDownAction",
    "editor.action.copyLinesUpAction",
    "editor.action.moveLinesDownAction",
    "editor.action.moveLinesUpAction",
    "editor.action.deleteLines",
    "editor.action.indentLines",
    "editor.action.outdentLines",
    "editor.action.commentLine",
    "outdent",
    "editor.action.indentationToSpaces",
    "editor.action.indentationToTabs",
    "editor.action.reindentlines",
    "editor.action.reindentselectedlines",
    "editor.action.trimTrailingWhitespace",
    "editor.action.detectIndentation",
    "type",
    "deleteLeft",
    "deleteRight",
    "deleteWordLeft",
    "deleteWordRight",
    "deleteAllLeft",
    "tab",
    "jumpToNextSnippetPlaceholder",
    "jumpToPrevSnippetPlaceholder",
    "leaveSnippet",
    "editor.action.selectAll",
    "editor.action.addSelectionToNextFindMatch",
    "editor.action.selectHighlights",
    "editor.action.changeAll",
    "editor.action.insertCursorAbove",
    "editor.action.insertCursorBelow",
    "cancelSelection",
    "removeSecondaryCursors",
    "actions.find",
    "actions.findWithSelection",
    "editor.action.startFindReplaceAction",
    "editor.action.nextMatchFindAction",
    "editor.action.previousMatchFindAction",
    "editor.action.nextSelectionMatchFindAction",
    "editor.action.previousSelectionMatchFindAction",
    "editor.action.selectAllMatches",
    "editor.action.replaceOne",
    "editor.action.replaceAll",
    "closeFindWidget",
    "toggleFindCaseSensitive",
    "toggleFindWholeWord",
    "toggleFindRegex",
    "toggleFindInSelection",
    "togglePreserveCase",
    "cursorUndo",
    "cursorRedo",
    "undo",
    "redo",
    // 7A-2 Task 7
    "editor.action.addCommentLine",
    "editor.action.removeCommentLine",
    "editor.action.blockComment",
    // 7A-2 Task 8
    "cursorLineStart",
    "cursorLineStartSelect",
    "cursorLineEnd",
    "cursorLineEndSelect",
    "deleteAllRight",
    "expandLineSelection",
    "lineBreakInsert",
    "editor.action.transposeLetters",
    "editor.action.transpose",
    // 7A-2 Task 9
    "cursorWordPartLeft",
    "cursorWordPartLeftSelect",
    "cursorWordPartRight",
    "cursorWordPartRightSelect",
    "deleteWordPartLeft",
    "deleteWordPartRight",
    "cursorWordPartStartLeft",
    "cursorWordPartStartLeftSelect",
    // 7A-2 Task 10
    "editor.action.joinLines",
    "editor.action.sortLinesAscending",
    "editor.action.sortLinesDescending",
    "editor.action.reverseLines",
    "editor.action.removeDuplicateLines",
    "editor.action.duplicateSelection",
    // 7A-2 Task 11
    "editor.action.transformToUppercase",
    "editor.action.transformToLowercase",
    "editor.action.transformToTitlecase",
    "editor.action.transformToSnakecase",
    "editor.action.transformToCamelcase",
    "editor.action.transformToPascalcase",
    "editor.action.transformToKebabcase",
    // 7A-2 Task 12
    "editor.action.jumpToBracket",
    "editor.action.selectToBracket",
    "editor.action.removeBrackets",
    // 7A-2 Task 13
    "editor.action.smartSelect.expand",
    "editor.action.smartSelect.shrink",
    "editor.action.smartSelect.grow",
    // 7A-2 Task 14
    "cursorColumnSelectLeft",
    "cursorColumnSelectRight",
    "cursorColumnSelectUp",
    "cursorColumnSelectDown",
    "cursorColumnSelectPageUp",
    "cursorColumnSelectPageDown",
    "editor.action.toggleColumnSelection",
];

#[test]
fn command_ids_match_the_golden_list() {
    let ids: Vec<&str> = COMMANDS.iter().map(|c| c.meta.id.0).collect();
    assert_eq!(ids, EXPECTED);
    assert_eq!(
        registry().len(),
        EXPECTED.len() + nv_editor::DISPLAY_COMMANDS.len()
    );
}

/// Real VS Code commands with no default macOS binding (`type` comes from text input).
const UNBOUND_ON_MACOS: &[&str] = &[
    "type",
    "cursorWordRight",
    "cursorWordRightSelect",
    "cursorRedo",
    "editor.action.indentationToSpaces",
    "editor.action.indentationToTabs",
    "editor.action.reindentlines",
    "editor.action.reindentselectedlines",
    "editor.action.detectIndentation",
    "editor.action.transpose",
    // Aliases (`registerCommandAlias`) have no binding of their own.
    "cursorWordPartStartLeft",
    "cursorWordPartStartLeftSelect",
    "editor.action.sortLinesAscending",
    "editor.action.sortLinesDescending",
    "editor.action.reverseLines",
    "editor.action.removeDuplicateLines",
    "editor.action.duplicateSelection",
    "editor.action.transformToUppercase",
    "editor.action.transformToLowercase",
    "editor.action.transformToTitlecase",
    "editor.action.transformToSnakecase",
    "editor.action.transformToCamelcase",
    "editor.action.transformToPascalcase",
    "editor.action.transformToKebabcase",
    "editor.action.selectToBracket",
    "editor.action.smartSelect.grow",
    "editor.action.toggleColumnSelection",
];

#[test]
fn every_bound_command_id_appears_in_the_default_keymap() {
    let json = nv_keymap::Keymap::default_macos_json();
    for id in EXPECTED {
        let quoted = format!("\"{id}\"");
        let bound = json.contains(&quoted);
        assert_eq!(
            bound,
            !UNBOUND_ON_MACOS.contains(id),
            "binding status of {id}"
        );
    }
}
