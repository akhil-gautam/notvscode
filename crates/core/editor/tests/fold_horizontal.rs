//! Left and Right step over a folded region as VS Code's view-position moves do
//! (`CursorMoveCommands._moveLeft`/`_moveRight`).
use nv_editor::testing::{editor_with, exec};
use nv_editor::{Editor, EditorOptions};
use nv_text::{SelRange, Selections};

const TEXT: &str = "a\n    b\n    c\nd";

/// `TEXT` with the header row 0 folded over rows 1..3 and the caret at `at` (a byte offset).
fn folded(at: usize) -> Editor {
    let mut ed = editor_with(&format!("|{TEXT}"), None, EditorOptions::default());
    ed.refresh_folding();
    let i = ed
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (0, 2))
        .unwrap();
    ed.fold_toggle(&[i]);
    ed.set_selections(Selections::single(SelRange::cursor(at)));
    ed
}

fn row_start(ed: &Editor, row: usize) -> usize {
    ed.rope().line_to_byte(row)
}

#[test]
fn right_from_the_end_of_a_fold_header_lands_on_the_next_visible_row() {
    let mut ed = folded(1);
    exec(&mut ed, "cursorRight");
    let head = ed.selections().primary().head;
    assert_eq!(head, row_start(&ed, 3));
    assert!(
        !ed.display_map()
            .is_hidden(ed.rope().byte_to_line(head) as u32)
    );
}

#[test]
fn left_from_the_row_after_a_fold_lands_on_the_header_end() {
    let mut ed = folded(0);
    let to = row_start(&ed, 3);
    ed.set_selections(Selections::single(SelRange::cursor(to)));
    exec(&mut ed, "cursorLeft");
    assert_eq!(ed.selections().primary().head, 1);
}

#[test]
fn shift_right_at_a_header_end_selects_across_the_fold_to_the_next_visible_row() {
    let mut ed = folded(1);
    exec(&mut ed, "cursorRightSelect");
    let r = ed.selections().primary();
    assert_eq!((r.anchor, r.head), (1, row_start(&ed, 3)));
}

#[test]
fn shift_left_at_the_row_after_a_fold_selects_back_to_the_header_end() {
    let mut ed = folded(0);
    let to = row_start(&ed, 3);
    ed.set_selections(Selections::single(SelRange::cursor(to)));
    exec(&mut ed, "cursorLeftSelect");
    let r = ed.selections().primary();
    assert_eq!((r.anchor, r.head), (row_start(&ed, 3), 1));
}

#[test]
fn deleting_left_from_the_row_after_a_fold_still_joins_the_buffer_lines() {
    let mut ed = folded(0);
    let to = row_start(&ed, 3);
    ed.set_selections(Selections::single(SelRange::cursor(to)));
    exec(&mut ed, "deleteLeft");
    assert_eq!(ed.rope().to_string(), "a\n    b\n    cd");
}

#[test]
fn right_at_the_end_of_the_last_visible_line_before_a_fold_to_the_end_does_not_enter_it() {
    let mut ed = editor_with("|a\n    b\n    c", None, EditorOptions::default());
    ed.refresh_folding();
    let i = ed
        .folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (0, 2))
        .unwrap();
    ed.fold_toggle(&[i]);
    ed.set_selections(Selections::single(SelRange::cursor(1)));
    exec(&mut ed, "cursorRight");
    assert_eq!(ed.selections().primary().head, 1);
    exec(&mut ed, "cursorRightSelect");
    let r = ed.selections().primary();
    assert_eq!((r.anchor, r.head), (1, 1));
}
