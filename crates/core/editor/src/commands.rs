//! The editor command table: VS Code id → pure function over `Editor`.
use crate::display_commands::DISPLAY_COMMANDS;
use crate::{
    Editor, EditorError, bracket_match, column_select, comments, editing, find, history,
    indentation_actions, line_keys, line_ops, lines, movement, multi, multi_extras, smart_select,
    snippet_session, transform_case, word_parts,
};
use nv_command::{Args, CommandId, CommandMeta, Registry};

pub type CommandFn = fn(&mut Editor, &Args) -> Result<(), EditorError>;

/// How `Editor::run` treats a command: movement commands end the undo group, are recorded
/// for `cursorUndo`, forget auto-closed pairs and end a Cmd+D find session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    Movement,
    /// A movement that continues the Cmd+D find session (VS Code's multi-cursor session
    /// ignores the selection changes it makes itself).
    FindMatch,
    Edit,
    /// Undo and redo manage history themselves.
    History,
    /// `cursorUndo` / `cursorRedo`: end the undo group and restore their own scroll position.
    CursorHistory,
}

#[derive(Clone, Copy, Debug)]
pub struct EditorCommand {
    pub meta: CommandMeta,
    pub kind: CommandKind,
    pub run: CommandFn,
}

pub(crate) const fn cmd(
    id: &'static str,
    title: &'static str,
    kind: CommandKind,
    run: CommandFn,
) -> EditorCommand {
    EditorCommand {
        meta: CommandMeta {
            id: CommandId(id),
            title,
            category: None,
        },
        kind,
        run,
    }
}

use CommandKind::{CursorHistory, Edit, FindMatch, History, Movement};

pub const COMMANDS: &[EditorCommand] = &[
    // movement
    cmd("cursorLeft", "Cursor Left", Movement, movement::cursor_left),
    cmd(
        "cursorLeftSelect",
        "Cursor Left Select",
        Movement,
        movement::cursor_left_select,
    ),
    cmd(
        "cursorRight",
        "Cursor Right",
        Movement,
        movement::cursor_right,
    ),
    cmd(
        "cursorRightSelect",
        "Cursor Right Select",
        Movement,
        movement::cursor_right_select,
    ),
    cmd("cursorUp", "Cursor Up", Movement, movement::cursor_up),
    cmd(
        "cursorUpSelect",
        "Cursor Up Select",
        Movement,
        movement::cursor_up_select,
    ),
    cmd("cursorDown", "Cursor Down", Movement, movement::cursor_down),
    cmd(
        "cursorDownSelect",
        "Cursor Down Select",
        Movement,
        movement::cursor_down_select,
    ),
    cmd(
        "cursorWordLeft",
        "Cursor Word Left",
        Movement,
        movement::cursor_word_left,
    ),
    cmd(
        "cursorWordLeftSelect",
        "Cursor Word Left Select",
        Movement,
        movement::cursor_word_left_select,
    ),
    cmd(
        "cursorWordRight",
        "Cursor Word Right",
        Movement,
        movement::cursor_word_right,
    ),
    cmd(
        "cursorWordRightSelect",
        "Cursor Word Right Select",
        Movement,
        movement::cursor_word_right_select,
    ),
    cmd(
        "cursorWordEndRight",
        "Cursor Word End Right",
        Movement,
        movement::cursor_word_right,
    ),
    cmd(
        "cursorWordEndRightSelect",
        "Cursor Word End Right Select",
        Movement,
        movement::cursor_word_right_select,
    ),
    cmd("cursorHome", "Cursor Home", Movement, movement::cursor_home),
    cmd(
        "cursorHomeSelect",
        "Cursor Home Select",
        Movement,
        movement::cursor_home_select,
    ),
    cmd("cursorEnd", "Cursor End", Movement, movement::cursor_end),
    cmd(
        "cursorEndSelect",
        "Cursor End Select",
        Movement,
        movement::cursor_end_select,
    ),
    cmd("cursorTop", "Cursor Top", Movement, movement::cursor_top),
    cmd(
        "cursorTopSelect",
        "Cursor Top Select",
        Movement,
        movement::cursor_top_select,
    ),
    cmd(
        "cursorBottom",
        "Cursor Bottom",
        Movement,
        movement::cursor_bottom,
    ),
    cmd(
        "cursorBottomSelect",
        "Cursor Bottom Select",
        Movement,
        movement::cursor_bottom_select,
    ),
    cmd(
        "cursorPageUp",
        "Cursor Page Up",
        Movement,
        movement::cursor_page_up,
    ),
    cmd(
        "cursorPageUpSelect",
        "Cursor Page Up Select",
        Movement,
        movement::cursor_page_up_select,
    ),
    cmd(
        "cursorPageDown",
        "Cursor Page Down",
        Movement,
        movement::cursor_page_down,
    ),
    cmd(
        "cursorPageDownSelect",
        "Cursor Page Down Select",
        Movement,
        movement::cursor_page_down_select,
    ),
    // line operations
    cmd(
        "editor.action.insertLineAfter",
        "Insert Line Below",
        Edit,
        lines::insert_line_after,
    ),
    cmd(
        "editor.action.insertLineBefore",
        "Insert Line Above",
        Edit,
        lines::insert_line_before,
    ),
    cmd(
        "editor.action.copyLinesDownAction",
        "Copy Line Down",
        Edit,
        lines::copy_lines_down,
    ),
    cmd(
        "editor.action.copyLinesUpAction",
        "Copy Line Up",
        Edit,
        lines::copy_lines_up,
    ),
    cmd(
        "editor.action.moveLinesDownAction",
        "Move Line Down",
        Edit,
        lines::move_lines_down,
    ),
    cmd(
        "editor.action.moveLinesUpAction",
        "Move Line Up",
        Edit,
        lines::move_lines_up,
    ),
    cmd(
        "editor.action.deleteLines",
        "Delete Line",
        Edit,
        lines::delete_lines,
    ),
    cmd(
        "editor.action.indentLines",
        "Indent Line",
        Edit,
        lines::indent_lines,
    ),
    cmd(
        "editor.action.outdentLines",
        "Outdent Line",
        Edit,
        lines::outdent_lines,
    ),
    cmd(
        "editor.action.commentLine",
        "Toggle Line Comment",
        Edit,
        comments::toggle_line_comment,
    ),
    cmd("outdent", "Outdent", Edit, lines::outdent_lines),
    cmd(
        "editor.action.indentationToSpaces",
        "Convert Indentation to Spaces",
        Edit,
        indentation_actions::indentation_to_spaces,
    ),
    cmd(
        "editor.action.indentationToTabs",
        "Convert Indentation to Tabs",
        Edit,
        indentation_actions::indentation_to_tabs,
    ),
    cmd(
        "editor.action.reindentlines",
        "Reindent Lines",
        Edit,
        indentation_actions::reindent_all,
    ),
    cmd(
        "editor.action.reindentselectedlines",
        "Reindent Selected Lines",
        Edit,
        indentation_actions::reindent_selected,
    ),
    cmd(
        "editor.action.trimTrailingWhitespace",
        "Trim Trailing Whitespace",
        Edit,
        indentation_actions::trim_trailing_whitespace,
    ),
    cmd(
        "editor.action.detectIndentation",
        "Detect Indentation from Content",
        Movement,
        indentation_actions::detect,
    ),
    // typing and deletion
    cmd("type", "Type", Edit, editing::type_command),
    cmd("deleteLeft", "Delete Left", Edit, editing::delete_left),
    cmd("deleteRight", "Delete Right", Edit, editing::delete_right),
    cmd(
        "deleteWordLeft",
        "Delete Word Left",
        Edit,
        editing::delete_word_left,
    ),
    cmd(
        "deleteWordRight",
        "Delete Word Right",
        Edit,
        editing::delete_word_right,
    ),
    cmd(
        "deleteAllLeft",
        "Delete All Left",
        Edit,
        editing::delete_all_left,
    ),
    cmd("tab", "Tab", Edit, editing::tab),
    // snippet mode
    cmd(
        "jumpToNextSnippetPlaceholder",
        "Go to Next Snippet Placeholder",
        Movement,
        snippet_session::next_placeholder,
    ),
    cmd(
        "jumpToPrevSnippetPlaceholder",
        "Go to Previous Snippet Placeholder",
        Movement,
        snippet_session::prev_placeholder,
    ),
    cmd(
        "leaveSnippet",
        "Leave Snippet",
        Movement,
        snippet_session::leave,
    ),
    // selections and multi-cursor
    cmd(
        "editor.action.selectAll",
        "Select All",
        Movement,
        multi::select_all,
    ),
    cmd(
        "editor.action.addSelectionToNextFindMatch",
        "Add Selection to Next Find Match",
        FindMatch,
        multi::add_selection_to_next_find_match,
    ),
    cmd(
        "editor.action.selectHighlights",
        "Select All Occurrences of Find Match",
        FindMatch,
        multi::select_highlights,
    ),
    cmd(
        "editor.action.changeAll",
        "Change All Occurrences",
        FindMatch,
        multi::change_all,
    ),
    cmd(
        "editor.action.insertCursorAbove",
        "Add Cursor Above",
        Movement,
        multi::insert_cursor_above,
    ),
    cmd(
        "editor.action.insertCursorBelow",
        "Add Cursor Below",
        Movement,
        multi::insert_cursor_below,
    ),
    cmd(
        "cancelSelection",
        "Cancel Selection",
        Movement,
        multi::cancel_selection,
    ),
    cmd(
        "removeSecondaryCursors",
        "Remove Secondary Cursors",
        Movement,
        multi::remove_secondary_cursors,
    ),
    // find and replace
    cmd("actions.find", "Find", Movement, find::start_find_action),
    cmd(
        "actions.findWithSelection",
        "Find with Selection",
        Movement,
        find::start_find_with_selection,
    ),
    cmd(
        "editor.action.startFindReplaceAction",
        "Replace",
        Movement,
        find::start_find_replace_action,
    ),
    cmd(
        "editor.action.nextMatchFindAction",
        "Find Next",
        Movement,
        find::next_match_find_action,
    ),
    cmd(
        "editor.action.previousMatchFindAction",
        "Find Previous",
        Movement,
        find::previous_match_find_action,
    ),
    cmd(
        "editor.action.nextSelectionMatchFindAction",
        "Find Next Selection",
        Movement,
        find::next_selection_match_find_action,
    ),
    cmd(
        "editor.action.previousSelectionMatchFindAction",
        "Find Previous Selection",
        Movement,
        find::previous_selection_match_find_action,
    ),
    cmd(
        "editor.action.selectAllMatches",
        "Select All Occurrences of Find Match",
        Movement,
        find::select_all_matches,
    ),
    cmd(
        "editor.action.replaceOne",
        "Replace",
        Edit,
        find::replace_one,
    ),
    cmd(
        "editor.action.replaceAll",
        "Replace All",
        Edit,
        find::replace_all,
    ),
    cmd(
        "closeFindWidget",
        "Close",
        Movement,
        find::close_find_widget,
    ),
    cmd(
        "toggleFindCaseSensitive",
        "Toggle Match Case",
        Movement,
        find::toggle_case_sensitive,
    ),
    cmd(
        "toggleFindWholeWord",
        "Toggle Match Whole Word",
        Movement,
        find::toggle_whole_word,
    ),
    cmd(
        "toggleFindRegex",
        "Toggle Use Regular Expression",
        Movement,
        find::toggle_regex,
    ),
    cmd(
        "toggleFindInSelection",
        "Find in Selection",
        Movement,
        find::toggle_find_in_selection,
    ),
    cmd(
        "togglePreserveCase",
        "Toggle Preserve Case",
        Movement,
        find::toggle_preserve_case,
    ),
    // history
    cmd(
        "cursorUndo",
        "Cursor Undo",
        CursorHistory,
        history::cursor_undo,
    ),
    cmd(
        "cursorRedo",
        "Cursor Redo",
        CursorHistory,
        history::cursor_redo,
    ),
    cmd("undo", "Undo", History, history::undo),
    cmd("redo", "Redo", History, history::redo),
    // 7A-2 Task 7
    cmd(
        "editor.action.addCommentLine",
        "Add Line Comment",
        Edit,
        comments::add_line_comment,
    ),
    cmd(
        "editor.action.removeCommentLine",
        "Remove Line Comment",
        Edit,
        comments::remove_line_comment,
    ),
    cmd(
        "editor.action.blockComment",
        "Toggle Block Comment",
        Edit,
        comments::toggle_block_comment,
    ),
    // 7A-2 Task 8
    cmd(
        "cursorLineStart",
        "Cursor Line Start",
        Movement,
        line_keys::cursor_line_start,
    ),
    cmd(
        "cursorLineStartSelect",
        "Cursor Line Start Select",
        Movement,
        line_keys::cursor_line_start_select,
    ),
    cmd(
        "cursorLineEnd",
        "Cursor Line End",
        Movement,
        line_keys::cursor_line_end,
    ),
    cmd(
        "cursorLineEndSelect",
        "Cursor Line End Select",
        Movement,
        line_keys::cursor_line_end_select,
    ),
    cmd(
        "deleteAllRight",
        "Delete All Right",
        Edit,
        line_keys::delete_all_right,
    ),
    cmd(
        "expandLineSelection",
        "Expand Line Selection",
        Movement,
        line_keys::expand_line_selection,
    ),
    cmd(
        "lineBreakInsert",
        "Line Break Insert",
        Edit,
        line_keys::line_break_insert,
    ),
    cmd(
        "editor.action.transposeLetters",
        "Transpose Letters",
        Edit,
        line_keys::transpose_letters,
    ),
    cmd(
        "editor.action.transpose",
        "Transpose Characters around the Cursor",
        Edit,
        line_keys::transpose,
    ),
    // 7A-2 Task 9
    cmd(
        "cursorWordPartLeft",
        "Cursor Word Part Left",
        Movement,
        word_parts::cursor_word_part_left,
    ),
    cmd(
        "cursorWordPartLeftSelect",
        "Cursor Word Part Left Select",
        Movement,
        word_parts::cursor_word_part_left_select,
    ),
    cmd(
        "cursorWordPartRight",
        "Cursor Word Part Right",
        Movement,
        word_parts::cursor_word_part_right,
    ),
    cmd(
        "cursorWordPartRightSelect",
        "Cursor Word Part Right Select",
        Movement,
        word_parts::cursor_word_part_right_select,
    ),
    cmd(
        "deleteWordPartLeft",
        "Delete Word Part Left",
        Edit,
        word_parts::delete_word_part_left,
    ),
    cmd(
        "deleteWordPartRight",
        "Delete Word Part Right",
        Edit,
        word_parts::delete_word_part_right,
    ),
    // `registerCommandAlias` (WB 3704044): keybindings.json files use these ids.
    cmd(
        "cursorWordPartStartLeft",
        "Cursor Word Part Left",
        Movement,
        word_parts::cursor_word_part_left,
    ),
    cmd(
        "cursorWordPartStartLeftSelect",
        "Cursor Word Part Left Select",
        Movement,
        word_parts::cursor_word_part_left_select,
    ),
    // 7A-2 Task 10 (Trim Trailing Whitespace is `indentation_actions::trim_trailing_whitespace`)
    cmd(
        "editor.action.joinLines",
        "Join Lines",
        Edit,
        line_ops::join_lines,
    ),
    cmd(
        "editor.action.sortLinesAscending",
        "Sort Lines Ascending",
        Edit,
        line_ops::sort_lines_ascending,
    ),
    cmd(
        "editor.action.sortLinesDescending",
        "Sort Lines Descending",
        Edit,
        line_ops::sort_lines_descending,
    ),
    cmd(
        "editor.action.reverseLines",
        "Reverse lines",
        Edit,
        line_ops::reverse_lines,
    ),
    cmd(
        "editor.action.removeDuplicateLines",
        "Delete Duplicate Lines",
        Edit,
        line_ops::remove_duplicate_lines,
    ),
    cmd(
        "editor.action.duplicateSelection",
        "Duplicate Selection",
        Edit,
        line_ops::duplicate_selection,
    ),
    // 7A-2 Task 11
    cmd(
        "editor.action.transformToUppercase",
        "Transform to Uppercase",
        Edit,
        transform_case::transform_to_uppercase,
    ),
    cmd(
        "editor.action.transformToLowercase",
        "Transform to Lowercase",
        Edit,
        transform_case::transform_to_lowercase,
    ),
    cmd(
        "editor.action.transformToTitlecase",
        "Transform to Title Case",
        Edit,
        transform_case::transform_to_titlecase,
    ),
    cmd(
        "editor.action.transformToSnakecase",
        "Transform to Snake Case",
        Edit,
        transform_case::transform_to_snakecase,
    ),
    cmd(
        "editor.action.transformToCamelcase",
        "Transform to Camel Case",
        Edit,
        transform_case::transform_to_camelcase,
    ),
    cmd(
        "editor.action.transformToPascalcase",
        "Transform to Pascal Case",
        Edit,
        transform_case::transform_to_pascalcase,
    ),
    cmd(
        "editor.action.transformToKebabcase",
        "Transform to Kebab Case",
        Edit,
        transform_case::transform_to_kebabcase,
    ),
    // 7A-2 Task 12
    cmd(
        "editor.action.jumpToBracket",
        "Go to Bracket",
        Movement,
        bracket_match::jump_to_bracket,
    ),
    cmd(
        "editor.action.selectToBracket",
        "Select to Bracket",
        Movement,
        bracket_match::select_to_bracket,
    ),
    cmd(
        "editor.action.removeBrackets",
        "Remove Brackets",
        Edit,
        bracket_match::remove_brackets,
    ),
    // 7A-2 Task 13
    cmd(
        "editor.action.smartSelect.expand",
        "Expand Selection",
        Movement,
        smart_select::expand,
    ),
    cmd(
        "editor.action.smartSelect.shrink",
        "Shrink Selection",
        Movement,
        smart_select::shrink,
    ),
    cmd(
        "editor.action.smartSelect.grow",
        "Expand Selection",
        Movement,
        smart_select::expand,
    ),
    // 7A-2 Task 14
    cmd(
        "cursorColumnSelectLeft",
        "Column Selection Left",
        Movement,
        column_select::left,
    ),
    cmd(
        "cursorColumnSelectRight",
        "Column Selection Right",
        Movement,
        column_select::right,
    ),
    cmd(
        "cursorColumnSelectUp",
        "Column Selection Up",
        Movement,
        column_select::up,
    ),
    cmd(
        "cursorColumnSelectDown",
        "Column Selection Down",
        Movement,
        column_select::down,
    ),
    cmd(
        "cursorColumnSelectPageUp",
        "Column Selection Page Up",
        Movement,
        column_select::page_up,
    ),
    cmd(
        "cursorColumnSelectPageDown",
        "Column Selection Page Down",
        Movement,
        column_select::page_down,
    ),
    cmd(
        "editor.action.toggleColumnSelection",
        "Toggle Column Selection Mode",
        Movement,
        column_select::toggle,
    ),
    // 7A-2 Task 18: multi-cursor extras and selection anchor
    cmd(
        "editor.action.addSelectionToPreviousFindMatch",
        "Add Selection to Previous Find Match",
        FindMatch,
        multi_extras::add_selection_to_previous_find_match,
    ),
    cmd(
        "editor.action.moveSelectionToNextFindMatch",
        "Move Last Selection to Next Find Match",
        FindMatch,
        multi_extras::move_selection_to_next_find_match,
    ),
    cmd(
        "editor.action.moveSelectionToPreviousFindMatch",
        "Move Last Selection to Previous Find Match",
        FindMatch,
        multi_extras::move_selection_to_previous_find_match,
    ),
    cmd(
        "editor.action.insertCursorAtEndOfEachLineSelected",
        "Add Cursors to Line Ends",
        Movement,
        multi_extras::insert_cursor_at_end_of_each_line_selected,
    ),
    cmd(
        "editor.action.addCursorsToBottom",
        "Add Cursors to Bottom",
        Movement,
        multi_extras::add_cursors_to_bottom,
    ),
    cmd(
        "editor.action.addCursorsToTop",
        "Add Cursors to Top",
        Movement,
        multi_extras::add_cursors_to_top,
    ),
    cmd(
        "editor.action.setSelectionAnchor",
        "Set Selection Anchor",
        Movement,
        multi_extras::set_selection_anchor,
    ),
    cmd(
        "editor.action.goToSelectionAnchor",
        "Go to Selection Anchor",
        Movement,
        multi_extras::go_to_selection_anchor,
    ),
    cmd(
        "editor.action.selectFromAnchorToCursor",
        "Select from Anchor to Cursor",
        Movement,
        multi_extras::select_from_anchor_to_cursor,
    ),
    cmd(
        "editor.action.cancelSelectionAnchor",
        "Cancel Selection Anchor",
        Movement,
        multi_extras::cancel_selection_anchor,
    ),
];

pub fn find_command(id: &str) -> Option<&'static EditorCommand> {
    COMMANDS
        .iter()
        .chain(DISPLAY_COMMANDS)
        .find(|c| c.meta.id.0 == id)
}

/// The table as an `nv_command` registry (for `contains` checks when loading keymaps).
pub fn registry() -> Registry<CommandFn> {
    let mut reg = Registry::new();
    for c in COMMANDS.iter().chain(DISPLAY_COMMANDS) {
        reg.register(c.meta, c.run)
            .expect("editor command ids are unique");
    }
    reg
}
