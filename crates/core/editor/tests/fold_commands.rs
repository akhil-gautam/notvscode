//! The folding commands over the documented tree fixture:
#![allow(clippy::single_range_in_vec_init)]
//! `r0 (0,6)`, `r1 (1,3)`, `r2 (4,6)`, `r3 (7,10)`, `r4 (8,10)`.
use nv_command::Args;
use nv_editor::folding::{FoldKind, FoldRange, FoldingOptions};
use nv_editor::testing::editor_with;
use nv_editor::{Editor, EditorOptions};
use nv_text::{SelRange, Selections};
use serde_json::json;

const TREE: &str =
    "a\n    b\n        c\n        d\n    e\n        f\n        g\nh\n    i\n        j\n        k";

fn ed(text: &str, language: Option<&str>) -> Editor {
    let mut ed = editor_with(&format!("|{text}"), language, EditorOptions::default());
    ed.refresh_folding();
    ed
}

fn tree() -> Editor {
    ed(TREE, None)
}

fn at(ed: &Editor, row: usize) -> usize {
    ed.rope().line_to_byte(row)
}

fn cursor_at_row(ed: &mut Editor, row: usize) {
    let at = at(ed, row);
    ed.set_selections(Selections::single(SelRange::cursor(at)));
}

fn run(ed: &mut Editor, id: &str) {
    assert!(ed.run(id, &Args::none()).unwrap(), "{id} is not a command");
}

fn run_with(ed: &mut Editor, id: &str, args: serde_json::Value) {
    assert!(ed.run(id, &Args(args)).unwrap(), "{id} is not a command");
}

fn collapsed(ed: &Editor) -> Vec<usize> {
    ed.folding()
        .regions()
        .iter()
        .enumerate()
        .filter(|(_, r)| r.collapsed)
        .map(|(i, _)| i)
        .collect()
}

fn spans(ed: &Editor) -> Vec<(u32, u32, bool)> {
    ed.folding()
        .regions()
        .iter()
        .map(|r| (r.start, r.end, r.collapsed))
        .collect()
}

fn row_of_cursor(ed: &Editor) -> usize {
    ed.rope().byte_to_line(ed.selections().primary().head)
}

#[test]
fn fold_without_arguments_folds_the_innermost_expanded_region_at_the_cursor() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    run(&mut ed, "editor.fold");
    assert_eq!(collapsed(&ed), [1]);
    assert_eq!(ed.selections().primary().head, at(&ed, 1) + "    b".len());
    run(&mut ed, "editor.fold");
    assert_eq!(collapsed(&ed), [0, 1]);
}

#[test]
fn fold_does_nothing_when_folding_is_disabled() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    ed.set_folding_options(FoldingOptions {
        enabled: false,
        ..FoldingOptions::default()
    });
    let (text, selections) = (ed.text(), ed.selections().clone());
    run(&mut ed, "editor.fold");
    assert!(collapsed(&ed).is_empty());
    assert_eq!((ed.text(), ed.selections().clone()), (text, selections));
    assert_eq!(ed.display_row_count(), 11);
}

#[test]
fn unfold_opens_the_region_at_the_line() {
    let mut ed = tree();
    ed.fold_toggle(&[1]);
    cursor_at_row(&mut ed, 1);
    run(&mut ed, "editor.unfold");
    assert!(collapsed(&ed).is_empty());
}

#[test]
fn fold_with_levels_folds_the_region_and_its_nested_ones_down() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 0);
    run_with(&mut ed, "editor.fold", json!({"levels": 2}));
    assert_eq!(collapsed(&ed), [0, 1, 2]);
    assert_eq!(ed.display_map().hidden(), [1..7]);
}

#[test]
fn fold_direction_up_folds_enclosing_regions_up_to_the_level() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    run_with(
        &mut ed,
        "editor.fold",
        json!({"levels": 2, "direction": "up"}),
    );
    assert_eq!(collapsed(&ed), [0, 1]);
    let mut one = tree();
    cursor_at_row(&mut one, 2);
    run_with(
        &mut one,
        "editor.fold",
        json!({"levels": 1, "direction": "up"}),
    );
    assert_eq!(collapsed(&one), [1]);
}

#[test]
fn selection_lines_overrides_the_selection() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    run_with(&mut ed, "editor.fold", json!({"selectionLines": [7]}));
    assert_eq!(collapsed(&ed), [3]);
}

#[test]
fn fold_all_and_unfold_all() {
    let mut ed = tree();
    run(&mut ed, "editor.foldAll");
    assert_eq!(collapsed(&ed), [0, 1, 2, 3, 4]);
    assert_eq!(ed.display_row_count(), 2);
    run(&mut ed, "editor.unfoldAll");
    assert!(collapsed(&ed).is_empty());
    assert_eq!(ed.display_row_count(), 11);
}

#[test]
fn fold_level_n_folds_that_depth_except_where_the_cursor_is() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    run(&mut ed, "editor.foldLevel2");
    assert_eq!(collapsed(&ed), [2, 4]);
    let mut one = tree();
    cursor_at_row(&mut one, 2);
    run(&mut one, "editor.foldLevel1");
    assert_eq!(collapsed(&one), [3]);
    let mut deep = tree();
    run(&mut deep, "editor.foldLevel7");
    assert!(collapsed(&deep).is_empty());
}

#[test]
fn fold_recursively_and_unfold_recursively() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 0);
    run(&mut ed, "editor.foldRecursively");
    assert_eq!(collapsed(&ed), [0, 1, 2]);
    run(&mut ed, "editor.unfoldRecursively");
    assert!(collapsed(&ed).is_empty());
}

#[test]
fn toggle_fold_flips_one_region_and_toggle_fold_recursively_the_subtree() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 0);
    run(&mut ed, "editor.toggleFold");
    assert_eq!(collapsed(&ed), [0]);
    run(&mut ed, "editor.toggleFold");
    assert!(collapsed(&ed).is_empty());

    run(&mut ed, "editor.toggleFoldRecursively");
    assert_eq!(collapsed(&ed), [0, 1, 2]);
    run(&mut ed, "editor.toggleFoldRecursively");
    assert!(collapsed(&ed).is_empty());
}

#[test]
fn fold_all_except_selected_leaves_the_regions_around_the_cursor_open() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    run(&mut ed, "editor.foldAllExcept");
    assert_eq!(collapsed(&ed), [2, 3, 4]);

    // After `foldAll` the cursor sits on row 0, so only `r3` and `r4` are unrelated to it.
    let mut all = tree();
    run(&mut all, "editor.foldAll");
    assert_eq!(row_of_cursor(&all), 0);
    run(&mut all, "editor.unfoldAllExcept");
    assert_eq!(collapsed(&all), [0, 1, 2]);
}

#[test]
fn fold_all_block_comments_and_marker_regions_use_the_language() {
    let mut comments = ed("/*\n * x\n */\nfn f() {}\n", Some("rust"));
    assert_eq!(spans(&comments), [(0, 2, false)]);
    run(&mut comments, "editor.foldAllBlockComments");
    assert_eq!(collapsed(&comments), [0]);

    let text = "// #region A\nlet a = 1;\n// #endregion\n// #region B\nlet b = 2;\n// #endregion\n";
    let mut regions = ed(text, Some("rust"));
    assert_eq!(spans(&regions).len(), 2);
    run(&mut regions, "editor.foldAllMarkerRegions");
    assert_eq!(collapsed(&regions), [0, 1]);
    run(&mut regions, "editor.unfoldAllMarkerRegions");
    assert!(collapsed(&regions).is_empty());

    let mut plain = tree();
    run(&mut plain, "editor.foldAllMarkerRegions");
    run(&mut plain, "editor.foldAllBlockComments");
    assert!(collapsed(&plain).is_empty());
}

#[test]
fn go_to_parent_fold() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 2);
    run(&mut ed, "editor.gotoParentFold");
    assert_eq!(ed.selections().primary(), &SelRange::cursor(at(&ed, 1)));
    run(&mut ed, "editor.gotoParentFold");
    assert_eq!(ed.selections().primary(), &SelRange::cursor(0));
    run(&mut ed, "editor.gotoParentFold");
    assert_eq!(ed.selections().primary(), &SelRange::cursor(0));
}

#[test]
fn go_to_next_and_previous_fold() {
    let mut ed = tree();
    let go = |ed: &mut Editor, from: usize, id: &str| {
        cursor_at_row(ed, from);
        run(ed, id);
        row_of_cursor(ed)
    };
    assert_eq!(go(&mut ed, 1, "editor.gotoNextFold"), 4);
    assert_eq!(go(&mut ed, 4, "editor.gotoNextFold"), 4);
    assert_eq!(go(&mut ed, 2, "editor.gotoNextFold"), 4);
    assert_eq!(go(&mut ed, 4, "editor.gotoPreviousFold"), 1);
    assert_eq!(go(&mut ed, 2, "editor.gotoPreviousFold"), 1);
    // The first sibling has no previous one.
    assert_eq!(go(&mut ed, 1, "editor.gotoPreviousFold"), 1);
}

fn rows(n: usize) -> String {
    (0..n)
        .map(|i| format!("r{i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn select(ed: &mut Editor, anchor: usize, head: usize) {
    ed.set_selections(Selections::single(SelRange::new(anchor, head)));
}

#[test]
fn create_folding_range_from_selection_adds_a_collapsed_manual_region() {
    let mut ed = ed(&rows(10), None);
    let (a, b) = (at(&ed, 3), at(&ed, 5) + 1);
    select(&mut ed, a, b);
    run(&mut ed, "editor.createFoldingRangeFromSelection");
    assert_eq!(spans(&ed), [(3, 5, true)]);
    assert_eq!(
        ed.folding().regions()[0].source,
        nv_editor::folding::FoldSource::Manual
    );
    assert_eq!(ed.selections().primary(), &SelRange::cursor(a));

    let mut ed = self::ed(&rows(10), None);
    let (a, b) = (at(&ed, 3), at(&ed, 5));
    select(&mut ed, a, b);
    run(&mut ed, "editor.createFoldingRangeFromSelection");
    assert_eq!(spans(&ed), [(3, 4, true)]);

    let mut ed = self::ed(&rows(10), None);
    let (a, b) = (at(&ed, 3), at(&ed, 3) + 1);
    select(&mut ed, a, b);
    run(&mut ed, "editor.createFoldingRangeFromSelection");
    assert!(spans(&ed).is_empty());
}

#[test]
fn remove_manual_folding_ranges_drops_only_manual_regions_in_the_selection() {
    let make = || {
        let mut ed = ed(&rows(10), None);
        for (from, to) in [(2, 4), (6, 8)] {
            let (a, b) = (at(&ed, from), at(&ed, to) + 1);
            select(&mut ed, a, b);
            run(&mut ed, "editor.createFoldingRangeFromSelection");
        }
        assert_eq!(spans(&ed), [(2, 4, true), (6, 8, true)]);
        ed
    };
    // A selection removes the manual regions it touches.
    let mut ed = make();
    let (a, b) = (at(&ed, 6), at(&ed, 7));
    select(&mut ed, a, b);
    run(&mut ed, "editor.removeManualFoldingRanges");
    assert_eq!(spans(&ed), [(2, 4, true)]);
    // A cursor on a row of a manual region removes that region.
    let mut ed = make();
    cursor_at_row(&mut ed, 2);
    run(&mut ed, "editor.removeManualFoldingRanges");
    assert_eq!(spans(&ed), [(6, 8, true)]);
    // A cursor with no manual region around it removes every manual region.
    let mut ed = make();
    cursor_at_row(&mut ed, 0);
    run(&mut ed, "editor.removeManualFoldingRanges");
    assert!(spans(&ed).is_empty());
    assert_eq!(ed.display_row_count(), 10);
}

#[test]
fn toggle_import_fold_is_a_no_op_without_import_regions() {
    let mut ed = tree();
    run(&mut ed, "editor.toggleImportFold");
    assert!(collapsed(&ed).is_empty());

    let range = |start, end, kind| FoldRange { start, end, kind };
    ed.set_provider_fold_ranges(
        ed.version(),
        vec![range(0, 2, Some(FoldKind::Imports)), range(4, 6, None)],
    );
    ed.refresh_folding();
    run(&mut ed, "editor.toggleImportFold");
    assert_eq!(collapsed(&ed), [0]);
    run(&mut ed, "editor.toggleImportFold");
    assert!(collapsed(&ed).is_empty());
}

#[test]
fn a_selection_start_in_hidden_rows_unfolds_the_collapsed_regions_that_hide_it() {
    let mut ed = tree();
    ed.fold_toggle(&[0, 1]);
    assert_eq!(collapsed(&ed), [0, 1]);
    let (anchor, head) = (at(&ed, 2), at(&ed, 7));
    select(&mut ed, anchor, head);
    assert!(ed.reveal_cursor_folds());
    assert!(collapsed(&ed).is_empty());
    assert!(!ed.reveal_cursor_folds());
}

#[test]
fn a_selection_whose_anchor_is_visible_does_not_unfold() {
    let mut ed = tree();
    ed.fold_toggle(&[0]);
    let (anchor, head) = (at(&ed, 7), at(&ed, 2));
    select(&mut ed, anchor, head);
    assert!(!ed.reveal_cursor_folds());
    assert_eq!(collapsed(&ed), [0]);
}

#[test]
fn go_to_previous_fold_reaches_a_top_level_fold_that_starts_on_the_first_row() {
    let mut ed = tree();
    cursor_at_row(&mut ed, 7);
    run(&mut ed, "editor.gotoPreviousFold");
    assert_eq!(
        row_of_cursor(&ed),
        0,
        "bundle jKo: the floor is line 0 in 1-based lines"
    );
}
