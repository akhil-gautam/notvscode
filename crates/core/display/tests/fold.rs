#![allow(clippy::single_range_in_vec_init)]
use nv_display::{DisplayMap, DisplayPoint, HiddenRows};
use nv_text::{Bias, Rope};
use proptest::prelude::*;

const TEXT: &str = "a\nb\nc\nd\ne";

fn buffer_rows(map: &DisplayMap, rope: &Rope, rows: std::ops::Range<u32>) -> Vec<Option<u32>> {
    map.lines(rope, rows, &[])
        .iter()
        .map(|l| l.buffer_row)
        .collect()
}

#[test]
fn hidden_rows_merge_sort_and_drop_empty() {
    let hidden = HiddenRows::new(vec![5..8, 2..4, 3..6, 9..9, 0..2]);
    assert_eq!(hidden.ranges(), [1..8], "row 0 is cut, the rest merges");
}

#[test]
fn folded_rows_leave_the_display_without_gaps() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    assert!(map.set_hidden(&rope, vec![1..3]));
    assert_eq!(map.row_count(&rope), 3);
    let lines = map.lines(&rope, 0..3, &[]);
    assert_eq!(
        lines.iter().map(|l| l.buffer_row).collect::<Vec<_>>(),
        [Some(0), Some(3), Some(4)]
    );
    assert_eq!(lines.iter().map(|l| l.row).collect::<Vec<_>>(), [0, 1, 2]);
    assert_eq!(map.to_display(&rope, 6), DisplayPoint::new(1, 0));
    assert_eq!(map.to_buffer(&rope, DisplayPoint::new(1, 0), Bias::Left), 6);
}

#[test]
fn offsets_in_hidden_rows_map_to_the_end_of_the_header_row() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![1..3]);
    assert_eq!(map.to_display(&rope, 2), DisplayPoint::new(0, 1));
    assert_eq!(map.to_display(&rope, 4), DisplayPoint::new(0, 1));
}

#[test]
fn row_zero_is_never_hidden_and_the_display_is_never_empty() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![0..5]);
    assert_eq!(map.hidden(), [1..5]);
    assert_eq!(map.row_count(&rope), 1);
}

#[test]
fn hidden_ranges_past_the_end_are_clamped() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![3..99]);
    assert_eq!(map.hidden(), [3..5]);
    assert_eq!(map.row_count(&rope), 3);
}

#[test]
fn generation_changes_only_when_the_rows_do() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    assert!(map.set_hidden(&rope, vec![1..3]));
    let g = map.generation();
    assert!(!map.set_hidden(&rope, vec![1..3]));
    assert_eq!(map.generation(), g);
    assert!(map.set_hidden(&rope, vec![2..4]));
    assert!(map.generation() > g);
}

#[test]
fn buffer_row_of_and_first_row_of_are_inverse_on_visible_rows() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![1..3]);
    assert_eq!(map.buffer_row_of(&rope, 1), 3);
    assert_eq!(map.first_row_of(&rope, 3), 1);
    assert_eq!(
        map.first_row_of(&rope, 1),
        0,
        "a hidden row answers with its header"
    );
    assert_eq!(map.first_row_of(&rope, 2), 0);
    assert_eq!(map.buffer_row_of(&rope, 99), 4, "clamped to the last row");
    assert!(map.is_hidden(2));
    assert!(!map.is_hidden(3));
}

#[test]
fn hidden_ranges_shift_when_lines_are_inserted_above() {
    let old = Rope::from_str("a\nb\nc\nd\ne\nf");
    let mut map = DisplayMap::new(4);
    map.set_hidden(&old, vec![3..5]);
    let new = Rope::from_str("a\n\nb\nc\nd\ne\nf");
    map.lines_replaced(&new, 0, 1, 2);
    assert_eq!(map.hidden(), [4..6]);
    assert_eq!(map.row_count(&new), 5);
}

#[test]
fn lines_replaced_inside_a_hidden_range_cuts_it() {
    let old = Rope::from_str("a\nb\nc\nd\ne\nf\ng\nh");
    let mut map = DisplayMap::new(4);
    map.set_hidden(&old, vec![2..6]);
    let new = Rope::from_str("a\nb\nc\nf\ng\nh");
    map.lines_replaced(&new, 3, 2, 0);
    assert_eq!(map.hidden(), [2..4]);
}

#[test]
fn a_replaced_hidden_range_never_leaves_the_display_inconsistent() {
    // The index is rebuilt for the new text: rows and hidden agree.
    let old = Rope::from_str("a\nb\nc\nd");
    let mut map = DisplayMap::new(4);
    map.set_hidden(&old, vec![1..4]);
    let new = Rope::from_str("a");
    map.lines_replaced(&new, 0, 4, 1);
    assert_eq!(map.row_count(&new), 1);
    assert_eq!(buffer_rows(&map, &new, 0..9), [Some(0)]);
}

#[test]
fn a_tab_in_the_header_counts_in_the_end_column() {
    let rope = Rope::from_str("\tx\nb\nc");
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![1..3]);
    assert_eq!(map.to_display(&rope, 4), DisplayPoint::new(0, 5));
}

#[test]
fn render_and_column_ranges_cover_the_rows_in_view() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![1..3]);
    // display rows 0..3 are buffer rows 0, 3, 4: from byte 0 to the end of "e".
    assert_eq!(map.render_range(&rope, 0..3), 0..9);
    assert_eq!(map.render_range(&rope, 1..2), 6..7);
    assert_eq!(map.column_range(&rope, 1..3, 80), 6..9);
    let runs = map.column_runs(&rope, 0..3, &[], 80);
    assert_eq!(runs.len(), 3);
}

proptest! {
    #[test]
    fn visible_rows_round_trip_with_any_hidden_ranges(
        lines in proptest::collection::vec("[a-z ]{0,6}", 1..40),
        hidden in proptest::collection::vec((0u32..45, 0u32..8), 0..6),
    ) {
        let text = lines.join("\n");
        let rope = Rope::from_str(&text);
        let mut map = DisplayMap::new(4);
        let ranges: Vec<_> = hidden.iter().map(|&(s, l)| s..s + l).collect();
        map.set_hidden(&rope, ranges);
        let hidden_rows: u32 = map.hidden().iter().map(|r| r.end - r.start).sum();
        prop_assert_eq!(map.row_count(&rope), lines.len() as u32 - hidden_rows);
        for o in 0..=rope.len_bytes() {
            let row = rope.offset_to_point(o).row as u32;
            if map.is_hidden(row) {
                continue;
            }
            let p = map.to_display(&rope, o);
            prop_assert_eq!(map.to_buffer(&rope, p, Bias::Left), o);
        }
    }
}

#[test]
fn ranges_are_split_where_a_fold_hides_rows() {
    let rope = Rope::from_str(TEXT);
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![1..3]);
    // display rows 0..3 are buffer rows 0, 3, 4: row 0 apart, then rows 3 and 4 together.
    let ranges = map.render_ranges(&rope, 0..3);
    assert_eq!(ranges.len(), 2, "{ranges:?}");
    assert_eq!(ranges[0].start, 0);
    assert_eq!(ranges[1], 6..9);
    assert_eq!(map.render_ranges(&rope, 1..3), vec![6..9]);
    assert_eq!(map.column_ranges(&rope, 0..3, 80), ranges);
    assert!(map.render_ranges(&rope, 7..9).is_empty());
}

#[test]
fn the_row_of_an_offset_is_the_row_of_its_display_point_under_folds_and_wraps() {
    use nv_display::{WordBreak, WrapIndent, WrapSpec};
    let rope = Rope::from_str("one two three four five\nb\nc\nd longer line to wrap around\ne");
    let mut map = DisplayMap::new(4);
    map.set_hidden(&rope, vec![1..3]);
    map.set_wrap(
        &rope,
        Some(WrapSpec {
            column: 8,
            indent: WrapIndent::None,
            word_break: WordBreak::Normal,
            tab_size: 4,
        }),
    );
    for offset in 0..=rope.to_string().len() {
        assert_eq!(
            map.to_display_row(&rope, offset),
            map.to_display(&rope, offset).row,
            "offset {offset}"
        );
    }
}
