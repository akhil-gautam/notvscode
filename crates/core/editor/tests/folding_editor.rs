//! The indentation fold provider and how an editor holds, shows and moves its folds.
#![allow(clippy::single_range_in_vec_init)]
use nv_display::{InjectSide, InjectStyle};
use nv_editor::folding::{
    FoldRange, FoldingOptions, FoldingStrategy, fold_language, indentation_ranges,
};
use nv_editor::testing::{editor_with, type_into};
use nv_editor::{Editor, EditorOptions, InjectOwner};
use nv_text::{Rope, SelRange, Selections};

const TREE: &str =
    "a\n    b\n        c\n        d\n    e\n        f\n        g\nh\n    i\n        j\n        k";

fn ed(text: &str, language: Option<&str>) -> Editor {
    // The cursor starts on the first row.
    editor_with(&format!("|{text}"), language, EditorOptions::default())
}

fn spans(ed: &Editor) -> Vec<(u32, u32)> {
    ed.folding()
        .regions()
        .iter()
        .map(|r| (r.start, r.end))
        .collect()
}

fn index_of(ed: &Editor, start: u32, end: u32) -> usize {
    ed.folding()
        .regions()
        .iter()
        .position(|r| (r.start, r.end) == (start, end))
        .unwrap()
}

fn fold(ed: &mut Editor, start: u32, end: u32) {
    let i = index_of(ed, start, end);
    ed.fold_toggle(&[i]);
}

fn tree() -> Editor {
    let mut ed = ed(TREE, None);
    ed.refresh_folding();
    ed
}

fn at_row(ed: &Editor, row: usize) -> usize {
    ed.rope().line_to_byte(row)
}

fn indent_spans(text: &str, tab: u32, language: &str, limit: usize) -> Vec<(u32, u32)> {
    indentation_ranges(&Rope::from_str(text), tab, fold_language(language), limit)
        .iter()
        .map(|r| (r.start, r.end))
        .collect()
}

#[test]
fn the_indentation_provider_folds_nested_blocks() {
    let mut ed = ed(
        "fn a() {\n    if x {\n        y();\n    }\n}\n",
        Some("rust"),
    );
    ed.refresh_folding();
    assert_eq!(spans(&ed), [(0, 3), (1, 2)]);
    assert_eq!(ed.folding().regions()[1].parent, Some(0));
}

#[test]
fn the_documented_tree_fixture_folds_into_five_regions() {
    let ed = tree();
    assert_eq!(spans(&ed), [(0, 6), (1, 3), (4, 6), (7, 10), (8, 10)]);
    let parents: Vec<_> = ed.folding().regions().iter().map(|r| r.parent).collect();
    assert_eq!(parents, [None, Some(0), Some(0), None, Some(3)]);
}

#[test]
fn blank_lines_end_a_block_only_in_off_side_languages() {
    let text = "def f():\n    a = 1\n\nx = 1\n";
    assert_eq!(indent_spans(text, 4, "python", 5000), [(0, 1)]);
    assert_eq!(indent_spans(text, 4, "", 5000), [(0, 2)]);
}

#[test]
fn tabs_count_to_the_tab_stop_for_indent() {
    let text = "a\n\tb\n\t\tc";
    assert_eq!(indent_spans(text, 2, "", 5000), [(0, 2), (1, 2)]);
    assert_eq!(indent_spans(text, 8, "", 5000), [(0, 2), (1, 2)]);
    // A final empty row is a row of the block above it (`endAbove` starts past the text).
    assert_eq!(
        indent_spans("a\n\tb\n\t\tc\n", 4, "", 5000),
        [(0, 3), (1, 3)]
    );
    // Four spaces and a tab at tab size 4 are the same indent.
    assert_eq!(
        indent_spans("a\n    b\n\tc\n", 4, "", 5000),
        indent_spans("a\n\tb\n    c\n", 4, "", 5000)
    );
    assert_eq!(indent_spans("a\n    b\n\tc", 4, "", 5000), [(0, 2)]);
}

#[test]
fn marker_regions_pair_up_and_nest() {
    let text = "// #region A\nlet a = 1;\n// #region B\nlet b = 2;\n// #endregion\n// #endregion\n";
    assert_eq!(indent_spans(text, 4, "rust", 5000), [(0, 5), (2, 4)]);
}

#[test]
fn an_unmatched_start_marker_falls_back_to_indentation() {
    let text = "// #region A\nfn x() {\n    y();\n}\n";
    assert_eq!(indent_spans(text, 4, "rust", 5000), [(1, 2)]);
}

fn blocks() -> String {
    let mut text = String::new();
    for t in 0..3 {
        text.push_str(&format!("top{t}\n"));
        for _ in 0..5 {
            text.push_str("    in\n        body\n");
        }
    }
    text
}

#[test]
fn more_ranges_than_the_limit_keep_the_outermost_by_indent() {
    let got = indent_spans(&blocks(), 4, "", 10);
    assert_eq!(got.len(), 10);
    let outer: Vec<_> = got.iter().filter(|r| r.0 % 11 == 0).collect();
    assert_eq!(outer.len(), 3);
    let inner: Vec<_> = got.iter().filter(|r| r.0 % 11 != 0).map(|r| r.0).collect();
    // The first seven inner blocks in document order: five under top0, two under top1.
    assert_eq!(inner, [1, 3, 5, 7, 9, 12, 14]);
    assert!(got.windows(2).all(|w| w[0].0 < w[1].0));
}

#[test]
fn a_document_with_more_ranges_than_the_limit_keeps_the_outermost_by_indent() {
    let mut ed = ed(&blocks(), None);
    ed.set_folding_options(FoldingOptions {
        maximum_regions: 10,
        ..FoldingOptions::default()
    });
    assert_eq!(ed.folding().regions().len(), 10);
}

#[test]
fn folding_off_shows_every_row_and_clears_the_placeholder() {
    let mut ed = tree();
    fold(&mut ed, 0, 6);
    assert_eq!(ed.display_row_count(), 5);
    assert!(
        ed.injections()
            .iter()
            .any(|(o, _)| *o == InjectOwner::FOLDING)
    );
    ed.set_folding_options(FoldingOptions {
        enabled: false,
        ..FoldingOptions::default()
    });
    assert!(!ed.folding_enabled());
    assert_eq!(ed.display_row_count(), 11);
    assert!(
        ed.injections()
            .iter()
            .all(|(o, _)| *o != InjectOwner::FOLDING)
    );
    assert!(ed.folding().regions().is_empty());
}

#[test]
fn a_provider_list_replaces_the_indentation_provider_unless_the_strategy_is_indentation() {
    let mut ed = tree();
    ed.set_provider_fold_ranges(
        ed.version(),
        vec![FoldRange {
            start: 0,
            end: 1,
            kind: None,
        }],
    );
    ed.refresh_folding();
    assert_eq!(spans(&ed), [(0, 1)]);
    ed.set_folding_options(FoldingOptions {
        strategy: FoldingStrategy::Indentation,
        ..FoldingOptions::default()
    });
    assert_eq!(spans(&ed), [(0, 6), (1, 3), (4, 6), (7, 10), (8, 10)]);
    ed.set_folding_options(FoldingOptions::default());
    assert_eq!(spans(&ed), [(0, 1)]);
    ed.clear_provider_fold_ranges();
    ed.refresh_folding();
    assert_eq!(spans(&ed).len(), 5);
}

#[test]
fn provider_ranges_past_the_end_or_inverted_are_dropped() {
    let mut ed = ed("a\nb\nc\nd", None);
    let r = |start, end| FoldRange {
        start,
        end,
        kind: None,
    };
    ed.set_provider_fold_ranges(
        ed.version(),
        vec![r(0, 1), r(2, 9), r(3, 2), r(2, 2), r(1, u32::MAX)],
    );
    ed.refresh_folding();
    assert_eq!(spans(&ed), [(0, 1)]);
}

#[test]
fn toggling_a_region_hides_its_rows_in_the_display() {
    let mut ed = tree();
    fold(&mut ed, 0, 6);
    assert_eq!(ed.display_row_count(), 5);
    let lines = ed.display_lines(0..5);
    assert_eq!(lines[0].buffer_row, Some(0));
    assert_eq!(lines[1].buffer_row, Some(7));
}

#[test]
fn selections_are_moved_out_of_hidden_rows() {
    let mut ed = tree();
    let at = at_row(&ed, 2);
    ed.set_selections(Selections::single(SelRange::cursor(at)));
    fold(&mut ed, 0, 6);
    assert_eq!(ed.selections().primary(), &SelRange::cursor(1));

    let mut ed = tree();
    let (anchor, head) = (at_row(&ed, 7), at_row(&ed, 3));
    ed.set_selections(Selections::single(SelRange::new(anchor, head)));
    fold(&mut ed, 0, 6);
    let sel = ed.selections().primary();
    assert_eq!((sel.anchor, sel.head), (anchor, 1));
}

#[test]
fn a_collapsed_header_shows_the_placeholder_injection() {
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    let own: Vec<_> = ed
        .injections()
        .iter()
        .filter(|(o, _)| *o == InjectOwner::FOLDING)
        .map(|(_, i)| i.clone())
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].text, "\u{22ef}");
    assert_eq!(own[0].side, InjectSide::After);
    assert_eq!(own[0].style, InjectStyle::FoldPlaceholder);
    assert_eq!(own[0].offset, at_row(&ed, 1) + "    b".len());
    let line = ed.display_lines(1..2).remove(0);
    assert!(line.text.ends_with('\u{22ef}'), "{:?}", line.text);
    assert_eq!(line.injected.len(), 1);
    fold(&mut ed, 1, 3);
    assert!(
        ed.injections()
            .iter()
            .all(|(o, _)| *o != InjectOwner::FOLDING)
    );
}

#[test]
fn an_edit_above_a_fold_keeps_the_display_in_step() {
    let mut ed = tree();
    fold(&mut ed, 4, 6);
    assert_eq!(ed.display_map().hidden(), [5..7]);
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "zz\n");
    assert_eq!(ed.display_map().hidden(), [6..8]);
    assert!(spans(&ed).contains(&(5, 7)));
    ed.refresh_folding();
    assert_eq!(ed.display_map().hidden(), [6..8]);
    assert_eq!(ed.folded_ranges(), [(5, 7)]);
}

#[test]
fn an_edit_in_a_header_line_keeps_it_folded() {
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    let end = at_row(&ed, 1) + "    b".len();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    type_into(&mut ed, "x");
    assert_eq!(ed.display_map().hidden(), [2..4]);
    let own = ed
        .injections()
        .iter()
        .find(|(o, _)| *o == InjectOwner::FOLDING)
        .unwrap();
    assert_eq!(own.1.offset, end + 1);
    ed.refresh_folding();
    assert_eq!(ed.folded_ranges(), [(1, 3)]);
}

#[test]
fn folded_ranges_round_trip() {
    let mut a = tree();
    fold(&mut a, 0, 6);
    fold(&mut a, 8, 10);
    assert_eq!(a.folded_ranges(), [(0, 6), (8, 10)]);
    let mut b = tree();
    b.apply_folded_ranges(&[(0, 6), (8, 10), (3, 99)]);
    assert_eq!(b.folded_ranges(), [(0, 6), (8, 10)]);
    assert_eq!(b.display_map().hidden(), [1..7, 9..11]);
}

#[test]
fn sync_changes_updates_wrap_and_folds_once_per_change() {
    let mut ed = tree();
    fold(&mut ed, 4, 6);
    let before = ed.display_map().replacements();
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "x");
    assert_eq!(ed.display_map().replacements(), before + 1);
    type_into(&mut ed, "y");
    assert_eq!(ed.display_map().replacements(), before + 2);
}

#[test]
fn refreshing_counts_and_changing_the_tab_size_refreshes() {
    let mut ed = tree();
    let n = ed.folding_refreshes();
    ed.set_tab_size(2);
    assert_eq!(ed.folding_refreshes(), n + 1);
}

#[test]
fn the_status_bar_line_counts_folded_rows() {
    let mut ed = tree();
    fold(&mut ed, 0, 6);
    let at = at_row(&ed, 8);
    ed.set_selections(Selections::single(SelRange::cursor(at)));
    // Row 8 is the second display row; the line is still 9.
    assert_eq!(ed.display_point(at).row, 2);
    assert_eq!(ed.cursor_position().0, 9);
}

/// Bundle `Wjt.adjustSelections` runs only when the hidden ranges change (the fold
/// controller's `onHiddenRangesChanges`), not after a text edit. Enter at the end of a
/// folded header leaves the cursor on the new row, which stays visible (the bundle's
/// `onModelLinesInserted` gives inserted lines the visibility of the line before them) until
/// the delayed refresh unfolds the region because a selection starts inside it.
#[test]
fn enter_at_the_end_of_a_folded_header_unfolds_after_the_delay() {
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    let end = at_row(&ed, 1) + "    b".len();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    type_into(&mut ed, "\n");
    // Straight after the edit the cursor is on the new row: the region swallowed it, but it is
    // visible, so the caret and what is typed next can be seen during the delay.
    let row = ed.rope().byte_to_line(ed.selections().primary().head);
    assert_eq!(row, 2, "the edit does not move the cursor out of the fold");
    assert!(!ed.display_map().is_hidden(2), "the new row shows");
    assert_eq!(ed.display_map().hidden(), &[3..5]);
    assert_eq!(ed.display_row_count(), 10);
    // The delayed refresh (200 ms in the view) sees a selection inside the fold and opens it.
    ed.refresh_folding();
    assert!(ed.folded_ranges().is_empty(), "{:?}", ed.folded_ranges());
    assert_eq!(ed.display_row_count(), 12);
}

/// What shows during the delay follows later edits: a second Enter and typing keep the rows
/// the first one exposed, until the refresh sets the hidden rows from the regions again.
#[test]
fn rows_exposed_by_enter_follow_the_edits_before_the_refresh() {
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    let end = at_row(&ed, 1) + "    b".len();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    type_into(&mut ed, "\n");
    type_into(&mut ed, "x\n");
    // Two new rows (2 and 3) show; the region's own rows are below them.
    assert_eq!(ed.display_map().hidden(), &[4..6]);
    assert!(!ed.display_map().is_hidden(2) && !ed.display_map().is_hidden(3));
    // An edit above shifts them with the rest.
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "\n");
    assert_eq!(ed.display_map().hidden(), &[5..7]);
    // The refresh hands the display the regions' own hidden rows again.
    ed.refresh_folding();
    assert_eq!(ed.display_map().hidden(), ed.folding().hidden_ranges());
}

/// With `editor.folding` off nothing is hidden, so Enter exposes nothing: the list the edits
/// map through stays empty instead of growing with every new line.
#[test]
fn no_rows_are_exposed_while_folding_is_off() {
    let mut ed = tree();
    ed.set_folding_options(FoldingOptions {
        enabled: false,
        ..ed.folding_options()
    });
    let end = at_row(&ed, 1) + "    b".len();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    for _ in 0..3 {
        type_into(&mut ed, "\n");
    }
    assert_eq!(ed.fold_exposed_rows(), 0);
    assert!(ed.display_map().hidden().is_empty());
    // With folding on, the same Enter exposes a row (the control).
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    let end = at_row(&ed, 1) + "    b".len();
    ed.set_selections(Selections::single(SelRange::cursor(end)));
    type_into(&mut ed, "\n");
    assert_eq!(ed.fold_exposed_rows(), 1);
}

#[test]
fn an_edit_that_leaves_the_hidden_rows_alone_does_not_move_the_cursor() {
    let mut ed = tree();
    fold(&mut ed, 0, 6);
    // Typing on a visible row below the fold changes nothing hidden.
    let at = at_row(&ed, 8);
    ed.set_selections(Selections::single(SelRange::cursor(at)));
    type_into(&mut ed, "x");
    assert_eq!(ed.selections().primary(), &SelRange::cursor(at + 1));
}

fn range(start: u32, end: u32) -> FoldRange {
    FoldRange {
        start,
        end,
        kind: None,
    }
}

#[test]
fn provider_ranges_of_an_older_text_are_dropped_and_never_merged() {
    let mut ed = tree();
    let version = ed.version();
    ed.set_provider_fold_ranges(version, vec![range(0, 1)]);
    ed.refresh_folding();
    assert_eq!(spans(&ed), [(0, 1)]);
    // An edit: the list was for the text before it, so the refresh falls back to the
    // indentation provider and the old rows do not come back.
    ed.set_selections(Selections::single(SelRange::cursor(0)));
    type_into(&mut ed, "x");
    assert_ne!(ed.version(), version);
    ed.refresh_folding();
    assert_eq!(spans(&ed), [(0, 6), (1, 3), (4, 6), (7, 10), (8, 10)]);
    // The old list is gone for good, also after another refresh.
    ed.refresh_folding();
    assert_eq!(spans(&ed).len(), 5);
}

#[test]
fn ranges_delivered_for_a_stale_version_are_ignored() {
    let mut ed = tree();
    let version = ed.version();
    type_into(&mut ed, "x");
    ed.set_provider_fold_ranges(version, vec![range(0, 1)]);
    ed.refresh_folding();
    assert_eq!(spans(&ed).len(), 5, "indentation ranges stay");
}

#[test]
fn provider_ranges_are_capped_by_the_maximum_regions_by_nesting_level() {
    let text: String = (0..80).map(|i| format!("l{i}\n")).collect();
    let mut ed = ed(&text, None);
    ed.set_folding_options(FoldingOptions {
        maximum_regions: 10,
        ..FoldingOptions::default()
    });
    // 20 top-level ranges and 20 nested ones; the limit (uKi/dKi) keeps level 0 whole until
    // it no longer fits: here the first 10 of the 20 outer ranges.
    let mut ranges: Vec<FoldRange> = (0..20).map(|i| range(i * 4, i * 4 + 3)).collect();
    ranges.extend((0..20).map(|i| range(i * 4 + 1, i * 4 + 2)));
    let version = ed.version();
    ed.set_provider_fold_ranges(version, ranges);
    ed.refresh_folding();
    let expected: Vec<(u32, u32)> = (0..10).map(|i| (i * 4, i * 4 + 3)).collect();
    assert_eq!(spans(&ed), expected);
}

#[test]
fn revealing_the_cursor_opens_the_region_of_each_selection_anchor() {
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    fold(&mut ed, 4, 6);
    // Two selections: one anchored in the first fold, one in the second.
    let (a, b) = (at_row(&ed, 2), at_row(&ed, 5));
    ed.set_selections(Selections::from_ranges(
        vec![SelRange::cursor(a), SelRange::cursor(b)],
        0,
    ));
    assert!(ed.reveal_cursor_folds());
    assert!(ed.folded_ranges().is_empty());
}

#[test]
fn a_selection_that_only_ends_in_a_fold_does_not_open_it() {
    let mut ed = tree();
    fold(&mut ed, 1, 3);
    // Anchored on the visible row above, head inside the fold: `revealCursor` looks at the
    // anchor (`selectionStartLineNumber`) only.
    let (anchor, head) = (at_row(&ed, 0), at_row(&ed, 2));
    ed.set_selections(Selections::single(SelRange::new(anchor, head)));
    assert!(!ed.reveal_cursor_folds());
    assert_eq!(ed.folded_ranges(), [(1, 3)]);
}

#[test]
fn applying_saved_folds_ignores_unknown_ranges_and_opens_nothing_else() {
    let mut ed = tree();
    ed.apply_folded_ranges(&[(7, 10), (3, 99), (1, 3)]);
    assert_eq!(ed.folded_ranges(), [(1, 3), (7, 10)]);
}
