//! Every new edit command over any text, any selections and four languages: no panic, valid
//! text, in-range char-boundary selections, and undo returns the original text. Later tasks
//! append their ids to the lists.
use nv_command::Args;
use nv_editor::{Editor, EditorOptions};
use nv_syntax::LanguageRegistry;
use nv_text::{Bias, Buffer, Rope, SelRange, Selections};
use proptest::prelude::*;

/// Commands that edit (one undo step each, or none).
const EDIT_COMMANDS: &[&str] = &[
    // 7A-2 Task 7
    "editor.action.commentLine",
    "editor.action.addCommentLine",
    "editor.action.removeCommentLine",
    "editor.action.blockComment",
    // 7A-2 Task 8
    "deleteAllRight",
    "lineBreakInsert",
    "editor.action.transposeLetters",
    "editor.action.transpose",
    // 7A-2 Task 9
    "deleteWordPartLeft",
    "deleteWordPartRight",
    // 7A-2 Task 10
    "editor.action.joinLines",
    "editor.action.sortLinesAscending",
    "editor.action.sortLinesDescending",
    "editor.action.reverseLines",
    "editor.action.removeDuplicateLines",
    "editor.action.duplicateSelection",
    "editor.action.trimTrailingWhitespace",
    // 7A-2 Task 11
    "editor.action.transformToUppercase",
    "editor.action.transformToLowercase",
    "editor.action.transformToTitlecase",
    "editor.action.transformToSnakecase",
    "editor.action.transformToCamelcase",
    "editor.action.transformToPascalcase",
    "editor.action.transformToKebabcase",
    // 7A-2 Task 12
    "editor.action.removeBrackets",
];

/// Commands that only move or extend selections.
const SELECTION_COMMANDS: &[&str] = &[
    // 7A-2 Task 8
    "cursorLineStart",
    "cursorLineStartSelect",
    "cursorLineEnd",
    "cursorLineEndSelect",
    "expandLineSelection",
    // 7A-2 Task 9
    "cursorWordPartLeft",
    "cursorWordPartLeftSelect",
    "cursorWordPartRight",
    "cursorWordPartRightSelect",
    // 7A-2 Task 12
    "editor.action.jumpToBracket",
    "editor.action.selectToBracket",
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
    // 7A-2 Task 18
    "editor.action.addSelectionToPreviousFindMatch",
    "editor.action.moveSelectionToNextFindMatch",
    "editor.action.moveSelectionToPreviousFindMatch",
    "editor.action.insertCursorAtEndOfEachLineSelected",
    "editor.action.addCursorsToBottom",
    "editor.action.addCursorsToTop",
    "editor.action.setSelectionAnchor",
    "editor.action.goToSelectionAnchor",
    "editor.action.selectFromAnchorToCursor",
    "editor.action.cancelSelectionAnchor",
];

const LANGUAGES: &[Option<&str>] = &[None, Some("rust"), Some("html"), Some("python")];

const ALPHABET: &[&str] = &[
    "a", "Z", "_", "-", "(", ")", "{", "}", "[", "]", "\"", "'", ";", "\t", "\n", "\r", "é", "ß",
    "ǅ", "😀", "\u{0301}", " ", "/",
];

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(ALPHABET), 0..=80).prop_map(|v| v.concat())
}

fn editor(text: &str, lang: Option<&str>, picks: &[(usize, usize)]) -> Editor {
    let lang = lang.and_then(|id| LanguageRegistry::builtin().by_id(id));
    let mut ed = Editor::new(Buffer::new(text), lang, EditorOptions::default());
    let rope = Rope::from_str(text);
    let len = rope.len_bytes();
    let ranges: Vec<SelRange> = picks
        .iter()
        .map(|&(a, h)| {
            let a = rope.clip(a % (len + 1), Bias::Left);
            let h = rope.clip(h % (len + 1), Bias::Left);
            SelRange::new(a, h)
        })
        .collect();
    let primary = ranges.len() - 1;
    ed.set_selections(Selections::from_ranges(ranges, primary));
    ed
}

fn check_selections(ed: &Editor) -> Result<(), TestCaseError> {
    let text = ed.text();
    for r in ed.selections().ranges() {
        for o in [r.anchor, r.head] {
            prop_assert!(o <= text.len(), "{o} past {}", text.len());
            prop_assert!(text.is_char_boundary(o), "{o} not on a char boundary");
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn every_new_edit_command_survives_any_text(
        text in text(),
        picks in prop::collection::vec((0usize..400, 0usize..400), 1..=4),
        which in 0usize..64,
        lang in 0usize..LANGUAGES.len(),
    ) {
        let all = EDIT_COMMANDS.len() + SELECTION_COMMANDS.len();
        let which = which % all;
        let mut ed = editor(&text, LANGUAGES[lang], &picks);
        let count = ed.selections().len();
        if which < EDIT_COMMANDS.len() {
            let id = EDIT_COMMANDS[which];
            let _ = ed.run(id, &Args::none());
            check_selections(&ed)?;
            for _ in 0..=count {
                if ed.text() == text {
                    break;
                }
                let _ = ed.run("undo", &Args::none());
            }
            prop_assert_eq!(ed.text(), text, "undo after {}", id);
        } else {
            let id = SELECTION_COMMANDS[which - EDIT_COMMANDS.len()];
            let _ = ed.run(id, &Args::none());
            check_selections(&ed)?;
            prop_assert_eq!(ed.text(), text, "{} edited", id);
        }
    }
}
