use lsp_types::{Position, Range, SelectionRange};
use nv_lsp::selection_range::*;
use nv_text::Rope;

fn sr(l1: u32, c1: u32, l2: u32, c2: u32, parent: Option<SelectionRange>) -> SelectionRange {
    SelectionRange {
        range: Range::new(Position::new(l1, c1), Position::new(l2, c2)),
        parent: parent.map(Box::new),
    }
}

#[test]
fn the_chain_runs_innermost_first_each_strictly_larger() {
    let text = Rope::from_str("abc def\nghi\n");
    let top = sr(0, 4, 0, 7, Some(sr(0, 0, 0, 7, Some(sr(0, 0, 1, 3, None)))));
    assert_eq!(chain(&top, &text), vec![4..7, 0..7, 0..11]);
}

#[test]
fn an_equal_or_non_containing_parent_is_skipped() {
    let text = Rope::from_str("abc def\nghi\n");
    let top = sr(
        0,
        4,
        0,
        7,
        Some(sr(
            0,
            4,
            0,
            7,
            Some(sr(0, 0, 0, 5, Some(sr(0, 0, 1, 3, None)))),
        )),
    );
    assert_eq!(chain(&top, &text), vec![4..7, 0..11]);
}

#[test]
fn offsets_are_utf16_converted_to_bytes() {
    let text = Rope::from_str("é😀x");
    let top = sr(0, 3, 0, 4, Some(sr(0, 0, 0, 4, None)));
    assert_eq!(chain(&top, &text), vec![6..7, 0..7]);
}

#[test]
fn a_batched_reply_of_the_wrong_length_is_ignored() {
    let text = Rope::from_str("abc");
    let one = vec![sr(0, 0, 0, 3, None)];
    assert_eq!(chains(Some(one.clone()), &[0, 1], &text), None);
    assert_eq!(chains(None, &[0], &text), None);
    assert_eq!(chains(Some(one), &[1], &text), Some(vec![vec![0..3]]));
}

#[test]
fn a_chain_not_containing_its_position_is_trimmed_to_ranges_that_do() {
    let text = Rope::from_str("abc def");
    let top = sr(0, 0, 0, 3, Some(sr(0, 0, 0, 7, None)));
    assert_eq!(chains(Some(vec![top]), &[5], &text), Some(vec![vec![0..7]]));
}
